//! A stand-in for the indirect light the title traces rays for.
//!
//! With the ray-tracing structure builder off (`crate::pipeline::builder_runs`)
//! the title's rays find nothing. Its program that resolves the diffuse light
//! of its screen probes (`CS_ScreenProbes_TemporalResolve_*`) then leaves the
//! sky's light outdoors, nothing indoors (walls are black where no lamp or
//! sun reaches) and, in blocks of the picture's tiles, what the probes'
//! memory held. Right after that program the light is raised to an estimate
//! and bounded by a multiple of it.
//!
//! That a stand-in can be put there, and in which of the program's images,
//! is beloooo's find (VIctory-Belobug-AMD, 06031237, 4f45ab88, cd9f78ce,
//! GPL-3.0-or-later), which puts a constant there, shaded in creases from the
//! scene's depth. The estimate here is worked out from the frame instead, so
//! it follows the hour, the room and its lamps by itself: the light the
//! visible surfaces send out (the title keeps it for its own screen traces:
//! `CS_CacheScreenSpaceRadiance`, the frame before) is averaged in 64x36
//! cells, and every point gets the mean of the cells weighted by the share of
//! its surroundings they cover, as a directional value (first-order harmonics
//! at 160x90 points, taken between them by depth).
//!
//! What it assumes: what is not on screen sends out what is (with a slow
//! mean of the last seconds, so that turning into a dark corner is not black
//! at once). No occlusion but the creases'.
//!
//! `VICTORY_AMBIENT`:
//! - unset or `0`/`off`: the title's own output.
//! - a number: that share of the estimate (1: all of it).
//! - `constant:<level>`: the constant, as beloooo's fork has it.
//!
//! `VICTORY_AMBIENT_SHADE=<strength>,<radius in metres>` sets the creases.
//!
//! Over the stand-in (never the title's own light), the occlusion of the
//! surroundings, from the depth at half size (`VICTORY_AMBIENT_AO`, see
//! [`Occlusion`]), keeps the light of the room around off the inside of
//! corners, under furniture and in doorways; and each cell keeps its own
//! mean over the frames (`VICTORY_AMBIENT_SMOOTH`, see [`Smooth`]) so that
//! the light does not flicker as the view turns. Both at 0: the stand-in
//! as it was, to the bit.
//!
//! The air of a room is lit by the same probes: without rays they hold the
//! sky's light indoors too, a brown veil at sunset. `VICTORY_AMBIENT_AIR`
//! bounds what the air scatters by a multiple of the light around.

use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

use crate::host::{HostList, host};

/// Programs of the title the stand-in follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    /// Resolves the diffuse light.
    Resolve,
    /// Keeps the light visible surfaces send out.
    Radiance,
    /// Adds the lamps' light to what the air scatters (the last program
    /// that writes that volume before it is summed up along the view).
    Air,
}

/// The program's part in this, by its name in the container.
pub(crate) fn role(container: &[u8]) -> Option<Role> {
    let has = |name: &[u8]| container.windows(name.len()).any(|w| w == name);
    if has(b"CS_ScreenProbes_TemporalResolve") {
        Some(Role::Resolve)
    } else if has(b"CS_CacheScreenSpaceRadiance") {
        Some(Role::Radiance)
    } else if has(b"CS_AccumulateLocalLightInscatteringVolume") {
        Some(Role::Air)
    } else {
        None
    }
}

/// Where the resolve writes the diffuse light (R9G9B9E5 as 32-bit integers)
/// and reads the scene's depth, and where the other writes the light of
/// visible surfaces: root parameter and place in its table, in dwords.
pub(crate) const LIGHT: (u8, u32) = (1, 176);
pub(crate) const DEPTH: (u8, u32) = (0, 464);
pub(crate) const RADIANCE: (u8, u32) = (1, 16);
/// Where the light the air scatters is.
pub(crate) const AIR: (u8, u32) = (1, 32);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    Off,
    Estimate(f32),
    Constant(f32),
}

fn parse(set: &str) -> Set {
    let set = set.trim();
    let number = |t: &str| t.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
    match set.strip_prefix("constant:") {
        Some(level) => number(level).map_or(Set::Off, Set::Constant),
        None => number(set).map_or(Set::Off, Set::Estimate),
    }
}

