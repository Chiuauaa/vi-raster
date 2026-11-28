//! The mesh fallback (`mesh_fallback.rs`): the compute form of the test
//! mesh programs of `mod.rs`, its layout, and draws through it on the host
//! GPU and WARP compared with what the mesh shader draws.

use super::host::{Draw, Fallback, Host, Root, root_view_param};
use super::tests::{
    CULL, EDGE_FLAGS, TRIANGLE, check_quad_differences, constant_color, quad_difference_ps,
    triangle_mesh_program,
};
use super::{HostShader, MeshFallback, MeshLayout, SLOT_MESH_OUT, emit_mesh_compute, mesh_fallback_vs};
use crate::dxbc::Container;
use crate::native::HwStage;
use crate::{io, ir, resource, structure};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_SHADER_VISIBILITY_ALL, D3D12_SHADER_VISIBILITY_PIXEL, D3D12_SHADER_VISIBILITY_VERTEX,
};

/// The compute form of the triangle mesh program of `mod.rs`.
fn triangle_fallback(prim: u32, reach: f32) -> MeshFallback {
    triangle_fallback_from(prim, reach, super::tests::X_FROM_LEFT_EDGE)
}

/// [`triangle_fallback`] with the corners' x from the inline constant `x_from`.
fn triangle_fallback_from(prim: u32, reach: f32, x_from: u32) -> MeshFallback {
    let (bytes, native) = super::tests::triangle_mesh_program_from(prim, reach, x_from);
    let c = Container::parse(&bytes).unwrap();
    let p = ir::build(&native.patched_code(), native.wave64, native.vgprs).unwrap();
    let st = structure::structure(&p).unwrap();
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).unwrap();
    let io = io::raise(&p, &native).unwrap();
    emit_mesh_compute(&c, &native, &p, &st, &io, &res).unwrap_or_else(|e| panic!("{prim:#x}: {e}"))
}

fn validate(what: &str, dxil: &[u8]) {
    let Some(path) = super::validator::Validator::default_path() else {
        return;
    };
    let mut v = super::validator::Validator::load(Some(&path)).unwrap();
    v.validate(&mut dxil.to_vec()).unwrap_or_else(|e| panic!("{what}: {e}"));
}

/// The compute form declares a compute shader writing the output view, and
/// its layout is one dword per primitive then four per vertex (the
/// position) for 32 lanes. The vertex shader reads the view. dxil.dll,
/// where there is one, takes both.
#[test]
fn mesh_programs_translate_as_compute_and_a_vertex_shader() {
    for prim in [TRIANGLE, TRIANGLE | EDGE_FLAGS, TRIANGLE | EDGE_FLAGS | CULL] {
        let f = triangle_fallback(prim, 4.0);
        assert_eq!(f.cs.stage, HwStage::Cs);
        assert_eq!(f.cs.root_uavs, vec![SLOT_MESH_OUT]);
        assert_eq!((f.layout.max_vertices, f.layout.max_primitives), (32, 32));
        assert_eq!((f.layout.vertex_dwords(), f.layout.primitive_dwords()), (4, 0));
        assert_eq!(f.layout.group_bytes(), 4 * (32 + 32 * 4));
        assert_eq!(f.layout.vertices_per_group(), 96);
        // (`ms_6_6` in the mesh form, `cs_6_6` here: kind 5 in the program header)
        let c = Container::parse(&f.cs.dxil).unwrap();
        let program = c.part(crate::dxbc::FourCC::DXIL).unwrap().data;
        assert_eq!(u32::from_le_bytes(program[..4].try_into().unwrap()) >> 16, 5);
        validate("compute form", &f.cs.dxil);
        let vs = mesh_fallback_vs(&f.layout, Some(&constant_color())).unwrap();
        assert_eq!(vs.root_srvs, vec![SLOT_MESH_OUT]);
        validate("vertex shader", &vs.dxil);
    }
}

#[test]
fn mesh_layouts_survive_a_cache() {
    let f = triangle_fallback(TRIANGLE, 4.0);
    let bytes = f.layout.to_bytes();
    assert_eq!(MeshLayout::from_bytes(&bytes), Some(f.layout.clone()));
    assert_eq!(MeshLayout::from_bytes(&bytes[..bytes.len() - 1]), None);
}

