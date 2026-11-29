//! The stand-in's passes on the card, on depths and light made here: a wall
//! facing the eye and the inside of a corner, 6 m away.

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::Interface;

use super::*;

/// A queue of the test's own, waited for after every list.
struct Gpu {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: windows::Win32::Foundation::HANDLE,
    value: u64,
    /// Upload buffers alive until the list ran.
    uploads: Vec<ID3D12Resource>,
}

impl Gpu {
    fn new() -> Option<Gpu> {
        let host = host()?;
        let device = host.device.clone();
        // SAFETY: plain creations.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .ok()?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).ok()?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).ok()?;
            list.Close().ok()?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
            let event = CreateEventW(None, false, false, None).ok()?;
            Some(Gpu { device, queue, allocator, list, fence, event, value: 0, uploads: Vec::new() })
        }
    }

    /// Records with `f` and runs it to the end.
    fn run(&mut self, f: impl FnOnce(&mut Gpu)) {
        // SAFETY: the list's last run is over (waited for below).
        unsafe {
            self.allocator.Reset().unwrap();
            self.list.Reset(&self.allocator, None).unwrap();
        }
        f(self);
        // SAFETY: an open list; the fence and event are ours.
        unsafe {
            self.list.Close().unwrap();
            self.queue.ExecuteCommandLists(&[Some(self.list.cast().unwrap())]);
            self.value += 1;
            self.queue.Signal(&self.fence, self.value).unwrap();
            if self.fence.GetCompletedValue() < self.value {
                self.fence.SetEventOnCompletion(self.value, self.event).unwrap();
                WaitForSingleObject(self.event, INFINITE);
            }
            self.device.GetDeviceRemovedReason().unwrap();
        }
        self.uploads.clear();
    }

    fn buffer(&self, kind: D3D12_HEAP_TYPE, bytes: u64, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation.
        unsafe {
            self.device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    state,
                    None,
                    &mut made,
                )
                .unwrap();
        }
        made.unwrap()
    }

    /// Sets `to` (a buffer in the common state) to `bytes`, in this list.
    fn fill(&mut self, to: &ID3D12Resource, bytes: &[u8]) {
        let from = self.buffer(D3D12_HEAP_TYPE_UPLOAD, bytes.len() as u64, D3D12_RESOURCE_STATE_GENERIC_READ);
        // SAFETY: an upload buffer of that size; an open list.
        unsafe {
            let mut at = std::ptr::null_mut();
            from.Map(0, None, Some(&mut at)).unwrap();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len());
            from.Unmap(0, None);
            self.list.CopyBufferRegion(to, 0, &from, 0, bytes.len() as u64);
        }
        self.uploads.push(from);
    }

    /// The bytes of a buffer in the common state (a list of its own).
    fn read(&mut self, from: &ID3D12Resource, bytes: u64) -> Vec<u8> {
        let to = self.buffer(D3D12_HEAP_TYPE_READBACK, bytes, D3D12_RESOURCE_STATE_COPY_DEST);
        // SAFETY: an open list; both buffers at least that large.
        self.run(|g| unsafe { g.list.CopyBufferRegion(&to, 0, from, 0, bytes) });
        // SAFETY: a readback buffer the card is done with.
        unsafe {
            let mut at = std::ptr::null_mut();
            to.Map(0, None, Some(&mut at)).unwrap();
            let out = std::slice::from_raw_parts(at.cast::<u8>(), bytes as usize).to_vec();
            to.Unmap(0, None);
            out
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: our own event.
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

/// An R11G11B10 texel of positive normal values.
fn r11g11b10(c: [f32; 3]) -> u32 {
    let part = |x: f32, bits: u32| -> u32 {
        if x <= 0.0 {
            return 0;
        }
        let e = x.log2().floor();
        let m = ((x / e.exp2() - 1.0) * (1u32 << bits) as f32).round() as u32;
        (((e as i32 + 15) as u32) << bits) | m.min((1 << bits) - 1)
    };
    part(c[0], 6) | (part(c[1], 6) << 11) | (part(c[2], 5) << 22)
}

/// The light written, from its R9G9B9E5 texel.
fn unpack(v: u32) -> [f32; 3] {
    let s = (f32::from((v >> 27) as u8) - 24.0).exp2();
    [(v & 511) as f32 * s, ((v >> 9) & 511) as f32 * s, ((v >> 18) & 511) as f32 * s]
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Depths a scene's pixels see, as the passes read them (`near / z`).
fn depths(size: [u32; 2], z: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let (w, h) = (size[0] as f32, size[1] as f32);
    let mut out = Vec::new();
    for y in 0..size[1] {
        for x in 0..size[0] {
            // The ray's slope across and down, as `seen` has it.
            let rx = ((x as f32 + 0.5) / w * 2.0 - 1.0) * 0.45 * w / h;
            let ry = ((y as f32 + 0.5) / h * 2.0 - 1.0) * 0.45;
            out.push(0.1 / z(rx, ry));
        }
    }
    out
}

/// A wall facing the eye, 6 m away.
fn wall(size: [u32; 2]) -> Vec<f32> {
    depths(size, |_, _| 6.0)
}

/// The inside of an upright corner of two walls at right angles, its edge
/// 6 m straight ahead (`z = 6 - |x|`).
fn corner(size: [u32; 2]) -> Vec<f32> {
    depths(size, |rx, _| 6.0 / (1.0 + rx.abs()))
}

/// The textures the title's programs would have: its depth, the diffuse
/// light its resolve wrote, the light visible surfaces send out; and their
/// views in a heap of their own.
struct Scene {
    size: [u32; 2],
    _depth: ID3D12Resource,
    light: ID3D12Resource,
    _radiance: ID3D12Resource,
    heap: ID3D12DescriptorHeap,
    step: u64,
}

impl Scene {
    fn new(gpu: &mut Gpu, size: [u32; 2], depth: &[f32], light: &[u32], radiance: &[u32]) -> Scene {
        let texture = |format, uav: bool| -> ID3D12Resource {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(size[0]),
                Height: size[1],
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: if uav { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE },
                ..Default::default()
            };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: a plain creation.
            unsafe {
                gpu.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut made,
                    )
                    .unwrap();
            }
            made.unwrap()
        };
        let d = texture(DXGI_FORMAT_R32_FLOAT, false);
        let l = texture(DXGI_FORMAT_R32_UINT, true);
        let r = texture(DXGI_FORMAT_R11G11B10_FLOAT, true);
        let words = |v: &[u32]| v.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let depth_words: Vec<u32> = depth.iter().map(|f| f.to_bits()).collect();
        gpu.run(|g| {
            upload(g, &d, size, &words(&depth_words));
            upload(g, &l, size, &words(light));
            upload(g, &r, size, &words(radiance));
            // SAFETY: an open list; textures in the copy's state.
            unsafe {
                g.list.ResourceBarrier(&[
                    crate::host::transition(&d, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
                    crate::host::transition(&l, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                    crate::host::transition(&r, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                ]);
            }
        });
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: plain creations of a heap and views into it.
        unsafe {
            let heap: ID3D12DescriptorHeap = gpu
                .device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: 3,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            let step = u64::from(gpu.device.GetDescriptorHandleIncrementSize(kind));
            let at = |i: u64| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + (i * step) as usize };
            let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
            };
            gpu.device.CreateShaderResourceView(&d, Some(&srv), at(0));
            for (i, t, format) in [(1, &l, DXGI_FORMAT_R32_UINT), (2, &r, DXGI_FORMAT_R11G11B10_FLOAT)] {
                let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                gpu.device.CreateUnorderedAccessView(t, None, Some(&uav), at(i));
            }
            Scene { size, _depth: d, light: l, _radiance: r, heap, step }
        }
    }

    fn views(&self, role: Role) -> Views {
        // SAFETY: a query of our heap.
        let start = unsafe { self.heap.GetGPUDescriptorHandleForHeapStart().ptr };
        let at = |i: u64| D3D12_GPU_DESCRIPTOR_HANDLE { ptr: start + i * self.step };
        Views {
            image: at(if role == Role::Radiance { 2 } else { 1 }),
            depth: at(0),
            size: self.size,
            slices: 1,
        }
    }

    /// Records the passes after `role` in the open list.
    fn record(&self, gpu: &Gpu, pass: &Pass, role: Role, knobs: &Knobs) {
        // SAFETY: an open list; our heap.
        unsafe { gpu.list.SetDescriptorHeaps(&[Some(self.heap.clone())]) };
        super::record(&gpu.list, pass, role, &self.views(role), knobs);
    }

    /// The light the resolve's image holds.
    fn light(&self, gpu: &mut Gpu) -> Vec<u32> {
        let mut back = None;
        gpu.run(|g| {
            // SAFETY: an open list; the image in the passes' state.
            unsafe {
                g.list.ResourceBarrier(&[crate::host::transition(
                    &self.light,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
            }
            back = Some(read_back(g, &self.light));
            // SAFETY: as above.
            unsafe {
                g.list.ResourceBarrier(&[crate::host::transition(
                    &self.light,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                )]);
            }
        });
        let (buffer, footprint) = back.expect("a readback");
        let pitch = footprint.Footprint.RowPitch as usize;
        let mut out = Vec::new();
        // SAFETY: a readback buffer the card is done with, of that footprint.
        unsafe {
            let mut at = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut at)).unwrap();
            let start = at.cast::<u8>().add(footprint.Offset as usize);
            for y in 0..self.size[1] as usize {
                let row = std::slice::from_raw_parts(start.add(y * pitch), self.size[0] as usize * 4);
                out.extend(row.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())));
            }
            buffer.Unmap(0, None);
        }
        out
    }
}

/// A copy of `from` (in the copy's state) into a readback buffer, in this
/// list, and where in it the texels are.
fn read_back(gpu: &Gpu, from: &ID3D12Resource) -> (ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT) {
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut total = 0;
    // SAFETY: a live texture; outputs for one subresource.
    unsafe {
        let desc = from.GetDesc();
        gpu.device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut total));
    }
    let to = gpu.buffer(D3D12_HEAP_TYPE_READBACK, total, D3D12_RESOURCE_STATE_COPY_DEST);
    // SAFETY: an open list; both live; the buffer that large.
    unsafe {
        let dst = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&to),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
        };
        let src = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(from),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        gpu.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
    }
    (to, footprint)
}

