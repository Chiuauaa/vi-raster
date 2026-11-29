//! Indirect mesh dispatches through the mesh fallback
//! (`crate::pipeline::mesh_fallback`). Their group counts are in GPU
//! memory: a pass of ours reads the clamped records (and the count, when
//! the title gives one) and writes the fallback's own arguments, the
//! *plan*:
//!
//! * at byte 0, a dispatch record (`D3D12_DISPATCH_ARGUMENTS`) of the
//!   largest group count of the active records, cut to the output buffer's
//!   cap: the compute pass runs it once;
//! * from byte [`DRAWS_AT`], one draw record (`D3D12_DRAW_ARGUMENTS`, 16
//!   bytes) per record the title asked for: `groups * vertices_per_group`
//!   vertices from vertex 0, none for a record past the count.
//!
//! The output buffer holds `cap` groups: no record writes or draws past
//! it. With `VICTORY_MESH_FIT` that room may be less than the buffer's
//! whole cap (`whole`); the records it cuts are counted on the card in the
//! list's budget words ([`CUT_AT`]), read with the notes the CPU already
//! reads. Without it the pass is the one before (no count, no budget
//! view: [`source`]) and nothing more is bound, written or read.
//!
//! One compute pass serves every record: the title's mesh signatures hold
//! one argument, so its records share every root argument and differ only
//! in their group count, and group `g` of each writes what group `g` of any
//! other writes. The draws then read the groups each record asked for, in
//! record order, as the mesh dispatches would have drawn them.

use windows::Win32::Graphics::Direct3D12::*;

use super::{Clamp, compile};
use crate::host::{HostList, host, transition};

/// Byte offset in the plan of the first draw record.
pub(crate) const DRAWS_AT: u64 = 16;

/// Bytes of one draw record (`D3D12_DRAW_ARGUMENTS`).
pub(crate) const DRAW_STRIDE: u32 = 16;

/// Bytes of the dispatch record (`D3D12_DISPATCH_ARGUMENTS`).
pub(crate) const DISPATCH_STRIDE: u32 = 12;

/// Byte offset in the list's budget words (`HostList::budget`) of the count
/// of records cut by a room less than the buffer's whole cap.
pub(crate) const CUT_AT: u32 = 20;

/// Most records one indirect mesh execution through the fallback takes.
pub(crate) const MOST_RECORDS: u32 = 1 << 20;

pub(crate) const SOURCE: &str = r#"
#ifndef FIT
#define FIT 0
#endif
#if FIT
#define RS "RootConstants(num32BitConstants=6, b0), SRV(t0), SRV(t1), UAV(u0), UAV(u1)"
#else
#define RS "RootConstants(num32BitConstants=6, b0), SRV(t0), SRV(t1), UAV(u0)"
#endif
cbuffer Plan : register(b0) {
    uint stride;
    uint records;
    uint has_count;
    uint cap;
    uint vertices_per_group;
    uint whole;
};
ByteAddressBuffer args : register(t0);
ByteAddressBuffer count_buf : register(t1);
RWByteAddressBuffer plan : register(u0);
#if FIT
RWByteAddressBuffer budget : register(u1);
groupshared uint cut;
#endif
groupshared uint largest;
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint lane : SV_GroupIndex) {
    if (lane == 0) {
        largest = 0;
#if FIT
        cut = 0;
#endif
    }
    GroupMemoryBarrierWithGroupSync();
    uint active = records;
    if (has_count != 0) {
        active = min(active, count_buf.Load(0));
    }
    for (uint k = lane; k < records; k += 64) {
        uint groups = 0;
        if (k < active) {
            uint3 g = args.Load3(k * stride);
            groups = (g.y == 0 || g.z == 0) ? 0 : min(g.x, cap);
            // Cut by a room less than the whole cap (VICTORY_MESH_FIT):
            // counted; past the whole cap it always was cut.
#if FIT
            if (g.y != 0 && g.z != 0 && g.x > cap && cap < whole) {
                uint c;
                InterlockedAdd(cut, 1, c);
            }
#endif
        }
        uint was;
        InterlockedMax(largest, groups, was);
        plan.Store4(16 + 16 * k, uint4(groups * vertices_per_group, 1, 0, 0));
    }
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0) {
        plan.Store3(0, uint3(largest, 1, 1));
#if FIT
        if (cut != 0) {
            uint t;
            budget.InterlockedAdd(20, cut, t);
        }
#endif
    }
}
"#;