/// The plain mesh form is unchanged by the fallback having run on the
/// thread before it.
#[test]
fn the_mesh_form_stays_a_mesh_shader() {
    let _ = triangle_fallback(TRIANGLE, 4.0);
    let ms = super::tests::triangle_mesh(TRIANGLE).unwrap();
    assert_eq!(ms.root_uavs, Vec::<u8>::new());
    let c = Container::parse(&ms.dxil).unwrap();
    let program = c.part(crate::dxbc::FourCC::DXIL).unwrap().data;
    assert_eq!(u32::from_le_bytes(program[..4].try_into().unwrap()) >> 16, 13);
}

/// Draws `f` with the pixel shader `ps` through the fallback on `host`.
pub(super) fn fallback_draw(host: &Host, f: &MeshFallback, ps: &HostShader, groups: u32) -> Result<Vec<[f32; 4]>, String> {
    fallback_draw_records(host, f, ps, groups, Vec::new())
}

/// [`fallback_draw`], indirect when `records` (group counts) has any.
fn fallback_draw_records(
    host: &Host,
    f: &MeshFallback,
    ps: &HostShader,
    groups: u32,
    records: Vec<u32>,
) -> Result<Vec<[f32; 4]>, String> {
    let vs = mesh_fallback_vs(&f.layout, Some(&ps.dxil)).map_err(|e| e.to_string())?;
    let cs_root = host.root_signature_for(&[(&f.cs, D3D12_SHADER_VISIBILITY_ALL)])?;
    let cs_pso = host.compute_pipeline_with(&cs_root, &f.cs.dxil)?;
    let root = host.root_signature_for(&[
        (&vs, D3D12_SHADER_VISIBILITY_VERTEX),
        (ps, D3D12_SHADER_VISIBILITY_PIXEL),
    ])?;
    let pso = host.pipeline_with(&root, &vs.dxil, &ps.dxil)?;
    let fallback = Fallback {
        root: &cs_root,
        pso: &cs_pso,
        roots: vec![(0, Root::Constants(vec![0]))],
        out_param: root_view_param(&[&f.cs], SLOT_MESH_OUT, 2).ok_or("no output view")?,
        srv_param: root_view_param(&[&vs, ps], SLOT_MESH_OUT, 1).ok_or("no output view")?,
        table_param: root_view_param(&[&vs, ps], super::SLOT_MESH_TABLE, 0),
        groups,
        layout: &f.layout,
        records,
    };
    host.draw_mesh_fallback(
        &root,
        &pso,
        &Draw {
            roots: vec![(0, Root::Constants(vec![0])), (1, Root::Constants(vec![0]))],
            textures: &[],
            samplers: &[],
            vertices: &[],
            stride: 0,
            size: (16, 16),
            mesh_groups: 0,
        },
        &fallback,
    )
}

fn constant_ps() -> HostShader {
    HostShader {
        stage: HwStage::Ps,
        dxil: constant_color(),
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: Vec::new(),
        root_uavs: Vec::new(),
        root_indexed_views: Vec::new(),
    }
}

/// `edge_flagged_triangles_draw_as_unflagged_ones` through the fallback, on
/// any SM 6.6 device (mesh shaders or not): the triangle covers the whole
/// target in the pixel shader's colour, flagged or not; culled, nothing is
/// lit. Several groups draw the same.
#[test]
fn fallback_triangles_draw_as_mesh_triangles() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let ps = constant_ps();
    let mut ran = 0;
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {label} device; skipped");
            continue;
        };
        eprintln!("{label}: {}", host.adapter_name().unwrap_or_default());
        for (prim, culled) in [
            (TRIANGLE, false),
            (TRIANGLE | EDGE_FLAGS, false),
            (TRIANGLE | EDGE_FLAGS | CULL, true),
        ] {
            let f = triangle_fallback(prim, 4.0);
            for groups in [1, 3] {
                let texels = fallback_draw(&host, &f, &ps, groups)
                    .unwrap_or_else(|e| panic!("{label}, {prim:#x}: {e}"));
                let lit = texels.iter().filter(|t| t[3] != 0.0).count();
                if culled {
                    assert_eq!(lit, 0, "{label}, {prim:#x}: a culled triangle lit texels");
                } else {
                    assert!(
                        texels.iter().all(|t| *t == [1.0, 0.5, 0.25, 1.0]),
                        "{label}, {prim:#x}, {groups} groups: {lit} of 256 texels lit"
                    );
                }
            }
        }
        eprintln!("{label}: fallback triangles drew");
        ran += 1;
    }
    assert!(ran > 0 || Host::new(false).is_err(), "no device ran");
}