/// Copies `bytes` (rows of `size[0]` 4-byte texels) into `to`, in the
/// copy's state.
fn upload(gpu: &mut Gpu, to: &ID3D12Resource, size: [u32; 2], bytes: &[u8]) {
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut total = 0;
    // SAFETY: a live texture; outputs for one subresource.
    unsafe {
        let desc = to.GetDesc();
        gpu.device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut total));
    }
    let pitch = footprint.Footprint.RowPitch as usize;
    let row = size[0] as usize * 4;
    let mut staged = vec![0u8; total as usize];
    for y in 0..size[1] as usize {
        staged[footprint.Offset as usize + y * pitch..][..row].copy_from_slice(&bytes[y * row..][..row]);
    }
    let from = gpu.buffer(D3D12_HEAP_TYPE_UPLOAD, total, D3D12_RESOURCE_STATE_GENERIC_READ);
    // SAFETY: an upload buffer of that size; an open list.
    unsafe {
        let mut at = std::ptr::null_mut();
        from.Map(0, None, Some(&mut at)).unwrap();
        std::ptr::copy_nonoverlapping(staged.as_ptr(), at.cast::<u8>(), staged.len());
        from.Unmap(0, None);
        let dst = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(to),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let src = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&from),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
        };
        gpu.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
    }
    gpu.uploads.push(from);
}