/// What a plan is made of: records `stride` bytes apart, how many, the
/// room in groups the output buffer was made for, vertices a group draws,
/// and the buffer's whole cap (the room unless `VICTORY_MESH_FIT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spec {
    pub(crate) stride: u32,
    pub(crate) records: u32,
    pub(crate) cap: u32,
    pub(crate) vertices_per_group: u32,
    pub(crate) whole: u32,
}

impl Spec {
    /// The pass's root constants.
    fn constants(&self, has_count: bool) -> [u32; 6] {
        [self.stride, self.records, u32::from(has_count), self.cap, self.vertices_per_group, self.whole]
    }

    /// Bytes of the plan; `None` past [`MOST_RECORDS`] records or with a
    /// stride shorter than a mesh record or not on 4 bytes.
    pub(crate) fn bytes(&self) -> Option<u64> {
        let fits = self.records <= MOST_RECORDS && self.stride >= DISPATCH_STRIDE && self.stride.is_multiple_of(4);
        fits.then(|| DRAWS_AT + u64::from(self.records) * u64::from(DRAW_STRIDE))
    }
}

/// The pass's source: with `fit` (`VICTORY_MESH_FIT` on), the form that
/// counts the records its room cuts ([`CUT_AT`], a budget view at u1).
pub(crate) fn source(fit: bool) -> String {
    if fit { format!("#define FIT 1\n{SOURCE}") } else { SOURCE.to_owned() }
}

/// The plan's pipeline (the counting form with `VICTORY_MESH_FIT`), made on
/// first use.
fn pass(fit: bool) -> Option<&'static Clamp> {
    // Each form made on its first use: with the control file
    // (`crate::live`) `VICTORY_MESH_FIT` may switch while the title runs.
    static PASS: [std::sync::OnceLock<Option<Clamp>>; 2] = [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    PASS[usize::from(fit)].get_or_init(|| {
        let src = source(fit);
        let made = host().ok_or_else(windows::core::Error::empty).and_then(|h| compile(&h.device, &src, "mesh plan"));
        match made {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!(error = %e, "no mesh fallback plan: indirect mesh dispatches dropped");
                None
            }
        }
    })
    .as_ref()
}

/// Records the plan of `spec` into `plan` (in the common state; left
/// readable as indirect arguments) from the clamped records at `args`
/// (offset `at` of a scratch buffer readable as indirect arguments, left
/// so) and the count at GPU address `count`; with `VICTORY_MESH_FIT`,
/// records cut by the room are counted in the list's budget words
/// ([`CUT_AT`]). Replaces the list's compute
/// root signature and pipeline. False, with nothing recorded, if the pass
/// is not available or the addresses are not on 4 bytes.
pub(crate) fn record(
    list: &HostList,
    (args, at): (&ID3D12Resource, u64),
    count: Option<u64>,
    plan: &ID3D12Resource,
    spec: Spec,
) -> bool {
    // Asked once: the form and its budget view go together.
    let fit = crate::host::mesh_fit_on();
    let Some(c) = pass(fit) else {
        return false;
    };
    // (The list's budget is in use already: the clamp ran before.)
    let budget = if fit {
        let Some(b) = list.budget() else {
            return false;
        };
        Some(b)
    } else {
        None
    };
    // SAFETY: live buffers.
    let (args_gpu, plan_gpu) = unsafe { (args.GetGPUVirtualAddress() + at, plan.GetGPUVirtualAddress()) };
    if !args_gpu.is_multiple_of(4) || count.is_some_and(|c| !c.is_multiple_of(4)) || spec.bytes().is_none() {
        return false;
    }
    record_on(&list.list, c, (args, args_gpu), count, (plan, plan_gpu), budget, spec);
    true
}