/// `VICTORY_MESH_CULL=1`: the compute form culls what lies wholly past a
/// side plane and nothing else. A triangle over the whole target (two of
/// its corners past the view, on two sides) and one over part of it draw
/// texel for texel as without culling; one wholly right of the view draws
/// nothing.
/// dxil.dll, where there is one, takes the compute form with its tail.
#[test]
fn culling_in_the_fallback_changes_no_texel() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let ps = constant_ps();
    let with = |cull: bool, reach: f32, x_from: u32| {
        super::TEST_MESH_CULL.set(Some(cull));
        let f = triangle_fallback_from(TRIANGLE, reach, x_from);
        super::TEST_MESH_CULL.set(None);
        f
    };
    let culled = with(true, 4.0, super::tests::X_FROM_LEFT_EDGE);
    validate("culling compute form", &culled.cs.dxil);
    assert_ne!(culled.cs.dxil, with(false, 4.0, super::tests::X_FROM_LEFT_EDGE).cs.dxil, "the switch changed nothing");
    let mut ran = 0;
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            continue;
        };
        for reach in [4.0f32, 1.3] {
            for groups in [1, 3] {
                let x = super::tests::X_FROM_LEFT_EDGE;
                let plain = fallback_draw(&host, &with(false, reach, x), &ps, groups).unwrap_or_else(|e| panic!("{label}: {e}"));
                let cut = fallback_draw(&host, &with(true, reach, x), &ps, groups).unwrap_or_else(|e| panic!("{label}: {e}"));
                assert!(plain.iter().any(|t| t[3] != 0.0), "{label}, reach {reach}: the plain draw lit nothing");
                assert_eq!(plain, cut, "{label}, reach {reach}, {groups} groups: culling changed texels");
            }
        }
        let away = with(true, 4.0, super::tests::X_FROM_RIGHT_OF_VIEW);
        let texels = fallback_draw(&host, &away, &ps, 2).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(texels.iter().all(|t| t[3] == 0.0), "{label}: a triangle right of the view lit texels");
        eprintln!("{label}: culling changed nothing drawn");
        ran += 1;
    }
    assert!(ran > 0 || Host::new(false).is_err(), "no device ran");
}

/// `quad_neighbours_at_a_triangles_edge_are_read` through the fallback: a
/// triangle covering part of the target, its pixels' quad neighbours (the
/// helpers at its edges too) read as on a mesh pipeline.
#[test]
fn fallback_quad_neighbours_at_a_triangles_edge_are_read() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let ps = quad_difference_ps();
    let f = triangle_fallback(TRIANGLE, 1.3);
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            continue;
        };
        let texels = fallback_draw(&host, &f, &ps, 1).unwrap_or_else(|e| panic!("{label}: {e}"));
        check_quad_differences(label, &texels);
    }
}

fn element(name: &str, kind: u8, interp: u8, row: u32, usage: u8) -> super::container::SigElement {
    super::container::SigElement {
        name: name.into(),
        index: 0,
        kind,
        comp: 9,
        interp,
        row: Some(row),
        col: 0,
        cols: 4,
        usage,
        half: false,
    }
}

/// The triangle mesh program with a vertex output (`TEXCOORD0`, row 1:
/// 0.5, 0.5, 0.5, 1 at every vertex) and a per-primitive one (`PRIMCOLOR0`,
/// row 0 of the primitive signature: 0.25, 0.75, 0.5, 1).
fn attributed_mesh() -> MeshFallback {
    mesh_with_attribute(0x0706_0606, 1)
}