/// The passes of `source` (`all`: with those added for the occlusion), with
/// every buffer set to zero.
fn passes(gpu: &mut Gpu, source: &str, all: bool) -> Pass {
    let host = host().expect("a card");
    let pass = make_of(&gpu.device, source, all, |bytes| host.uav_buffer(bytes)).expect("the passes");
    gpu.run(|g| {
        for (b, bytes) in [
            (&pass.cells, CELL_BYTES),
            (&pass.points, POINT_BYTES),
            (&pass.stats, 256),
            (&pass.raw, CELLS * 16),
            (&pass.found, OCCLUSION_TEXELS * 4),
            (&pass.blurred, OCCLUSION_TEXELS * 4),
        ] {
            g.fill(b, &vec![0u8; bytes as usize]);
        }
    });
    pass
}

fn knobs() -> Knobs {
    Knobs {
        level: 1.0,
        constant: 0.0,
        shade: [1.0, 0.6],
        follow: 0.04,
        least: 1.0,
        most: 4.0,
        air: 0.0,
        probe: false,
        jump: 3.0,
        fresh: 0.0,
        dt: 0.033,
        occlusion: Occlusion { strength: 0.0, reach: 1.5, thin: 0.0 },
        smooth: 0.0,
        spread: 1.0,
    }
}

