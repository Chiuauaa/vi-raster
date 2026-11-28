//! Mesh pipelines on hosts without mesh shaders (`VICTORY_MESH_FALLBACK`):
//! the title's mesh shader runs as a compute shader that writes its
//! vertices and primitives to a buffer, and a vertex shader of ours draws
//! that buffer with the title's pixel shader and graphics state
//! (`victory_shader::emit::MeshFallback`, `mesh_fallback_vs`).
//!
//! A title mesh pipeline gets two host pipelines here:
//!
//! * the **compute pass** ([`Fallback::compute`]): the mesh stage's
//!   bindings, as the host pipeline of a mesh shader has them (same root
//!   parameters in the same order, visible to all stages), plus the output
//!   buffer as the root UAV `u<SLOT_MESH_OUT>` ([`Fallback::out_param`]);
//! * the **draw** (the [`HostPipeline`] returned): our vertex shader and the
//!   title's pixel shader under the title's graphics state, with triangle
//!   lists and no input layout; the pixel stage's bindings, plus the output
//!   buffer as the root SRV `t<SLOT_MESH_OUT>` ([`Fallback::srv_param`]).
//!
//! The draw path (`crate::draw`, `dispatch_mesh`) binds the mesh stage on
//! the compute side from the title's graphics root arguments, dispatches
//! the title's group count, puts the barriers between, and draws
//! `groups * vertices_per_group` vertices. Indirect mesh executions
//! (`execute_indirect`) take their counts from a plan a pass of ours makes
//! from the clamped records (`crate::indirect::mesh_plan`): one indirect
//! dispatch of the largest group count, then one indirect draw per record.
//!
//! The output buffer is the list's (`HostList::mesh_out`), at most
//! `VICTORY_MESH_FALLBACK_MB` MiB (64 by default): a dispatch runs at most
//! the groups that fit ([`cap_groups`], and never more than 65,535), the
//! rest are cut. An indirect execution's group counts are not known when
//! it is recorded, so it takes a buffer of the cap.
//!
//! shortcut: `DispatchMeshX` with indirect arguments stays dropped (as on
//! hosts with mesh shaders); only `ExecuteIndirect` goes through here.

use std::sync::Arc;

use victory_shader::emit::{MeshLayout, ROOT_CBV_SPACE, SLOT_MESH_OUT};
use windows::Win32::Graphics::Direct3D12::*;

use super::Shader;
use super::host::{
    GraphicsState, HostPipeline, bindings, code_bytes, graphics_depth_bounds_pipeline, host_blend,
    root_signature,
};
use crate::host::host;

/// What a draw through the fallback needs beyond its own host pipeline.
pub(crate) struct Fallback {
    /// The compute pass: the mesh stage, visible to all, under a root
    /// signature of its own.
    pub(crate) compute: HostPipeline,
    /// Root parameter of the output buffer's UAV in the compute pass.
    pub(crate) out_param: u32,
    /// Root parameter of the output buffer's SRV in the draw.
    pub(crate) srv_param: u32,
    pub(crate) layout: MeshLayout,
    /// Root parameter of the draw's root CBV `b<SLOT_MESH_TABLE>`, and the
    /// buffer it names: where the pixel shader finds other vertices of its
    /// primitive in the output buffer (`victory_shader::emit::fetch_table`).
    pub(crate) table: Option<(u32, ID3D12Resource)>,
}

impl Fallback {
    /// Bytes of output buffer `groups` groups take.
    pub(crate) fn bytes(&self, groups: u32) -> u64 {
        u64::from(groups) * u64::from(self.layout.group_bytes())
    }

    /// Vertices the draw of `groups` groups takes.
    pub(crate) fn vertices(&self, groups: u32) -> u32 {
        groups.saturating_mul(self.layout.vertices_per_group())
    }

    /// The most groups one dispatch through the fallback runs
    /// ([`cap_groups`] under `VICTORY_MESH_FALLBACK_MB`).
    pub(crate) fn cap(&self) -> u32 {
        cap_groups(self.layout.group_bytes(), out_limit())
    }
}

/// The host's most groups in a dimension of a dispatch.
pub(crate) const MOST_GROUPS: u32 = 65_535;