/// [`attributed_mesh`] with TEXCOORD0 at register 0 (position at 1) holding
/// (lane & 1, lane & 2, 0.5, 1) as floats: different at each vertex, so a
/// pixel shader that reads another vertex's value shows which one it read.
pub(super) fn varying_mesh() -> MeshFallback {
    mesh_with_attribute(0x0706_0302, 0)
}

/// The mesh program of [`attributed_mesh`], `param0` the operand word of
/// its `exp param0` and TEXCOORD0 at register `row` (position at the other).
fn mesh_with_attribute(param0: u32, row: u32) -> MeshFallback {
    use crate::native::{MeshIo, NativeProgram, StageIo, Usage, VsOutput};
    let [x, y] = [4.0f32.to_bits(), 2.0f32.to_bits()];
    let words = [
        0xD765_0001u32, // v_mbcnt_lo_u32_b32 v1, -1, 0
        0x0001_00C1,
        0x3604_0281, // v_and_b32 v2, 1, v1
        0x3606_0282, // v_and_b32 v3, 2, v1
        0x7E04_0D02, // v_cvt_f32_u32 v2, v2
        0x7E06_0D03, // v_cvt_f32_u32 v3, v3
        0x1008_04FF, // v_mul_f32 v4, 4.0, v2
        x,
        0x0608_08F3, // v_add_f32 v4, -1.0, v4
        0x100A_06FF, // v_mul_f32 v5, 2.0, v3
        y,
        0x060A_0AF3, // v_add_f32 v5, -1.0, v5
        0x7E0C_02F0, // v_mov_b32 v6, 0.5
        0x7E0E_02F2, // v_mov_b32 v7, 1.0
        0x7E10_02FF, // v_mov_b32 v8, 0.25
        0.25f32.to_bits(),
        0x7E14_02FF, // v_mov_b32 v10, 0.75
        0.75f32.to_bits(),
        0x7E12_02FF, // v_mov_b32 v9, triangle (0, 1, 2)
        TRIANGLE,
        0xF800_0941, // exp prim v9, off, off, off done
        0x0000_0009,
        0xF800_020F, // exp param0 (operands below)
        param0,
        0xF800_021F, // exp param1 v8, v10, v6, v7 (per primitive)
        0x0706_0A08,
        0xF800_08CF, // exp pos0 v4, v5, v6, v7 done
        0x0706_0504,
        0xBF81_0000, // s_endpgm
    ];
    let output = |row, param| VsOutput {
        usage: Usage::Generic,
        row,
        param,
        fp16: false,
        pack2: false,
    };
    let native = NativeProgram {
        stage: HwStage::Ms,
        wave64: false,
        vgprs: 12,
        layout: vec![],
        used: vec![],
        io: StageIo::Ms(MeshIo {
            outputs: vec![output(row as u8, 0), output(0, 0x81)],
            clip_cntl: 0,
            threads: 32,
            max_vertices: 32,
            max_primitives: 32,
            topology: 2,
            lds_bytes: 0,
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let osg1 = super::container::signature(
        &[element("SV_Position", 3, 0, 1 - row, 0xF), element("TEXCOORD", 0, 0, row, 0xF)],
        false,
    );
    let psg1 = super::container::signature(&[element("PRIMCOLOR", 0, 0, 0, 0xF)], false);
    let bytes = crate::dxbc::build(&[(crate::dxbc::FourCC::OSG1, &osg1), (crate::dxbc::FourCC::PSG1, &psg1)]);
    let c = Container::parse(&bytes).unwrap();
    let p = ir::build(&native.patched_code(), native.wave64, native.vgprs).unwrap();
    let st = structure::structure(&p).unwrap();
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).unwrap();
    let io = io::raise(&p, &native).unwrap();
    emit_mesh_compute(&c, &native, &p, &st, &io, &res).unwrap()
}

/// A pixel shader writing (TEXCOORD0.x, PRIMCOLOR0.x, PRIMCOLOR0.y, 1),
/// its per-primitive input at row 2 (not the primitive signature's row 0).
fn attribute_ps() -> HostShader {
    use super::bitcode::{Attr, Term};
    let mut s = super::shader::Shader::new(true);
    s.inputs = vec![
        element("SV_Position", 3, 4, 0, 0),
        element("TEXCOORD", 0, 2, 1, 1),
        element("PRIMCOLOR", 0, 1, 2, 3),
    ];
    s.outputs = vec![element("SV_Target", 16, 0, 0, 0xF)];
    let b = s.entry;
    let load = |s: &mut super::shader::Shader, id: u32, col: u8| {
        let args = [s.m.i32(id), s.m.i32(0), s.m.i8(col), s.m.undef(s.t.i32)];
        let f32t = s.t.f32;
        s.op(b, "loadInput.f32", Attr::ReadNone, f32t, 4, &args)
    };
    let values = [load(&mut s, 1, 0), load(&mut s, 2, 0), load(&mut s, 2, 1), s.m.f32(1.0f32.to_bits())];
    for (c, v) in values.into_iter().enumerate() {
        let args = [s.m.i32(0), s.m.i32(0), s.m.i8(c as u8), v];
        let void = s.t.void;
        s.op(b, "storeOutput.f32", Attr::NoUnwind, void, 5, &args);
    }
    s.m.terminate(b, Term::Ret);
    HostShader {
        dxil: s.finish(),
        ..constant_ps()
    }
}

/// The layout of a program with vertex and per-primitive outputs: per
/// group 32 primitive dwords, 32 x 4 per-primitive dwords, 32 x 8 vertex
/// dwords (position then TEXCOORD0).
#[test]
fn per_primitive_outputs_take_their_place_in_the_layout() {
    let f = attributed_mesh();
    assert_eq!((f.layout.vertex_dwords(), f.layout.primitive_dwords()), (8, 4));
    assert_eq!(f.layout.group_bytes(), 4 * (32 + 32 * 4 + 32 * 8));
    validate("compute form", &f.cs.dxil);
    let vs = mesh_fallback_vs(&f.layout, Some(&attribute_ps().dxil)).unwrap();
    validate("vertex shader", &vs.dxil);
    // The vertex shader declares the per-primitive output where the pixel
    // shader reads it (row 2). (`OSG1` carries no interpolation mode.)
    let c = Container::parse(&vs.dxil).unwrap();
    let outputs = super::signature(c.part(crate::dxbc::FourCC::OSG1).unwrap().data).unwrap();
    let prim = outputs.iter().find(|e| e.name == "PRIMCOLOR").unwrap();
    assert_eq!(prim.row, Some(2));
    let texcoord = outputs.iter().find(|e| e.name == "TEXCOORD").unwrap();
    assert_eq!(texcoord.row, Some(1));
}

/// A vertex output and a per-primitive output reach the pixel shader
/// through the fallback, over two groups.
#[test]
fn fallback_outputs_reach_the_pixel_shader() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let f = attributed_mesh();
    let ps = attribute_ps();
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            continue;
        };
        let texels = fallback_draw(&host, &f, &ps, 2).unwrap_or_else(|e| panic!("{label}: {e}"));
        let want = [0.5, 0.25, 0.75, 1.0];
        let bad: Vec<_> = texels
            .iter()
            .filter(|t| t.iter().zip(want).any(|(a, b)| (a - b).abs() > 1e-5))
            .collect();
        assert!(bad.is_empty(), "{label}: {} of 256 texels, first {:?}", bad.len(), bad[0]);
    }
}