fn set() -> Set {
    static SET: OnceLock<Set> = OnceLock::new();
    // (Diagnostics: the control file's value, once it gave one, `crate::live`.)
    #[cfg(feature = "diagnostics")]
    if let Some(value) = crate::live::value("VICTORY_AMBIENT") {
        return set_of(&value);
    }
    *SET.get_or_init(|| set_of(&std::env::var("VICTORY_AMBIENT").unwrap_or_default()))
}

fn set_of(value: &str) -> Set {
    match parse(value) {
        // With the band asked for and no share, the band's level.
        Set::Off => rt_band().map_or(Set::Off, |b| Set::Estimate(b.level)),
        set => set,
    }
}

/// With ray tracing (`VICTORY_AMBIENT_RT=<least>,<most>[,<level>]`; unset:
/// off, the title's own light whenever the builder runs): the diffuse light
/// the title's resolve leaves is kept between `least` and `most` times the
/// estimate (level: the share of the estimate when `VICTORY_AMBIENT` is not
/// set, 0.8). The title's traced light flickers and goes black indoors while
/// the structures its rays walk are partly wrong (reports/RT-FLICKER.md): its
/// detail stays inside the band, its swings and black rooms do not.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Band {
    least: f32,
    most: f32,
    level: f32,
}

pub(crate) fn rt_band() -> Option<Band> {
    static SET: OnceLock<Option<Band>> = OnceLock::new();
    *SET.get_or_init(|| {
        let band = parse_band(&std::env::var("VICTORY_AMBIENT_RT").ok()?)?;
        tracing::info!(least = band.least, most = band.most, level = band.level, "the stand-in keeps the traced indirect light in a band (VICTORY_AMBIENT_RT)");
        Some(band)
    })
}

fn parse_band(set: &str) -> Option<Band> {
    let mut parts = set.split(',').map(|p| p.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0));
    let least = parts.next().flatten()?;
    let most = parts.next().flatten().unwrap_or(4.0).max(least).max(1e-3);
    let level = parts.next().flatten().filter(|v| *v > 0.0).unwrap_or(0.8);
    Some(Band { least, most, level })
}

/// Whether the stand-in is on: set, and the title's rays find nothing (or
/// the band is asked for with them).
pub(crate) fn on() -> bool {
    set() != Set::Off && (rt_band().is_some() || !crate::pipeline::builder_runs())
}

/// The title's leftover light is kept between these multiples of the
/// estimate: with rays, the band's; without, at least the estimate and at
/// most four times it.
fn bounds() -> (f32, f32) {
    match rt_band() {
        Some(b) if crate::pipeline::builder_runs() => (b.least, b.most),
        _ => (1.0, 4.0),
    }
}

/// The most the air scatters, as a multiple of the light around
/// (`VICTORY_AMBIENT_AIR=<multiple>`; unset or 0: what the title has).
fn air() -> f32 {
    static SET: OnceLock<f32> = OnceLock::new();
    *SET.get_or_init(|| {
        let set = std::env::var("VICTORY_AMBIENT_AIR").unwrap_or_default();
        set.trim().parse().ok().filter(|v: &f32| v.is_finite() && *v > 0.0).unwrap_or(0.0)
    })
}

/// How the slow mean of the light around follows the frames
/// (`VICTORY_AMBIENT_SETTLE=<time constant in ms>[,<jump factor>[,<fresh
/// seconds>]]`; unset: 250,3; 0: 0.04 of the way a frame, as before, which is 25
/// frames: 0.8 s at the console's 30 frames a second, 2-4 s at 7-13). Set,
/// it is the same share of the way a second whatever the frame rate, and a
/// change by more than the jump factor (default 3; 0: none) is taken at
/// once. Fresh seconds (default 0: none): for that long after such a jump
/// the light the title's own resolve left is bounded by the estimate, not
/// four times it, rising back to four times by the end.
#[derive(Clone, Copy)]
struct Settle {
    ms: f32,
    jump: f32,
    fresh: f32,
}