/// Default size limit of a list's output buffer, in MiB.
const DEFAULT_OUT_MB: u64 = 64;

/// The first shader hash of `shaders` listed in `VICTORY_FALLBACK_DENY`
/// (16-digit hashes, comma separated, mesh or pixel).
fn denied(shaders: &impl std::fmt::Debug) -> Option<String> {
    static LIST: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let list = LIST.get_or_init(|| {
        std::env::var("VICTORY_FALLBACK_DENY")
            .unwrap_or_default()
            .split(',')
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .collect()
    });
    if list.is_empty() {
        return None;
    }
    let text = format!("{shaders:?}");
    list.iter().find(|h| text.contains(h.as_str())).cloned()
}

/// Held while a fallback draw pipeline is made ([`serial`]).
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Whether fallback draw pipelines are made one at a time
/// (`VICTORY_FALLBACK_SERIAL=1`; off by default: the driver deaths were not
/// a race, the same pipeline killed the compiler alone, 20 times in 20).
fn serial() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FALLBACK_SERIAL").is_some_and(|v| v == "1"))
}

/// Size limit of a list's output buffer: `VICTORY_MESH_FALLBACK_MB` MiB
/// ([`DEFAULT_OUT_MB`] when unset or not a number above 0).
fn out_limit() -> u64 {
    static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| parse_mb(std::env::var("VICTORY_MESH_FALLBACK_MB").ok().as_deref()) << 20)
}

fn parse_mb(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&mb| mb > 0)
        .map_or(DEFAULT_OUT_MB, |mb| mb.min(4 << 10))
}

/// The most groups of `group_bytes` bytes a buffer of `limit` bytes holds,
/// at most [`MOST_GROUPS`] and at least one. Groups of a dispatch past it
/// are cut (the compute form cannot start at another group than 0: a
/// dispatch cannot be split).
pub(crate) fn cap_groups(group_bytes: u32, limit: u64) -> u32 {
    let fit = limit / u64::from(group_bytes.max(1));
    u32::try_from(fit).unwrap_or(u32::MAX).clamp(1, MOST_GROUPS)
}

/// Whether mesh pipelines go through the fallback: `VICTORY_MESH_FALLBACK`
/// `1` (also on a host with mesh shaders, to compare the two) or `0`
/// (never: their draws are dropped where the host has no mesh shaders);
/// unset, where the host has no mesh shaders.
pub(crate) fn enabled(host_mesh_shaders: bool) -> bool {
    static SETTING: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let setting = *SETTING.get_or_init(|| parse(std::env::var("VICTORY_MESH_FALLBACK").ok().as_deref()));
    decide(setting, host_mesh_shaders)
}

/// `VICTORY_MESH_FALLBACK`'s value: `Some(on)`, or `None` when unset or
/// not understood (the default then).
fn parse(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim) {
        Some("1" | "on" | "true") => Some(true),
        Some("0" | "off" | "false") => Some(false),
        _ => None,
    }
}

fn decide(setting: Option<bool>, host_mesh_shaders: bool) -> bool {
    setting.unwrap_or(!host_mesh_shaders)
}

/// A root descriptor of the output buffer in [`ROOT_CBV_SPACE`].
fn out_view(kind: D3D12_ROOT_PARAMETER_TYPE, visibility: D3D12_SHADER_VISIBILITY) -> D3D12_ROOT_PARAMETER1 {
    D3D12_ROOT_PARAMETER1 {
        ParameterType: kind,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: u32::from(SLOT_MESH_OUT),
                RegisterSpace: ROOT_CBV_SPACE,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: visibility,
    }
}

/// Whether a translated pixel shader reads the vertex table: it declares
/// `SV_PrimitiveID`, which only a fallback draw's pixel shader that fetches
/// other vertices adds (the console's pixel shaders do not take it).
fn reads_table(ps: &[u8]) -> bool {
    victory_shader::emit::describe_signatures(ps).contains("SV_PrimitiveID")
}