/// The indirect form of the fallback, as the GPU crate's indirect mesh path
/// records it: an indirect dispatch of the largest record's group count,
/// then one indirect draw per record. Records of no groups draw nothing;
/// the triangle covers the target once any record has a group, culled or
/// not as the direct draws.
#[test]
fn indirect_fallback_draws_each_record() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let ps = constant_ps();
    let mut ran = 0;
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {label} device; skipped");
            continue;
        };
        for (prim, records, lit_all) in [
            (TRIANGLE, vec![0, 3, 1], true),
            (TRIANGLE | EDGE_FLAGS, vec![2], true),
            (TRIANGLE, vec![0, 0], false),
            (TRIANGLE | EDGE_FLAGS | CULL, vec![1, 2], false),
        ] {
            let f = triangle_fallback(prim, 4.0);
            let texels = fallback_draw_records(&host, &f, &ps, 0, records.clone())
                .unwrap_or_else(|e| panic!("{label}, {prim:#x}: {e}"));
            let lit = texels.iter().filter(|t| t[3] != 0.0).count();
            if lit_all {
                assert!(
                    texels.iter().all(|t| *t == [1.0, 0.5, 0.25, 1.0]),
                    "{label}, {prim:#x}, records {records:?}: {lit} of 256 texels lit"
                );
            } else {
                assert_eq!(lit, 0, "{label}, {prim:#x}, records {records:?}: texels lit");
            }
        }
        eprintln!("{label}: indirect fallback drew");
        ran += 1;
    }
    assert!(ran > 0 || Host::new(false).is_err(), "no device ran");
}