/// The passes as they were before the occlusion and the cells' smoothing.
const BASELINE: &str = include_str!("baseline.hlsl");

const SIZE: [u32; 2] = [320, 180];
const TEXELS: usize = (SIZE[0] * SIZE[1]) as usize;

/// The mean luminance written over pixels `xs` x `ys`.
fn mean_over(light: &[u32], xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> f32 {
    let mut sum = 0.0;
    let mut n = 0.0;
    for y in ys {
        for x in xs.clone() {
            sum += luma(unpack(light[(y * SIZE[0] + x) as usize]));
            n += 1.0;
        }
    }
    sum / n
}

#[test]
fn the_occlusion_darkens_a_corner_not_a_wall() {
    let Some(mut gpu) = Gpu::new() else {
        eprintln!("skipping: no D3D12 device");
        return;
    };
    // The constant everywhere, without the creases' shade: what changes is
    // the occlusion's alone.
    let mut k = knobs();
    k.constant = 1.0;
    k.shade = [0.0, 0.6];
    let mut light_of = |depth: Vec<f32>, k: &Knobs| -> Vec<u32> {
        let pass = passes(&mut gpu, SOURCE, true);
        let scene = Scene::new(&mut gpu, SIZE, &depth, &[0; TEXELS], &[0; TEXELS]);
        gpu.run(|g| scene.record(g, &pass, Role::Resolve, k));
        scene.light(&mut gpu)
    };
    let plain = light_of(wall(SIZE), &k);
    k.occlusion.strength = 1.0;
    let wall_lit = light_of(wall(SIZE), &k);
    let corner_lit = light_of(corner(SIZE), &k);
    let (mid, rows) = (SIZE[0] / 2, 70..110);
    let plain = mean_over(&plain, mid - 2..mid + 2, rows.clone());
    let wall = mean_over(&wall_lit, mid - 2..mid + 2, rows.clone());
    let edge = mean_over(&corner_lit, mid - 2..mid + 2, rows.clone());
    // 3 m from the edge along one wall: twice the reach from the other.
    let away = mean_over(&corner_lit, 266..272, rows.clone());
    eprintln!("constant 1: no occlusion {plain:.4}, wall {wall:.4}, corner's edge {edge:.4}, 3 m from it {away:.4}");
    assert!((wall - plain).abs() < 0.02 * plain, "an open wall is as lit with the occlusion");
    assert!(edge < 0.85 * wall, "the edge of a corner is darker");
    assert!(away > edge + 0.05 && away > 0.9 * wall, "away from the edge the walls are open again");
}

/// Grass in front of the ground: blades one pixel wide, every sixth column,
/// 0.7 m nearer than the wall behind them. Without the thin occluder
/// compensation the wall between them goes dark; with it the blades count
/// less and the wall is lit again, while a corner stays darker than a wall.
#[test]
fn thin_blades_in_front_darken_the_wall_less_with_compensation() {
    let Some(mut gpu) = Gpu::new() else {
        eprintln!("skipping: no D3D12 device");
        return;
    };
    let mut k = knobs();
    k.constant = 1.0;
    k.shade = [0.0, 0.6];
    let mut light_of = |depth: Vec<f32>, k: &Knobs| -> Vec<u32> {
        let pass = passes(&mut gpu, SOURCE, true);
        let scene = Scene::new(&mut gpu, SIZE, &depth, &[0; TEXELS], &[0; TEXELS]);
        gpu.run(|g| scene.record(g, &pass, Role::Resolve, k));
        scene.light(&mut gpu)
    };
    let mut blades = Vec::new();
    for _y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            blades.push(0.1 / if x % 6 == 0 { 5.3 } else { 6.0 });
        }
    }
    let between = |light: &[u32]| {
        let (mut sum, mut n) = (0.0, 0.0);
        for y in 70..110 {
            for x in (120..200).filter(|x| x % 6 == 3) {
                sum += luma(unpack(light[(y * SIZE[0] + x) as usize]));
                n += 1.0;
            }
        }
        sum / n
    };
    k.occlusion.strength = 1.0;
    let open = between(&light_of(wall(SIZE), &k));
    let plain = between(&light_of(blades.clone(), &k));
    k.occlusion.thin = 4.0;
    let thin = between(&light_of(blades, &k));
    let (mid, rows) = (SIZE[0] / 2, 70..110);
    let wall_thin = mean_over(&light_of(wall(SIZE), &k), mid - 2..mid + 2, rows.clone());
    let edge_thin = mean_over(&light_of(corner(SIZE), &k), mid - 2..mid + 2, rows);
    eprintln!("wall between blades: open {open:.4}, blades {plain:.4}, blades thin 4 {thin:.4}; corner {edge_thin:.4} of {wall_thin:.4}");
    assert!(plain < 0.9 * open, "the blades darken the wall without compensation");
    assert!(thin > plain + 0.5 * (open - plain), "with it, the wall gets most of its light back");
    assert!(edge_thin < 0.95 * wall_thin, "a corner stays darker than an open wall");
}