fn settle() -> Option<Settle> {
    static SET: OnceLock<Option<Settle>> = OnceLock::new();
    *SET.get_or_init(|| {
        // Default on (250 ms, jump factor 3: reports/LIGHT-POPIN.md); `0`
        // gives the old 0.04 of the way a frame.
        let set = std::env::var("VICTORY_AMBIENT_SETTLE").unwrap_or_else(|_| "250,3".to_owned());
        let mut parts = set.split(',').map(|p| p.trim().parse::<f32>().ok());
        let ms = parts.next().flatten().filter(|v| v.is_finite() && *v > 0.0)?;
        let jump = parts.next().flatten().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(3.0);
        let fresh = parts.next().flatten().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0);
        tracing::info!(
            ms,
            jump,
            fresh,
            "the stand-in's mean of the light around settles by the clock (VICTORY_AMBIENT_SETTLE)"
        );
        Some(Settle { ms, jump, fresh })
    })
}

/// The share of the way the slow mean goes at this frame's keeping
/// ([`Role::Radiance`]; the other passes do not read it).
/// `ms`: [`frame_ms`] of this keeping.
fn follow(role: Role, ms: f32) -> f32 {
    match settle() {
        Some(settle) if role == Role::Radiance => 1.0 - (-ms / settle.ms).exp(),
        _ => 0.04,
    }
}

/// Milliseconds since the last keeping ([`Role::Radiance`], once a frame);
/// the first, and after a pause of over a second, as a frame of 30. Other
/// roles: the last answer.
fn frame_ms(role: Role) -> f32 {
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
    static LAST: AtomicU64 = AtomicU64::new(0);
    static DT: AtomicU32 = AtomicU32::new(0x4204_0000); // 33.0
    if role != Role::Radiance {
        return f32::from_bits(DT.load(Relaxed));
    }
    // (Asked twice in a keeping: the words and the share.)
    static ASKED: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    if ASKED.swap(now, Relaxed) == now {
        return f32::from_bits(DT.load(Relaxed));
    }
    let last = LAST.swap(now, Relaxed);
    let dt = match now.saturating_sub(last) {
        0 => 1.0,
        dt if last == 0 || dt > 1000 => 33.0,
        dt => dt as f32,
    };
    DT.store(dt.to_bits(), Relaxed);
    dt
}

/// Strength and radius of the creases' shade.
fn shade() -> [f32; 2] {
    static SET: OnceLock<[f32; 2]> = OnceLock::new();
    *SET.get_or_init(|| {
        let mut shade = [1.0, 0.6];
        let set = std::env::var("VICTORY_AMBIENT_SHADE").unwrap_or_default();
        for (to, v) in shade.iter_mut().zip(set.split(',')) {
            if let Ok(v) = v.trim().parse() {
                *to = v;
            }
        }
        shade
    })
}

/// The occlusion of the surroundings over the stand-in
/// (`VICTORY_AMBIENT_AO=<strength>[,<reach in metres>[,<thin>]]`, suggested 1,1.5;
/// unset, 0 or `off`: none, the stand-in as it was: off until seen in the
/// game; AnyXboxX's linux-nvidia profile sets it). Strength is the power the share of
/// open sky is raised to (2: darker); the reach is how far around a surface
/// other surfaces hide its sky. Found at half the image's size (a quarter
/// past 2560x1440), two planes of four steps a side a texel, blurred over
/// 5x5 texels by depth; it scales only the stand-in's light (and with it the
/// bound on what the title's resolve left), never the title's own lamps.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Occlusion {
    strength: f32,
    reach: f32,
    /// How much less an occluder counts the farther it stands in front of
    /// the surface along the view (XeGTAO's thin occluder compensation, MIT;
    /// 0: not at all, as before). Grass blades and fences in front of the
    /// ground hide its sky on both sides in the depth alone, and the stand-in
    /// was all the light it had (rays are off): the ground went black under
    /// the grass (reported 2026-11-29, Jason's house). Their distance along
    /// the view is stretched by `1 + thin` before the falloff.
    thin: f32,
}

/// The suggested setting; [`OCCLUSION`]'s reach is also the one a strength alone takes.
const OCCLUSION: Occlusion = Occlusion { strength: 1.0, reach: 1.5, thin: 0.0 };