/// An upload buffer holding the vertex table of `layout`
/// (`victory_shader::emit::fetch_table`), 256-byte sized as a root CBV wants.
fn table_buffer(layout: &MeshLayout) -> Option<ID3D12Resource> {
    let table = victory_shader::emit::fetch_table(layout);
    let bytes = (4 * table.len() as u64).next_multiple_of(256);
    let (buffer, data) = host()?.upload_buffer(bytes)?;
    // SAFETY: a fresh mapping of `bytes` bytes; the table is smaller.
    unsafe { std::ptr::copy_nonoverlapping(table.as_ptr().cast::<u8>(), data, 4 * table.len()) };
    crate::host::name(&buffer, || "mesh fallback vertex table".into());
    Some(buffer)
}

/// Logs a mesh pipeline the fallback cannot make, once per reason.
fn refuse(reason: &'static str, shaders: &[Arc<Shader>]) -> Option<HostPipeline> {
    static SEEN: std::sync::Mutex<Vec<&str>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&reason) {
        seen.push(reason);
        tracing::warn!(?shaders, "no mesh fallback pipeline: {reason} (logged once)");
    }
    None
}

/// The compute form binds what the mesh form binds, plus the output view:
/// the mesh stage's root parameters serve both.
fn same_bindings(ms: &victory_shader::emit::HostShader, cs: &victory_shader::emit::HostShader) -> bool {
    let mut uavs = cs.root_uavs.clone();
    uavs.retain(|&s| s != SLOT_MESH_OUT);
    ms.user_data == cs.user_data
        && ms.samplers == cs.samplers
        && ms.root_cbvs == cs.root_cbvs
        && ms.root_srvs == cs.root_srvs
        && ms.root_uavs == uavs
}