/// [`record`]'s commands on `l` with the pass `c`, at GPU addresses checked.
pub(super) fn record_on(
    l: &ID3D12GraphicsCommandList,
    c: &Clamp,
    (args, args_gpu): (&ID3D12Resource, u64),
    count: Option<u64>,
    (plan, plan_gpu): (&ID3D12Resource, u64),
    budget: Option<u64>,
    spec: Spec,
) {
    let constants = spec.constants(count.is_some());
    #[cfg(feature = "diagnostics")]
    let span = crate::host::passes::begin(l, crate::host::passes::Kind::MeshFallback);
    // SAFETY: an open list; our root signature and pipeline; live buffers
    // in the states named (the title's count buffer is read through
    // implicit promotion, as the clamp reads it).
    unsafe {
        l.ResourceBarrier(&[
            transition(args, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
            transition(plan, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
        ]);
        l.SetComputeRootSignature(&c.root);
        l.SetPipelineState(&c.pso);
        l.SetComputeRoot32BitConstants(0, constants.len() as u32, constants.as_ptr().cast(), 0);
        l.SetComputeRootShaderResourceView(1, args_gpu);
        l.SetComputeRootShaderResourceView(2, count.unwrap_or(args_gpu));
        l.SetComputeRootUnorderedAccessView(3, plan_gpu);
        // The counting form only ([`source`]).
        if let Some(budget) = budget {
            l.SetComputeRootUnorderedAccessView(4, budget);
        }
        l.Dispatch(1, 1, 1);
        l.ResourceBarrier(&[
            transition(args, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
            transition(plan, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
        ]);
    }
    #[cfg(feature = "diagnostics")]
    crate::host::passes::end(l, span);
}

/// What the pass writes, worked out on the CPU: the plan's dwords for
/// records of `[x, y, z]` group counts and an optional count.
#[cfg(test)]
pub(super) fn expected(records: &[[u32; 3]], count: Option<u32>, cap: u32, vertices_per_group: u32) -> Vec<u32> {
    let active = count.map_or(records.len(), |c| (c as usize).min(records.len()));
    let groups: Vec<u32> = records
        .iter()
        .enumerate()
        .map(|(k, &[x, y, z])| if k >= active || y == 0 || z == 0 { 0 } else { x.min(cap) })
        .collect();
    let largest = groups.iter().copied().max().unwrap_or(0);
    let mut plan = vec![largest, 1, 1, 0];
    for g in groups {
        plan.extend([g * vertices_per_group, 1, 0, 0]);
    }
    plan
}

/// The records [`expected`]'s plan cuts by a room `cap` less than the
/// whole cap `whole` (counted at [`CUT_AT`]).
#[cfg(test)]
pub(super) fn expected_cut(records: &[[u32; 3]], count: Option<u32>, cap: u32, whole: u32) -> u32 {
    let active = count.map_or(records.len(), |c| (c as usize).min(records.len()));
    let cut = records[..active].iter().filter(|&&[x, y, z]| y != 0 && z != 0 && x > cap && cap < whole).count();
    cut as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_take_a_record_per_draw_and_refuse_odd_layouts() {
        let spec = Spec { stride: 12, records: 3, cap: 100, vertices_per_group: 96, whole: 400 };
        assert_eq!(spec.bytes(), Some(16 + 3 * 16));
        assert_eq!(spec.constants(true), [12, 3, 1, 100, 96, 400]);
        assert_eq!(Spec { stride: 8, ..spec }.bytes(), None);
        assert_eq!(Spec { stride: 14, ..spec }.bytes(), None);
        assert_eq!(Spec { records: MOST_RECORDS + 1, ..spec }.bytes(), None);
        assert_eq!(Spec { records: 0, ..spec }.bytes(), Some(16));
    }

    /// The largest active record runs once; each record draws its own
    /// groups, cut to the cap; records past the count and empty ones draw
    /// nothing.
    #[test]
    fn the_cpu_plan_runs_the_largest_record_and_draws_each() {
        let records = [[3, 1, 1], [70_000, 1, 1], [5, 0, 1], [9, 1, 1]];
        assert_eq!(
            expected(&records, None, 65_535, 96),
            vec![65_535, 1, 1, 0, 288, 1, 0, 0, 65_535 * 96, 1, 0, 0, 0, 1, 0, 0, 864, 1, 0, 0]
        );
        assert_eq!(
            expected(&records, Some(1), 65_535, 96),
            vec![3, 1, 1, 0, 288, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0]
        );
        assert_eq!(expected(&[], Some(4), 10, 3), vec![0, 1, 1, 0]);
    }

    /// Only records past a room less than the whole cap count as cut;
    /// empty records and records past the count do not.
    #[test]
    fn records_past_a_smaller_room_are_counted_as_cut() {
        let records = [[3, 1, 1], [700, 1, 1], [70_000, 1, 1], [900, 0, 1], [600, 1, 1]];
        assert_eq!(expected_cut(&records, None, 512, 65_535), 3);
        assert_eq!(expected_cut(&records, Some(2), 512, 65_535), 1);
        assert_eq!(expected_cut(&records, None, 65_535, 65_535), 0, "no room less than the cap: nothing counted");
        assert_eq!(expected_cut(&records, None, 512, 512), 0);
    }
}
