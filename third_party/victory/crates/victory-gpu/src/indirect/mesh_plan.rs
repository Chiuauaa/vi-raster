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

/// Most records one indirect mesh execution through the fallback takes.
pub(crate) const MOST_RECORDS: u32 = 1 << 20;

pub(crate) const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=5, b0), SRV(t0), SRV(t1), UAV(u0)"
cbuffer Plan : register(b0) {
    uint stride;
    uint records;
    uint has_count;
    uint cap;
    uint vertices_per_group;
};
ByteAddressBuffer args : register(t0);
ByteAddressBuffer count_buf : register(t1);
RWByteAddressBuffer plan : register(u0);
groupshared uint largest;
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint lane : SV_GroupIndex) {
    if (lane == 0) {
        largest = 0;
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
        }
        uint was;
        InterlockedMax(largest, groups, was);
        plan.Store4(16 + 16 * k, uint4(groups * vertices_per_group, 1, 0, 0));
    }
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0) {
        plan.Store3(0, uint3(largest, 1, 1));
    }
}
"#;

/// What a plan is made of: records `stride` bytes apart, how many, the
/// output buffer's cap in groups, vertices a group draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spec {
    pub(crate) stride: u32,
    pub(crate) records: u32,
    pub(crate) cap: u32,
    pub(crate) vertices_per_group: u32,
}

impl Spec {
    /// The pass's root constants.
    fn constants(&self, has_count: bool) -> [u32; 5] {
        [self.stride, self.records, u32::from(has_count), self.cap, self.vertices_per_group]
    }

    /// Bytes of the plan; `None` past [`MOST_RECORDS`] records or with a
    /// stride shorter than a mesh record or not on 4 bytes.
    pub(crate) fn bytes(&self) -> Option<u64> {
        let fits = self.records <= MOST_RECORDS && self.stride >= DISPATCH_STRIDE && self.stride.is_multiple_of(4);
        fits.then(|| DRAWS_AT + u64::from(self.records) * u64::from(DRAW_STRIDE))
    }
}

/// The plan's pipeline, made on first use.
fn pass() -> Option<&'static Clamp> {
    static PASS: std::sync::OnceLock<Option<Clamp>> = std::sync::OnceLock::new();
    PASS.get_or_init(|| {
        let made = host().ok_or_else(windows::core::Error::empty).and_then(|h| compile(&h.device, SOURCE, "mesh plan"));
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
/// so) and the count at GPU address `count`. Replaces the list's compute
/// root signature and pipeline. False, with nothing recorded, if the pass
/// is not available or the addresses are not on 4 bytes.
pub(crate) fn record(
    list: &HostList,
    (args, at): (&ID3D12Resource, u64),
    count: Option<u64>,
    plan: &ID3D12Resource,
    spec: Spec,
) -> bool {
    let Some(c) = pass() else {
        return false;
    };
    // SAFETY: live buffers.
    let (args_gpu, plan_gpu) = unsafe { (args.GetGPUVirtualAddress() + at, plan.GetGPUVirtualAddress()) };
    if !args_gpu.is_multiple_of(4) || count.is_some_and(|c| !c.is_multiple_of(4)) || spec.bytes().is_none() {
        return false;
    }
    record_on(&list.list, c, (args, args_gpu), count, (plan, plan_gpu), spec);
    true
}

/// [`record`]'s commands on `l` with the pass `c`, at GPU addresses checked.
pub(super) fn record_on(
    l: &ID3D12GraphicsCommandList,
    c: &Clamp,
    (args, args_gpu): (&ID3D12Resource, u64),
    count: Option<u64>,
    (plan, plan_gpu): (&ID3D12Resource, u64),
    spec: Spec,
) {
    let constants = spec.constants(count.is_some());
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
        l.Dispatch(1, 1, 1);
        l.ResourceBarrier(&[
            transition(args, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
            transition(plan, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
        ]);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_take_a_record_per_draw_and_refuse_odd_layouts() {
        let spec = Spec { stride: 12, records: 3, cap: 100, vertices_per_group: 96 };
        assert_eq!(spec.bytes(), Some(16 + 3 * 16));
        assert_eq!(spec.constants(true), [12, 3, 1, 100, 96]);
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
}