/// The title's leftover light and the light surfaces send out, varied.
fn inputs() -> (Vec<u32>, Vec<u32>) {
    let mut light = Vec::new();
    let mut radiance = Vec::new();
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            light.push((x * 7 % 512) | ((y * 5 % 512) << 9) | (((x + y) * 3 % 512) << 18) | ((13 + (x + y) % 4) << 27));
            let (fx, fy) = (x as f32 / SIZE[0] as f32, y as f32 / SIZE[1] as f32);
            radiance.push(r11g11b10([0.2 + fx, 0.5 + 0.3 * fy, 0.1 + 3.0 * fx * fy]));
        }
    }
    (light, radiance)
}

#[test]
fn with_both_off_the_light_is_as_before() {
    let Some(mut gpu) = Gpu::new() else {
        eprintln!("skipping: no D3D12 device");
        return;
    };
    let (light, radiance) = inputs();
    let depth = corner(SIZE);
    // (Estimate at 0.8; the constant.)
    for (level, constant) in [(0.8, 0.0), (0.0, 0.7)] {
        let mut k = knobs();
        k.level = level;
        k.constant = constant;
        let mut run = |source: &str, all: bool, k: &Knobs| -> (Vec<u32>, Vec<u8>, Vec<u8>) {
            let pass = passes(&mut gpu, source, all);
            let scene = Scene::new(&mut gpu, SIZE, &depth, &light, &radiance);
            // Three frames: the slow mean moves.
            for _ in 0..3 {
                gpu.run(|g| {
                    scene.record(g, &pass, Role::Radiance, k);
                    scene.record(g, &pass, Role::Resolve, k);
                });
            }
            let cells = gpu.read(&pass.cells, CELL_BYTES);
            let points = gpu.read(&pass.points, POINT_BYTES);
            (scene.light(&mut gpu), cells, points)
        };
        let before = run(BASELINE, false, &k);
        let now = run(SOURCE, true, &k);
        let differ = before.0.iter().zip(&now.0).filter(|(a, b)| a != b).count();
        eprintln!("level {level}, constant {constant}: {differ} of {TEXELS} texels differ");
        assert_eq!(differ, 0, "the light written is the same to the bit");
        assert!(before.1 == now.1, "the cells are the same");
        assert!(before.2 == now.2, "the points are the same");
        // The same comparison sees the occlusion (and so could fail).
        k.occlusion.strength = 1.0;
        let shut = run(SOURCE, true, &k);
        let changed = before.0.iter().zip(&shut.0).filter(|(a, b)| a != b).count();
        eprintln!("  with the occlusion: {changed} texels differ");
        assert!(changed > TEXELS / 10);
    }
}