fn parse_occlusion(set: Option<&str>) -> Occlusion {
    let Some(set) = set.map(str::trim) else {
        return Occlusion { strength: 0.0, ..OCCLUSION };
    };
    let mut parts = set.split(',').map(|p| p.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0));
    let strength = parts.next().flatten().unwrap_or(0.0);
    let reach = parts.next().flatten().filter(|v| *v > 0.0).unwrap_or(OCCLUSION.reach);
    let thin = parts.next().flatten().unwrap_or(OCCLUSION.thin);
    Occlusion { strength, reach, thin }
}

fn occlusion() -> Occlusion {
    static SET: OnceLock<Occlusion> = OnceLock::new();
    #[cfg(feature = "diagnostics")]
    if let Some(value) = crate::live::value("VICTORY_AMBIENT_AO") {
        return parse_occlusion(Some(&value));
    }
    *SET.get_or_init(|| {
        let set = parse_occlusion(std::env::var("VICTORY_AMBIENT_AO").ok().as_deref());
        tracing::info!(strength = set.strength, reach = set.reach, thin = set.thin, "the stand-in's occlusion (VICTORY_AMBIENT_AO)");
        set
    })
}

/// Texels of the occlusion: as many pixels wide (2, 4 or 8) as keeps them
/// within [`OCCLUSION_TEXELS`], and how many across and down; none for an
/// image larger still.
fn occlusion_grid(size: [u32; 2]) -> Option<[u32; 3]> {
    [2u32, 4, 8]
        .into_iter()
        .map(|s| [s, size[0].div_ceil(s), size[1].div_ceil(s)])
        .find(|&[_, w, h]| u64::from(w) * u64::from(h) <= OCCLUSION_TEXELS)
}

/// The most texels of the occlusion: half of 2560x1440.
const OCCLUSION_TEXELS: u64 = 1280 * 720;

/// Each cell's own mean over the frames
/// (`VICTORY_AMBIENT_SMOOTH=<time constant in ms>[,<spread>]`, suggested
/// 150,1.5; unset, 0 or `off`: none, each frame's cells as they are: off
/// until seen in the game; AnyXboxX's linux-nvidia profile sets it). The global
/// slow mean (`VICTORY_AMBIENT_SETTLE`) is one value for the whole screen
/// and only a fifth of the estimate; the cells, gathered by every point,
/// came straight from 25 samples each of the frame before, so as the view
/// turned lamps and glints went in and out of them and the light flickered.
/// The cells are in screen space and nothing tells where the view turned
/// (no matrices reach these passes), so a cell's mean is kept within
/// `spread` times what it and its eight neighbours show now: what slid into
/// a neighbour is followed at once, what only flickers is smoothed.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Smooth {
    ms: f32,
    spread: f32,
}

/// The suggested setting; its spread is also the one a time constant alone takes.
const SMOOTH: Smooth = Smooth { ms: 150.0, spread: 1.5 };

fn parse_smooth(set: Option<&str>) -> Option<Smooth> {
    let set = set.map(str::trim)?;
    let mut parts = set.split(',').map(|p| p.trim().parse::<f32>().ok().filter(|v| v.is_finite()));
    let ms = parts.next().flatten().filter(|v| *v > 0.0)?;
    let spread = parts.next().flatten().filter(|v| *v >= 1.0).unwrap_or(SMOOTH.spread);
    Some(Smooth { ms, spread })
}

fn smooth() -> Option<Smooth> {
    static SET: OnceLock<Option<Smooth>> = OnceLock::new();
    #[cfg(feature = "diagnostics")]
    if let Some(value) = crate::live::value("VICTORY_AMBIENT_SMOOTH") {
        return parse_smooth(Some(&value));
    }
    *SET.get_or_init(|| {
        let set = parse_smooth(std::env::var("VICTORY_AMBIENT_SMOOTH").ok().as_deref());
        tracing::info!(?set, "the stand-in's cells keep their own means (VICTORY_AMBIENT_SMOOTH)");
        set
    })
}

/// The share of the way a cell's mean goes in a frame of `ms`.
fn smooth_share(smooth: Smooth, ms: f32) -> f32 {
    1.0 - (-ms.max(0.0) / smooth.ms).exp()
}

/// The passes (`ambient/passes.hlsl`).
const SOURCE: &str = include_str!("ambient/passes.hlsl");