/// The triangle mesh program of `mod.rs` behind `s_mov_b32 m0, request` and
/// `s_sendmsg(GS_ALLOC_REQ)` (`request = vertices | primitives << 12`), in
/// the fallback's compute form, with `VICTORY_MESH_DYN_COUNTS` set to `dyn_counts`.
fn requesting_fallback(request: u32, dyn_counts: bool) -> MeshFallback {
    let (bytes, mut native) = triangle_mesh_program(TRIANGLE, 4.0);
    let prefix = [
        0xBEFC_03FFu32, // s_mov_b32 m0, literal
        request,
        0xBF90_0009, // s_sendmsg sendmsg(MSG_GS_ALLOC_REQ)
    ];
    let mut code: Vec<u8> = prefix.iter().flat_map(|w| w.to_le_bytes()).collect();
    code.extend_from_slice(&native.code);
    native.code = code;
    let c = Container::parse(&bytes).unwrap();
    let p = ir::build(&native.patched_code(), native.wave64, native.vgprs).unwrap();
    let st = structure::structure(&p).unwrap();
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).unwrap();
    let io = io::raise(&p, &native).unwrap();
    super::with_mesh_dyn_counts(dyn_counts, || emit_mesh_compute(&c, &native, &p, &st, &io, &res))
        .unwrap_or_else(|e| panic!("{request:#x}: {e}"))
}

/// With `VICTORY_MESH_DYN_COUNTS=1` the compute form culls by the counts the
/// program asks for, as the console's hardware drops what lies past them:
/// with one primitive of three vertices the triangle (0, 1, 2) covers the
/// target; with no primitive, or two vertices (its corner 2 past them),
/// nothing is lit. Without the switch the counts are the declared maxima and
/// it is drawn every time; the two forms differ, and dxil.dll takes both.
#[test]
fn fallback_culls_past_the_requested_counts() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    const DRAWN: u32 = 3 | 1 << 12;
    for request in [DRAWN, 3, 2 | 1 << 12] {
        let plain = requesting_fallback(request, false);
        let counted = requesting_fallback(request, true);
        assert_ne!(plain.cs.dxil, counted.cs.dxil, "{request:#x}: the switch changed nothing");
        validate("compute form with dynamic counts", &counted.cs.dxil);
    }
    let ps = constant_ps();
    let mut ran = 0;
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {label} device; skipped");
            continue;
        };
        for request in [DRAWN, 3, 2 | 1 << 12] {
            for (dyn_counts, drawn) in [(false, true), (true, request == DRAWN)] {
                let f = requesting_fallback(request, dyn_counts);
                let texels = fallback_draw(&host, &f, &ps, 1)
                    .unwrap_or_else(|e| panic!("{label}, {request:#x}: {e}"));
                let lit = texels.iter().filter(|t| t[3] != 0.0).count();
                if drawn {
                    assert_eq!(lit, 256, "{label}, {request:#x}, dynamic {dyn_counts}: {lit} of 256 texels lit");
                } else {
                    assert_eq!(lit, 0, "{label}, {request:#x}: a primitive past the counts lit texels");
                }
            }
        }
        eprintln!("{label}: fallback culled past the requested counts");
        ran += 1;
    }
    assert!(ran > 0 || Host::new(false).is_err(), "no device ran");
}