/// Uniform light from the surfaces, for the cells.
fn uniform(v: f32) -> Vec<u32> {
    vec![r11g11b10([v, v, v]); TEXELS]
}

/// The cells' red, after keeping a frame with `radiance`.
fn keep_frame(gpu: &mut Gpu, pass: &Pass, radiance: &[u32], k: &Knobs) -> Vec<f32> {
    let scene = Scene::new(gpu, SIZE, &wall(SIZE), &[0; TEXELS], radiance);
    gpu.run(|g| scene.record(g, pass, Role::Radiance, k));
    floats(&gpu.read(&pass.cells, CELLS * 16)).chunks_exact(4).map(|c| c[0]).collect()
}

#[test]
fn a_cell_follows_its_light_by_its_share() {
    let Some(mut gpu) = Gpu::new() else {
        eprintln!("skipping: no D3D12 device");
        return;
    };
    let mut k = knobs();
    k.smooth = 0.25;
    k.spread = 1.5;
    let pass = passes(&mut gpu, SOURCE, true);
    // The first frame is taken as it is.
    let first = keep_frame(&mut gpu, &pass, &uniform(1.0), &k);
    assert!(first.iter().all(|v| (v - 1.0).abs() < 1e-4), "{:?}", &first[..4]);
    // Then a quarter of the way a frame toward a light a quarter brighter.
    let mut expected = 1.0f32;
    for frame in 1..=8 {
        let cells = keep_frame(&mut gpu, &pass, &uniform(1.25), &k);
        expected += 0.25 * (1.25 - expected);
        let worst = cells.iter().map(|v| (v - expected).abs()).fold(0.0f32, f32::max);
        eprintln!("frame {frame}: cell 0 {:.4}, expected {expected:.4}", cells[0]);
        assert!(worst < 2e-3, "frame {frame}: off by {worst}");
    }
    // Four times as bright: from no further than 4/1.5 at once.
    let cells = keep_frame(&mut gpu, &pass, &uniform(4.0), &k);
    let jumped = 4.0 / 1.5 + 0.25 * (4.0 - 4.0 / 1.5);
    eprintln!("after a jump to 4: {:.4} (expected {jumped:.4})", cells[0]);
    assert!((cells[0] - jumped).abs() < 2e-3);
}

/// Light from the surfaces in a checker of cells, 1 and 2, the other way
/// round every frame: as a cell flickers when lamps go in and out of it.
fn checker(frame: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            let (cx, cy) = (x * 64 / SIZE[0], y * 36 / SIZE[1]);
            out.push(r11g11b10([1.0 + ((cx + cy + frame) & 1) as f32; 3]));
        }
    }
    out
}