/// Bytes of the cells' buffer and of the points'.
const CELLS: u64 = 64 * 36;
const CELL_BYTES: u64 = (2 * CELLS + 1) * 16;
const POINT_BYTES: u64 = 160 * 90 * 48;
/// Where the slow mean is among the cells (float4s).
pub(crate) const CELLS_AT: u32 = CELLS as u32;
/// Constants of the passes, and of those before the occlusion (the root
/// signature of `ambient/baseline.hlsl`, for its test).
const WORDS: usize = 24;
#[cfg(test)]
const OLD_WORDS: usize = 16;

struct Pass {
    root: ID3D12RootSignature,
    keep: ID3D12PipelineState,
    mean: ID3D12PipelineState,
    place: ID3D12PipelineState,
    gather: ID3D12PipelineState,
    raise: ID3D12PipelineState,
    /// Not in the passes as they were before (`ambient/baseline.hlsl`).
    air: Option<ID3D12PipelineState>,
    smooth: Option<ID3D12PipelineState>,
    occlude: Option<ID3D12PipelineState>,
    blur: Option<ID3D12PipelineState>,
    cells: ID3D12Resource,
    points: ID3D12Resource,
    stats: ID3D12Resource,
    /// The cells as a frame shows them (when kept), the occlusion as found
    /// and blurred.
    raw: ID3D12Resource,
    found: ID3D12Resource,
    blurred: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn make(device: &ID3D12Device, buffer: impl Fn(u64) -> Option<ID3D12Resource>) -> windows::core::Result<Pass> {
    make_of(device, SOURCE, true, buffer)
}

/// The passes of `source`; `all`: also those added with the occlusion.
fn make_of(
    device: &ID3D12Device,
    source: &str,
    all: bool,
    buffer: impl Fn(u64) -> Option<ID3D12Resource>,
) -> windows::core::Result<Pass> {
    let mut root: Option<ID3D12RootSignature> = None;
    let mut pipeline = |part: &str, entry| -> windows::core::Result<ID3D12PipelineState> {
        let code = crate::host::compile(&format!("#define {part}\n{source}"), entry, s!("cs_5_1"))?;
        // SAFETY: the root signature is inside the shader; plain creations.
        unsafe {
            if root.is_none() {
                root = Some(device.CreateRootSignature(0, &code)?);
            }
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            device.CreateComputePipelineState(&desc)
        }
    };
    let keep = pipeline("KEEP", s!("keep"))?;
    let mean = pipeline("KEEP", s!("mean"))?;
    let place = pipeline("PLACE", s!("place"))?;
    let gather = pipeline("GATHER", s!("gather"))?;
    let raise = pipeline("RAISE", s!("raise"))?;
    let (air, smooth, occlude, blur) = if all {
        (
            Some(pipeline("AIR", s!("clear_air"))?),
            Some(pipeline("KEEP", s!("smooth_cells"))?),
            Some(pipeline("OCCLUDE", s!("occlude"))?),
            Some(pipeline("BLUR", s!("blur"))?),
        )
    } else {
        (None, None, None, None)
    };
    let made = |bytes| buffer(bytes).ok_or_else(windows::core::Error::empty);
    Ok(Pass {
        root: root.ok_or_else(windows::core::Error::empty)?,
        keep,
        mean,
        place,
        gather,
        raise,
        air,
        smooth,
        occlude,
        blur,
        cells: made(CELL_BYTES)?,
        points: made(POINT_BYTES)?,
        stats: made(256)?,
        raw: made(CELLS * 16)?,
        found: made(OCCLUSION_TEXELS * 4)?,
        blurred: made(OCCLUSION_TEXELS * 4)?,
    })
}

fn pass() -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let host = host()?;
        make(&host.device, |bytes| host.uav_buffer(bytes))
            .inspect_err(|e| tracing::warn!(error = %e, "no stand-in for the indirect light"))
            .ok()
    })
    .as_ref()
}

/// The probe's sums and the cells (with the slow mean), once the passes are
/// made and the stand-in is on.
pub(crate) fn probe_buffers() -> Option<(ID3D12Resource, ID3D12Resource)> {
    if !on() {
        return None;
    }
    pass().map(|p| (p.stats.clone(), p.cells.clone()))
}