/// A pixel shader as one translated for a host without barycentrics
/// reads it: the stand-in weights of vertices 1 and 2 (`BARY_NAME`,
/// perspective, row 5) and vertex 1's copy of TEXCOORD0 (`VERTEX_NAMES[1]`,
/// index 4: register 1, column 0; row 6). It writes (the weights' sum, the
/// copy's x, weight 1, 1).
fn bary_stand_in_ps() -> HostShader {
    use super::bitcode::{Attr, Bin, Term};
    use super::mesh_fallback::{BARY_NAME, VERTEX_NAMES};
    let mut s = super::shader::Shader::new(true);
    let bary = super::container::SigElement { cols: 2, ..element(BARY_NAME, 0, 2, 5, 3) };
    let copy = super::container::SigElement { index: 4, ..element(VERTEX_NAMES[1], 0, 1, 6, 1) };
    s.inputs = vec![element("SV_Position", 3, 4, 0, 0), element("TEXCOORD", 0, 2, 1, 0), bary, copy];
    s.outputs = vec![element("SV_Target", 16, 0, 0, 0xF)];
    let b = s.entry;
    let load = |s: &mut super::shader::Shader, id: u32, col: u8| {
        let args = [s.m.i32(id), s.m.i32(0), s.m.i8(col), s.m.undef(s.t.i32)];
        let f32t = s.t.f32;
        s.op(b, "loadInput.f32", Attr::ReadNone, f32t, 4, &args)
    };
    let [w1, w2] = [load(&mut s, 2, 0), load(&mut s, 2, 1)];
    let sum = s.m.bin(b, Bin::Add, w1, w2);
    let values = [sum, load(&mut s, 3, 0), w1, s.m.f32(1.0f32.to_bits())];
    for (c, v) in values.into_iter().enumerate() {
        let args = [s.m.i32(0), s.m.i32(0), s.m.i8(c as u8), v];
        let void = s.t.void;
        s.op(b, "storeOutput.f32", Attr::NoUnwind, void, 5, &args);
    }
    s.m.terminate(b, Term::Ret);
    HostShader {
        dxil: s.finish(),
        ..constant_ps()
    }
}

/// The vertex shader writes the stand-ins at the registers the pixel
/// shader reads them from.
#[test]
fn barycentric_stand_ins_take_the_pixel_shaders_registers() {
    use super::mesh_fallback::{BARY_NAME, VERTEX_NAMES};
    let f = attributed_mesh();
    let vs = mesh_fallback_vs(&f.layout, Some(&bary_stand_in_ps().dxil)).unwrap();
    validate("vertex shader", &vs.dxil);
    let c = Container::parse(&vs.dxil).unwrap();
    let outputs = super::signature(c.part(crate::dxbc::FourCC::OSG1).unwrap().data).unwrap();
    let bary = outputs.iter().find(|e| e.name == BARY_NAME).unwrap();
    assert_eq!((bary.row, bary.cols), (Some(5), 2));
    let copy = outputs.iter().find(|e| e.name == VERTEX_NAMES[1]).unwrap();
    assert_eq!((copy.row, copy.index), (Some(6), 4));
}

/// Through the fallback the weights of vertices 1 and 2 stay within the
/// triangle (each and their sum between 0 and 1) and vary over it, and
/// vertex 1's copy holds TEXCOORD0 (0.5 at every vertex).
#[test]
fn barycentric_stand_ins_reach_the_pixel_shader() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let f = attributed_mesh();
    let ps = bary_stand_in_ps();
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            continue;
        };
        let texels = fallback_draw(&host, &f, &ps, 1).unwrap_or_else(|e| panic!("{label}: {e}"));
        let bad: Vec<_> = texels
            .iter()
            .filter(|t| !(-1e-4..=1.0001).contains(&t[0]) || (t[1] - 0.5).abs() > 1e-5 || !(0.0..=1.0).contains(&t[2]))
            .collect();
        assert!(bad.is_empty(), "{label}: {} of 256 texels, first {:?}", bad.len(), bad[0]);
        let (lo, hi) = texels.iter().fold((f32::MAX, f32::MIN), |(l, h), t| (l.min(t[2]), h.max(t[2])));
        assert!(hi - lo > 0.25, "{label}: weight 1 only from {lo} to {hi}");
    }
}