#[test]
fn a_flickering_cell_is_smoothed() {
    let Some(mut gpu) = Gpu::new() else {
        eprintln!("skipping: no D3D12 device");
        return;
    };
    let swing = |gpu: &mut Gpu, k: &Knobs| -> (f32, f32) {
        let pass = passes(gpu, SOURCE, true);
        let mut last = Vec::new();
        for frame in 0..24 {
            last.push(keep_frame(gpu, &pass, &checker(frame), k)[10 * 64 + 10]);
        }
        let (a, b) = (last[22], last[23]);
        ((a - b).abs(), 0.5 * (a + b))
    };
    let (raw, _) = swing(&mut gpu, &knobs());
    let mut k = knobs();
    k.smooth = 0.25;
    k.spread = 1.5;
    let (kept, mean) = swing(&mut gpu, &k);
    eprintln!("a cell's swing from frame to frame: {raw:.4} as it is, {kept:.4} kept (mean {mean:.4})");
    assert!(raw > 0.9);
    assert!(kept < 0.25, "the swing is smoothed");
    assert!((mean - 1.5).abs() < 0.1, "around the mean of what it shows");
}

/// Milliseconds on the card for the passes after `role`, the least of a
/// few runs.
fn timed(gpu: &mut Gpu, scene: &Scene, pass: &Pass, role: Role, k: &Knobs) -> f64 {
    // SAFETY: plain creations and queries.
    let (heap, back, frequency) = unsafe {
        let mut heap: Option<ID3D12QueryHeap> = None;
        gpu.device
            .CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut heap)
            .unwrap();
        let back = gpu.buffer(D3D12_HEAP_TYPE_READBACK, 16, D3D12_RESOURCE_STATE_COPY_DEST);
        (heap.unwrap(), back, gpu.queue.GetTimestampFrequency().unwrap())
    };
    let mut best = f64::MAX;
    for _ in 0..8 {
        gpu.run(|g| {
            // SAFETY: an open list; our heap and buffer.
            unsafe { g.list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0) };
            scene.record(g, pass, role, k);
            // SAFETY: as above.
            unsafe {
                g.list.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                g.list.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &back, 0);
            }
        });
        // SAFETY: a readback buffer the card is done with.
        let ticks = unsafe {
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            let t = std::slice::from_raw_parts(at.cast::<u64>(), 2).to_vec();
            back.Unmap(0, None);
            t
        };
        best = best.min(ticks[1].wrapping_sub(ticks[0]) as f64 * 1000.0 / frequency as f64);
    }
    best
}

/// What the occlusion and the smoothing cost on this card, at 1920x1080
/// and 1280x720 (printed; bounded loosely).
#[test]
fn the_cost_on_this_card() {
    let Some(mut gpu) = Gpu::new() else {
        eprintln!("skipping: no D3D12 device");
        return;
    };
    for size in [[1920u32, 1080], [1280, 720]] {
        let n = (size[0] * size[1]) as usize;
        let pass = passes(&mut gpu, SOURCE, true);
        let scene = Scene::new(&mut gpu, size, &corner(size), &vec![0; n], &vec![r11g11b10([1.0; 3]); n]);
        let mut k = knobs();
        let keep = timed(&mut gpu, &scene, &pass, Role::Radiance, &k);
        let off = timed(&mut gpu, &scene, &pass, Role::Resolve, &k);
        k.occlusion.strength = 1.0;
        let on = timed(&mut gpu, &scene, &pass, Role::Resolve, &k);
        k.smooth = 0.25;
        k.spread = 1.5;
        let kept = timed(&mut gpu, &scene, &pass, Role::Radiance, &k);
        eprintln!(
            "{}x{}: after the resolve {off:.3} ms, with the occlusion {on:.3} ms (+{:.3}); keeping {keep:.3} ms, with the cells' means {kept:.3} ms (+{:.3})",
            size[0],
            size[1],
            on - off,
            kept - keep
        );
        assert!(on - off < 3.0, "the occlusion costs under 3 ms");
        assert!(kept - keep < 0.5, "the cells' means cost under half a millisecond");
    }
}