/// The host pipelines of a title mesh pipeline drawn through the fallback.
pub(super) fn pipeline(
    shaders: &[Arc<Shader>],
    ms: &Arc<Shader>,
    ps: Option<&Arc<Shader>>,
    g: &GraphicsState,
) -> Option<HostPipeline> {
    let host = host()?;
    let mesh = &ms.translated()?.host;
    let Some(f) = ms.mesh_fallback() else {
        return refuse("the mesh shader's compute form does not translate", shaders);
    };
    if !same_bindings(mesh, &f.cs) {
        return refuse("the compute form binds other things than the mesh shader", shaders);
    }
    let name = format!("{shaders:?} (mesh fallback)");

    // The compute pass.
    let super::host::Bindings { mut params, ranges: _ranges, samplers, stages } =
        bindings(&host.device, &[(ms, D3D12_SHADER_VISIBILITY_ALL)])?;
    let out_param = params.len() as u32;
    params.push(out_view(D3D12_ROOT_PARAMETER_TYPE_UAV, D3D12_SHADER_VISIBILITY_ALL));
    let (cs_root, cs_blob) = match root_signature(&host.device, &params, &samplers, true) {
        Ok(root) => root,
        Err(e) => {
            tracing::warn!(error = %e, ?shaders, "mesh fallback compute root signature refused");
            return None;
        }
    };
    let cs_code = D3D12_SHADER_BYTECODE {
        pShaderBytecode: f.cs.dxil.as_ptr().cast(),
        BytecodeLength: f.cs.dxil.len(),
    };
    let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        // SAFETY: a borrowed pointer the description never releases.
        pRootSignature: unsafe { std::mem::transmute_copy(&cs_root) },
        CS: cs_code,
        ..Default::default()
    };
    let library_name = super::library::name("mesh fallback compute", &cs_blob, &[&f.cs.dxil], "");
    let made = super::library::pipeline(
        &library_name,
        // SAFETY: the description points at live data.
        |library, n| unsafe { library.LoadComputePipeline(n, &desc) },
        // SAFETY: as above.
        || unsafe { host.device.CreateComputePipelineState(&desc) },
    );
    let cs_pso = match made {
        Ok(pso) => pso,
        Err(e) => {
            tracing::warn!(error = %e, ?shaders, "mesh fallback compute pipeline refused");
            host.log_messages();
            return None;
        }
    };
    crate::host::name(&cs_pso, || format!("{name} compute"));
    let compute = HostPipeline {
        compute: true,
        mesh: false,
        #[cfg(feature = "diagnostics")]
        traced_targets: None,
        pso: cs_pso,
        root: cs_root,
        stages,
        slots: 0,
        inputs: Vec::new(),
        rects: false,
        name: format!("{name} compute"),
        state: String::new(),
        fallback: None,
    };

    // The draw: our vertex shader, the title's pixel shader.
    let ps_dxil = ps.and_then(|ps| ps.translated()).map(|t| &t.host.dxil[..]);
    if ps.is_some() && ps_dxil.is_none() {
        return None;
    }
    let vs = match victory_shader::emit::mesh_fallback_vs(&f.layout, ps_dxil) {
        Ok(vs) => vs,
        Err(e) => {
            tracing::warn!(error = %e, ?shaders, "no mesh fallback vertex shader");
            return None;
        }
    };
    let pixel: Vec<(&Arc<Shader>, D3D12_SHADER_VISIBILITY)> =
        ps.map(|ps| (ps, D3D12_SHADER_VISIBILITY_PIXEL)).into_iter().collect();
    let super::host::Bindings { mut params, ranges: _ranges, samplers, stages } = bindings(&host.device, &pixel)?;
    let srv_param = params.len() as u32;
    // (The pixel shader reads it too when it fetches other vertices.)
    params.push(out_view(D3D12_ROOT_PARAMETER_TYPE_SRV, D3D12_SHADER_VISIBILITY_ALL));
    let table = match (ps_dxil, ps_dxil.is_some_and(|d| reads_table(d))) {
        (Some(_), true) => {
            let at = params.len() as u32;
            let mut p = out_view(D3D12_ROOT_PARAMETER_TYPE_CBV, D3D12_SHADER_VISIBILITY_PIXEL);
            p.Anonymous.Descriptor.ShaderRegister = u32::from(victory_shader::emit::SLOT_MESH_TABLE);
            params.push(p);
            let Some(buffer) = table_buffer(&f.layout) else {
                tracing::warn!(?shaders, "no mesh fallback vertex table");
                return None;
            };
            Some((at, buffer))
        }
        _ => None,
    };
    let (root, root_blob) = match root_signature(&host.device, &params, &samplers, false) {
        Ok(root) => root,
        Err(e) => {
            tracing::warn!(error = %e, ?shaders, "mesh fallback root signature refused");
            return None;
        }
    };
    let depth_bounds = g.depth_bounds && host.depth_bounds();
    let ps_code = ps_dxil.map_or(D3D12_SHADER_BYTECODE::default(), |d| D3D12_SHADER_BYTECODE {
        pShaderBytecode: d.as_ptr().cast(),
        BytecodeLength: d.len(),
    });
    let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        // SAFETY: a borrowed pointer the description never releases.
        pRootSignature: unsafe { std::mem::transmute_copy(&root) },
        VS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: vs.dxil.as_ptr().cast(),
            BytecodeLength: vs.dxil.len(),
        },
        PS: ps_code,
        BlendState: host_blend(&g.blend, &g.targets),
        SampleMask: g.sample_mask,
        RasterizerState: g.rasterizer,
        DepthStencilState: g.depth,
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        NumRenderTargets: g.targets.NumRenderTargets,
        RTVFormats: g.targets.RTFormats,
        DSVFormat: g.depth_format,
        SampleDesc: g.samples,
        ..Default::default()
    };
    let state = g.describe();
    let library_name = super::library::name(
        "mesh fallback draw",
        &root_blob,
        &[&vs.dxil, &code_bytes(&ps_code)],
        &state,
    );
    // Refused before the driver sees it (`VICTORY_FALLBACK_DENY`): a
    // pipeline that kills NVIDIA's compiler takes the process with it.
    if let Some(hash) = denied(&shaders) {
        tracing::warn!(?shaders, hash, "mesh fallback draw pipeline left out (VICTORY_FALLBACK_DENY)");
        return None;
    }
    if super::trace_on() {
        tracing::info!(
            ?shaders,
            vs = %victory_shader::emit::describe_signatures(&vs.dxil),
            ps = %ps_dxil.map_or("none".into(), victory_shader::emit::describe_signatures),
            groups = f.layout.max_primitives,
            "pipeline trace: mesh fallback signatures"
        );
    }
    // One fallback draw pipeline at a time (`VICTORY_FALLBACK_SERIAL=1`):
    // a test of whether the driver deaths of 2026-11-27 were a race (they
    // were not).
    let _one = serial().then(|| SERIAL.lock().unwrap_or_else(|e| e.into_inner()));
    // (After the lock: with one made at a time, a pipeline the driver dies
    // on is the only "making" without its "made".)
    super::trace_making("mesh fallback draw", &shaders);
    let made = if depth_bounds {
        graphics_depth_bounds_pipeline(&host.device, &root, &desc, g.depth1(), &library_name)
    } else {
        super::library::pipeline(
            &library_name,
            // SAFETY: the description points at live data.
            |library, n| unsafe { library.LoadGraphicsPipeline(n, &desc) },
            // SAFETY: as above.
            || unsafe { host.device.CreateGraphicsPipelineState(&desc) },
        )
    };
    super::trace_made("mesh fallback draw", &shaders, &made);
    let pso = match made {
        Ok(pso) => pso,
        Err(e) => {
            tracing::warn!(error = %e, ?shaders, "mesh fallback draw pipeline refused");
            host.log_messages();
            return None;
        }
    };
    tracing::info!(?shaders, group_bytes = f.layout.group_bytes(), "host mesh fallback pipeline");
    crate::host::name(&pso, || name.clone());
    Some(HostPipeline {
        compute: false,
        mesh: true,
        #[cfg(feature = "diagnostics")]
        traced_targets: crate::draw::rtv_trace::enabled().then_some((library_name, g.targets)),
        pso,
        root,
        stages,
        slots: 0,
        inputs: Vec::new(),
        rects: false,
        name,
        state: String::new(),
        fallback: Some(Box::new(Fallback {
            compute,
            out_param,
            srv_param,
            layout: f.layout.clone(),
            table,
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_parses_on_off_and_default() {
        assert_eq!(parse(Some("1")), Some(true));
        assert_eq!(parse(Some(" on ")), Some(true));
        assert_eq!(parse(Some("0")), Some(false));
        assert_eq!(parse(Some("false")), Some(false));
        assert_eq!(parse(Some("maybe")), None);
        assert_eq!(parse(None), None);
    }

    /// Unset: on exactly where the host has no mesh shaders; set, as set.
    #[test]
    fn the_fallback_defaults_to_hosts_without_mesh_shaders() {
        assert!(decide(None, false));
        assert!(!decide(None, true));
        assert!(decide(Some(true), true));
        assert!(!decide(Some(false), false));
    }

    /// The output buffer holds 64 MiB unless told otherwise; group counts
    /// are cut to what it holds and to the host's limit.
    #[test]
    fn the_output_buffer_caps_the_groups() {
        assert_eq!(parse_mb(None), 64);
        assert_eq!(parse_mb(Some(" 256 ")), 256);
        assert_eq!(parse_mb(Some("0")), 64);
        assert_eq!(parse_mb(Some("lots")), 64);
        assert_eq!(parse_mb(Some("999999")), 4096);
        // 640 bytes a group: the host's limit first.
        assert_eq!(cap_groups(640, 64 << 20), MOST_GROUPS);
        // 4 KiB a group: 16,384 fit in 64 MiB.
        assert_eq!(cap_groups(4096, 64 << 20), 16_384);
        // A group larger than the buffer still runs alone.
        assert_eq!(cap_groups(1 << 20, 4096), 1);
        assert_eq!(cap_groups(0, 64), 64);
    }

    #[test]
    fn same_bindings_ignore_only_the_output_view() {
        use victory_shader::HwStage;
        use victory_shader::emit::HostShader;
        let ms = HostShader {
            stage: HwStage::Ms,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: vec![3],
            root_srvs: vec![4],
            root_uavs: vec![5],
            root_indexed_views: Vec::new(),
        };
        let mut cs = HostShader {
            stage: HwStage::Cs,
            root_uavs: vec![5, SLOT_MESH_OUT],
            ..ms.clone()
        };
        assert!(same_bindings(&ms, &cs));
        cs.root_srvs.push(6);
        assert!(!same_bindings(&ms, &cs));
    }
}