fn uav_barrier(list: &ID3D12GraphicsCommandList) {
    let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    // SAFETY: an open list; the barrier names no resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Whether the light of a frame has been kept: the estimate has something
/// to begin with.
static KEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the passes read and write, as views in the heap the list has set.
pub(crate) struct Views {
    /// The image the title's program just wrote.
    pub(crate) image: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// The scene's depth, for [`Role::Resolve`].
    pub(crate) depth: D3D12_GPU_DESCRIPTOR_HANDLE,
    /// The size of the image, and how many slices it has.
    pub(crate) size: [u32; 2],
    pub(crate) slices: u32,
}

/// What a recording of the passes is given: the settings and this frame's
/// time, as they go to the card.
#[derive(Clone, Copy, Debug)]
struct Knobs {
    level: f32,
    constant: f32,
    shade: [f32; 2],
    follow: f32,
    least: f32,
    most: f32,
    air: f32,
    probe: bool,
    jump: f32,
    fresh: f32,
    /// Seconds since the last keeping.
    dt: f32,
    occlusion: Occlusion,
    /// The share of the way a cell's mean goes this frame (0: not kept),
    /// and its spread.
    smooth: f32,
    spread: f32,
}

impl Knobs {
    /// The constants for an image of `size`.
    fn words(&self, size: [u32; 2]) -> [u32; WORDS] {
        let mut words = [0u32; WORDS];
        let floats = [
            (0, self.level),
            (1, self.constant),
            (2, self.shade[0]),
            (3, self.shade[1]),
            (4, 0.1),
            (5, 0.45),
            (8, self.follow),
            (9, self.most),
            (10, self.air),
            (12, self.jump),
            (13, self.fresh),
            (14, self.dt),
            (15, self.least),
            (16, self.occlusion.strength),
            (17, self.occlusion.reach),
            (18, self.smooth),
            (19, self.spread),
        ];
        for (at, v) in floats {
            words[at] = v.to_bits();
        }
        words[6] = size[0];
        words[7] = size[1];
        words[11] = u32::from(self.probe);
        // Without texels for the occlusion (an image too large), none.
        match occlusion_grid(size) {
            Some([scale, w, h]) => {
                words[20..23].copy_from_slice(&[scale, w, h]);
                words[23] = self.occlusion.thin.to_bits();
            }
            None => words[16] = 0.0f32.to_bits(),
        }
        words
    }

    fn occludes(&self, size: [u32; 2]) -> bool {
        self.occlusion.strength > 0.0 && occlusion_grid(size).is_some()
    }
}

/// The settings from the environment, for a recording after `role`.
fn knobs(role: Role, level: f32, constant: f32) -> Knobs {
    // (Asked once: a second asking in the same keeping would count from
    // the first.)
    let ms = frame_ms(role);
    let (least, most) = bounds();
    let smooth_set = smooth().filter(|_| role == Role::Radiance);
    Knobs {
        level,
        constant,
        shade: shade(),
        follow: follow(role, ms),
        least,
        most,
        air: air(),
        probe: crate::lightprobe::on(),
        jump: settle().map_or(0.0, |s| s.jump),
        fresh: settle().map_or(0.0, |s| s.fresh),
        dt: ms / 1000.0,
        occlusion: occlusion(),
        smooth: smooth_set.map_or(0.0, |s| smooth_share(s, ms)),
        spread: smooth_set.map_or(1.0, |s| s.spread),
    }
}

/// After the title's program of that role, in `list` with the program's view
/// heap set. Replaces the list's compute root signature and pipeline; false
/// if it recorded nothing.
pub(crate) fn after(list: &HostList, role: Role, views: &Views) -> bool {
    use std::sync::atomic::Ordering;
    let Some(pass) = pass() else {
        return false;
    };
    let (level, constant) = match set() {
        Set::Off => return false,
        Set::Estimate(level) => (level, 0.0f32),
        Set::Constant(level) => (0.0, level),
    };
    if role != Role::Radiance && constant == 0.0 && !KEPT.load(Ordering::Relaxed) {
        return false;
    }
    if role == Role::Air && (constant > 0.0 || air() == 0.0) {
        return false;
    }
    static SAID: Mutex<u32> = Mutex::new(0);
    {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if *said < 4 {
            *said += 1;
            tracing::info!(?role, size = ?views.size, level, constant, "a stand-in for the indirect light");
        }
    }
    for kept in [&pass.cells, &pass.points, &pass.stats, &pass.raw, &pass.found, &pass.blurred] {
        list.keep(kept);
    }
    record(&list.list, pass, role, views, &knobs(role, level, constant));
    if role == Role::Radiance {
        KEPT.store(true, Ordering::Relaxed);
    }
    true
}

/// The passes after `role`, in an open list with the heap of the views set.
fn record(l: &ID3D12GraphicsCommandList, pass: &Pass, role: Role, views: &Views, knobs: &Knobs) {
    let words = knobs.words(views.size);
    // The passes as they were take fewer constants and buffers.
    let all = pass.smooth.is_some();
    #[cfg(test)]
    let count = if all { WORDS } else { OLD_WORDS };
    #[cfg(not(test))]
    let count = WORDS;
    #[cfg(feature = "diagnostics")]
    let span = crate::host::passes::begin(l, crate::host::passes::Kind::Ambient);
    // SAFETY: an open list with the heap of the views set; the title's
    // program has just used both views, so their textures are in the states
    // these views need; buffers the caller keeps.
    unsafe {
        uav_barrier(l);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, count as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, views.depth);
        l.SetComputeRootDescriptorTable(2, views.image);
        l.SetComputeRootUnorderedAccessView(3, pass.cells.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(4, pass.points.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(5, pass.stats.GetGPUVirtualAddress());
        if all {
            l.SetComputeRootUnorderedAccessView(6, pass.raw.GetGPUVirtualAddress());
            l.SetComputeRootUnorderedAccessView(7, pass.found.GetGPUVirtualAddress());
            l.SetComputeRootUnorderedAccessView(8, pass.blurred.GetGPUVirtualAddress());
        }
        let run = |pso: &ID3D12PipelineState, x, y, z| {
            l.SetPipelineState(pso);
            l.Dispatch(x, y, z);
            uav_barrier(l);
        };
        match role {
            Role::Radiance => {
                run(&pass.keep, 8, 9, 1);
                if let Some(smooth) = pass.smooth.as_ref().filter(|_| knobs.smooth > 0.0) {
                    run(smooth, 8, 9, 1);
                }
                run(&pass.mean, 1, 1, 1);
            }
            Role::Air => {
                if let Some(air) = &pass.air {
                    run(air, views.size[0].div_ceil(8), views.size[1].div_ceil(8), views.slices.div_ceil(2));
                }
            }
            Role::Resolve => {
                if knobs.constant == 0.0 {
                    run(&pass.place, 8, 9, 1);
                    run(&pass.gather, 20, 45, 1);
                }
                if let (Some(occlude), Some(blur), Some([_, w, h])) =
                    (&pass.occlude, &pass.blur, occlusion_grid(views.size).filter(|_| knobs.occludes(views.size)))
                {
                    run(occlude, w.div_ceil(8), h.div_ceil(8), 1);
                    run(blur, w.div_ceil(8), h.div_ceil(8), 1);
                }
                run(&pass.raise, views.size[0].div_ceil(8), views.size[1].div_ceil(8), 1);
            }
        }
    }
    #[cfg(feature = "diagnostics")]
    crate::host::passes::end(l, span);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings() {
        assert_eq!(parse(""), Set::Off);
        assert_eq!(parse("off"), Set::Off);
        assert_eq!(parse("0"), Set::Off);
        assert_eq!(parse("0.8"), Set::Estimate(0.8));
        assert_eq!(parse("constant:0.3"), Set::Constant(0.3));
        assert_eq!(parse("constant:nan"), Set::Off);
    }

    #[test]
    fn the_band_with_rays() {
        assert_eq!(parse_band("0.5,1.5"), Some(Band { least: 0.5, most: 1.5, level: 0.8 }));
        assert_eq!(parse_band("1,1,0.6"), Some(Band { least: 1.0, most: 1.0, level: 0.6 }));
        // The top is never under the floor; a missing top is four times.
        assert_eq!(parse_band("2,1"), Some(Band { least: 2.0, most: 2.0, level: 0.8 }));
        assert_eq!(parse_band("0.7"), Some(Band { least: 0.7, most: 4.0, level: 0.8 }));
        assert_eq!(parse_band(""), None);
        assert_eq!(parse_band("x,1"), None);
    }

    #[test]
    fn roles_by_name() {
        assert_eq!(role(b"..CS_ScreenProbes_TemporalResolve_a911b49c_Wrapped.."), Some(Role::Resolve));
        assert_eq!(role(b"..CS_CacheScreenSpaceRadiance_eed2fc35.."), Some(Role::Radiance));
        assert_eq!(role(b"CS_AccumulateLocalLightInscatteringVolume_7e2f5eef"), Some(Role::Air));
        assert_eq!(role(b"CS_TemporalResolve"), None);
    }

    /// The passes compile with the system's compiler and the host takes them.
    #[test]
    fn the_passes_build() {
        let Some(host) = host() else {
            return;
        };
        make(&host.device, |bytes| host.uav_buffer(bytes)).expect("the passes");
    }

    #[test]
    fn occlusion_settings() {
        assert_eq!(parse_occlusion(None).strength, 0.0, "off unless asked for");
        assert_eq!(parse_occlusion(Some("0")).strength, 0.0);
        assert_eq!(parse_occlusion(Some("off")).strength, 0.0);
        assert_eq!(parse_occlusion(Some("2")), Occlusion { strength: 2.0, reach: OCCLUSION.reach, thin: 0.0 });
        assert_eq!(parse_occlusion(Some(" 0.5 , 3 ")), Occlusion { strength: 0.5, reach: 3.0, thin: 0.0 });
        assert_eq!(parse_occlusion(Some("1,1.5,0.7")), Occlusion { strength: 1.0, reach: 1.5, thin: 0.7 });
        assert_eq!(parse_occlusion(Some("1,1.5,-2")).thin, 0.0, "no negative stretch");
        // A reach of nothing is the default one.
        assert_eq!(parse_occlusion(Some("1,0")).reach, OCCLUSION.reach);
        assert_eq!(parse_occlusion(Some("-1")).strength, 0.0);
    }

    #[test]
    fn smoothing_settings() {
        assert_eq!(parse_smooth(None), None, "off unless asked for");
        assert_eq!(parse_smooth(Some("0")), None);
        assert_eq!(parse_smooth(Some("off")), None);
        assert_eq!(parse_smooth(Some("300")), Some(Smooth { ms: 300.0, spread: SMOOTH.spread }));
        assert_eq!(parse_smooth(Some("300,2")), Some(Smooth { ms: 300.0, spread: 2.0 }));
        // A spread under 1 would keep a mean outside what any cell shows.
        assert_eq!(parse_smooth(Some("300,0.5")), Some(Smooth { ms: 300.0, spread: SMOOTH.spread }));
    }

    #[test]
    fn the_share_follows_the_clock() {
        let s = Smooth { ms: 150.0, spread: 1.5 };
        // Two frames of 50 ms go as far as one of 100.
        let two = 1.0 - (1.0 - smooth_share(s, 50.0)).powi(2);
        assert!((two - smooth_share(s, 100.0)).abs() < 1e-6);
        assert!((smooth_share(s, 150.0) - (1.0 - (-1.0f32).exp())).abs() < 1e-6);
        assert_eq!(smooth_share(s, 0.0), 0.0);
    }

    #[test]
    fn occlusion_texels() {
        assert_eq!(occlusion_grid([1280, 720]), Some([2, 640, 360]));
        assert_eq!(occlusion_grid([1921, 1081]), Some([2, 961, 541]));
        assert_eq!(occlusion_grid([2560, 1440]), Some([2, 1280, 720]));
        assert_eq!(occlusion_grid([3840, 2160]), Some([4, 960, 540]));
        assert_eq!(occlusion_grid([20000, 20000]), None);
    }

    fn knobs_off() -> Knobs {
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

    #[test]
    fn the_constants() {
        let mut k = knobs_off();
        k.occlusion.strength = 1.0;
        let w = k.words([1920, 1080]);
        assert_eq!(&w[6..8], &[1920, 1080]);
        assert_eq!(f32::from_bits(w[16]), 1.0);
        assert_eq!(&w[20..23], &[2, 960, 540]);
        assert!(k.occludes([1920, 1080]));
        // Too large for the texels: no occlusion.
        let w = k.words([20000, 20000]);
        assert_eq!(f32::from_bits(w[16]), 0.0);
        assert!(!k.occludes([20000, 20000]));
    }
}

#[cfg(test)]
mod gpu_tests;
