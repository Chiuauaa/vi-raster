//! The environment `anyxboxx run` gives VIctory: the same variables, values and conditions as
//! main's `tools/lancer_victory.ps1`, on the Vice-Tay base. The golden copy of that script is
//! `tests/fixtures/lancer_victory_vicetay.ps1`; `tests/test_anyxboxx_run.py` compares both. (The Neptune-base
//! script survives as `tests/fixtures/lancer_victory_neptune.ps1`, unused.)

use std::ffi::OsString;
use std::path::Path;

use super::{Profile, RunArgs};

/// Vice-Tay's `scripts/play.ps1 -Machine 4070` (RTX 4070 / 8-core profile), not `-Safe`, windowed, no panel (our
/// overlay replaces it), in the order of the script's table. Measured 2026-11-26 on an RTX 4070 SUPER + i7-13700KF,
/// Series X, warm cache: about 20 fps median in the world against 14.2 for the Neptune set it replaces.
/// Applied unless `--no-tuned-settings`, in this order.
///
/// `VICTORY_D3D12_DRED=light` is part of the measured set: on this base it keeps the lists without markers (and only
/// does anything in the diagnostics build). `--dred` still overrides it with the full mode (`VICTORY_D3D12_DRED=1`):
/// `base` pushes that after the tuned set, the quality set and `--override`.
pub const TUNED: &[(&str, &str)] = &[
    ("VICTORY_TEXTURE_NO_WAIT", "1"),
    ("VICTORY_RELAY", "2"),
    ("VICTORY_WIDE_BACK", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_RELAY_COPY", "1"),
    ("VICTORY_CARD_STEPS", "2"),
    ("VICTORY_TITLE_PRIORITIES", "0"),
    ("VICTORY_SHOW_AFTER", "1"),
    ("VICTORY_AMBIENT", "0.8"),
    ("VICTORY_D3D12_DRED", "light"),
    // The console wave64 programs a 32-lane card takes only in the wave-wide form.
    (
        "VICTORY_WAVE_WIDE_ONLY",
        "6f225b641c5b0708,5dc3b25986622949,369cbe906ea72764,2cc4c197ee29e291",
    ),
    ("VICTORY_THIN_THREADS", "8"),
    ("VICTORY_UNDER_THREADS", "6"),
    ("VICTORY_LAND_THREADS", "4"),
    ("VICTORY_MAP_THREADS", "1"),
    ("VICTORY_PIPELINE_WORKERS", "3"),
    ("VICTORY_CARD_RESERVE_BUDGETS", "1"),
    ("VICTORY_CARD_BUFFERS_MIN_KB", "64"),
    ("VICTORY_CARD_BUFFERS_MB", "1536"),
    ("VICTORY_CARD_WINDOWS_MB", "1024"),
    ("VICTORY_THIN", "1"),
    ("VICTORY_JOIN_PARTS", "8"),
    ("VICTORY_UPLOAD_AHEAD", "1"),
    ("VICTORY_INDIRECT_BATCH", "2"),
];

/// Logical CPUs from which the three worker pools below replace the 8-core `TUNED` sizes.
pub const BIG_CPU_THRESHOLD: usize = 16;

/// The larger pools, for CPUs with at least [`BIG_CPU_THRESHOLD`] logical CPUs: Vice-Tay's own 16-core values
/// (for its RTX 4090 machine). `TUNED` stays the 8-core set (Ryzen 7800X3D).
///
/// Measured 2026-11-27, RTX 4070 SUPER + i7-13700KF (24 logical CPUs), Series X, 1080p, warm cache, same build,
/// one run each: 8/6/4 gave a world median of 19.6 fps (10th percentile 5.7); 12/8/6 gave 23.8 fps (10th
/// percentile 11.9). The landing pool sat full at x3.5-3.7 of 4 threads before, x4.4-5.2 of 6 after.
const BIG_POOLS: &[(&str, &str)] = &[
    ("VICTORY_THIN_THREADS", "12"),
    ("VICTORY_UNDER_THREADS", "8"),
    ("VICTORY_LAND_THREADS", "6"),
];

/// From this many logical CPUs, the landing pool gets 8 threads ([`HUGE_POOLS`]).
pub const HUGE_CPU_THRESHOLD: usize = 24;

/// [`BIG_POOLS`] with 8 landing threads, for CPUs with at least [`HUGE_CPU_THRESHOLD`] logical CPUs.
///
/// Measured 2026-11-27, RTX 4070 SUPER + i7-13700KF (24 logical CPUs), Series X, 1080p, warm cache, same build,
/// one long run each, by draws a frame: 5,000-7,000 draws 17.1 -> 22.0 fps, over 7,000 draws 14.6 -> 17.8 fps,
/// 10th percentile 10.4 -> 16.1 fps, lighter scenes unchanged (23-25 fps). With 6 threads the landing pool sat at
/// x5.2-5.4 in heavy scenes; with 8 it reaches x6.1-6.6.
const HUGE_POOLS: &[(&str, &str)] = &[
    ("VICTORY_THIN_THREADS", "12"),
    ("VICTORY_UNDER_THREADS", "8"),
    ("VICTORY_LAND_THREADS", "8"),
];

/// Below this many logical CPUs, the worker pools shrink to [`SMALL_POOLS`].
pub const SMALL_CPU_THRESHOLD: usize = 8;

/// The smaller pools, for CPUs with fewer than [`SMALL_CPU_THRESHOLD`] logical CPUs (a 4-core, 4-thread desktop
/// CPU such as a Core i3-8100). `TUNED`'s 8/6/4 pools plus 3 pipeline workers are 21 busy threads of ours beside the
/// title's own; on 4 logical CPUs they take turns with the title's main and render threads. Sized as the 8-core set
/// scaled to the CPU, never under one thread per pool. Pipeline workers stay at `TUNED`'s 3: they only run while
/// pipelines are being made, and with one worker an i3-8100's first run into the world (2026-11-27) dropped about
/// 2,100 to 2,450 draws a frame as "being made" for many minutes (pipelines took 1.4 to 5 s each on the one worker,
/// the world stayed black). Observed from the VIctory log; the other pools are not measured yet.
const SMALL_POOLS: &[(&str, &str)] = &[
    ("VICTORY_THIN_THREADS", "3"),
    ("VICTORY_UNDER_THREADS", "2"),
    ("VICTORY_LAND_THREADS", "2"),
    ("VICTORY_PIPELINE_WORKERS", "3"),
];

/// The worker-pool sizes to apply over `TUNED` for a CPU with `logical_cpus` logical CPUs, or `None` to keep the
/// 8-core sizes.
pub fn pool_sizes(logical_cpus: usize) -> Option<&'static [(&'static str, &'static str)]> {
    if logical_cpus >= HUGE_CPU_THRESHOLD {
        Some(HUGE_POOLS)
    } else if logical_cpus >= BIG_CPU_THRESHOLD {
        Some(BIG_POOLS)
    } else {
        (logical_cpus < SMALL_CPU_THRESHOLD).then_some(SMALL_POOLS)
    }
}

/// Overrides the detected logical CPU count (a positive integer): lets tests and benchmarks pin the pool sizes.
pub const LOGICAL_CPUS_VAR: &str = "ANYXBOXX_LOGICAL_CPUS";

/// Logical CPUs of this machine (`std::thread::available_parallelism`, 1 when unknown), or the positive integer
/// in `ANYXBOXX_LOGICAL_CPUS`.
pub fn logical_cpus() -> usize {
    std::env::var(LOGICAL_CPUS_VAR)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()))
        .unwrap_or(1)
}

/// Linux (Proton) + AMD measured set (PR #199, RX 9070 XT / RADV / vkd3d-proton).
/// Kept in sync with `crates/anyxboxx-launcher/profiles.toml` (`linux-amd`).
pub const LINUX_AMD: &[(&str, &str)] = &[
    ("VICTORY_SHADER_LOOP_LIMIT", "256"),
    ("VICTORY_LATE_WAIT", "0"),
    ("VICTORY_WIDE_BACK", "0"),
    ("VICTORY_PIPELINE_WAIT_MS", "50"),
    ("VICTORY_TEXTURE_BUDGET_MB", "8192"),
    ("VICTORY_TEXTURE_NO_WAIT", "1"),
    ("VICTORY_CARD_BUFFERS_MIN_MB", "1"),
    ("VICTORY_CARD_BUFFERS_MB", "1024"),
    ("VKD3D_CONFIG", "descriptor_heap"),
];

/// Linux (Proton) + NVIDIA set: [`LINUX_AMD`]'s Proton values, sized for an 8 GB card on PCIe 3.0, plus DXVK's
/// `dxgi.hideNvidiaGpu = False`: by default DXVK reports an NVIDIA card as an AMD one (measured on a GTX 1070:
/// vendor 0x1002, device 0x73df), and VIctory picks vendor-specific paths by the adapter it is told about.
/// Not measured in the game. Kept in sync with `crates/anyxboxx-launcher/profiles.toml` (`linux-nvidia`).
pub const LINUX_NVIDIA: &[(&str, &str)] = &[
    ("VICTORY_SHADER_LOOP_LIMIT", "256"),
    // Late wait stage 2 (submissions sent without a wait for each, title bytes merged under flights' writes).
    // Measured on the GTX 1070 / i3-8100 (runs Z and L2, 2026-11-28, same memory set, scenes of 2,000-3,300
    // draws): 2.6 -> 4.3 fps, CPU 828 -> 374 ms a frame (/proc sampler), card idle between submissions ~200 -> 67 ms;
    // no new warning, draw counts steady, no device lost (L2: about 3 minutes in the world). On RADV it lost the
    // device (fork issue #184), so linux-amd keeps 0. VICTORY_INPLACE=2 does not meet it: victory-gpu takes it as 1.
    ("VICTORY_LATE_WAIT", "2"),
    ("VICTORY_WIDE_BACK", "0"),
    ("VICTORY_PIPELINE_WAIT_MS", "50"),
    // No VICTORY_TEXTURE_BUDGET_MB: a fixed texture limit replaces the check against the card's budget
    // (victory-gpu resource.rs `room`), and with the render targets (2.3-3.1 GB measured after the first world
    // frame, `targets_room_kept`) a fixed 4 GB would overfill an 8 GB card. Card memory past the budget moves
    // into the PC's, which over PCIe 3.0 costs more than on the cards the presets were measured on.
    ("VICTORY_TEXTURE_NO_WAIT", "1"),
    // Card copies of title buffers from 256 KiB (not 1 MiB), up to 1 GiB of them: measured by itzwayago/VIctory-Tux
    // on an RTX 2060 SUPER 8 GB (PCIe 3.0 x16, BAR1 256 MiB, as here) / i5-11400F under Proton, not on Pascal/i3:
    // 0 buffers refused; 64 KiB flooded the budget there (6x the card's hash/compare passes, 128 refused).
    ("VICTORY_CARD_BUFFERS_MIN_KB", "256"),
    ("VICTORY_CARD_BUFFERS_MB", "1024"),
    // Textures stop at 80 % of the card's budget for PCIe 3.0 (VIctory-Tux: 92 %, with the mip drop below). Unmeasured.
    ("VICTORY_TEXTURE_ROOM_PERCENT", "80"),
    // Textures of 2048x2048 or more start one level down on the card (victory-gpu resource.rs `texture_mip_drop`):
    // VIctory-Tux's 8 GB profile, measured there (RTX 2060 SUPER / i5-11400F Linux, not on Pascal/i3): no textures
    // refused for room, steady card memory ~7.8 -> ~7.2 GB, clean pictures by its account. Faces and the interface
    // keep every level; `--override VICTORY_TEXTURE_MIP_DROP=0` turns it off.
    ("VICTORY_TEXTURE_MIP_DROP", "1"),
    ("VICTORY_TEXTURE_MIP_DROP_MIN_SIZE", "2048"),
    // New memory is not waited for until it is resident: Vulkan has no residency, and under Wine the wait stood
    // 52 s in all in VIctory-Tux's runs (measured there, RTX 2060 SUPER / i5-11400F Linux, not on Pascal/i3).
    ("VICTORY_WAIT_RESIDENT", "0"),
    // Renderer port 2 (victory-gpu port_descriptors.rs): the view heap's slots are told by the title's stores and
    // copies instead of looked for on its pages each frame. With the copy functions Wine's CRT and ntdll hand out
    // (memcpy_s, RtlCopyMemory..., also through GetProcAddress) wrapped too, measured by VIctory-Tux (RTX 2060 SUPER
    // / i5-11400F Linux, not on Pascal/i3): desc heap sync 15.1 -> 3.4 ms a frame, 0.00 records missed a frame.
    // The fallback keeps this tree's budget (16 pages every 8 frames; VIctory-Tux: 2 every 32).
    ("VICTORY_PORT_DESCRIPTORS", "1"),
    // Texture read-backs (the water maps the title's CPU reads) tiled into title memory on a thread of their own,
    // not on the one that lands submissions (victory-gpu texback.rs): on by default in VIctory-Tux, part of its
    // copy-back cut 24.7 -> 6.1-12.3 ms (RTX 2060 SUPER / i5-11400F Linux, not on Pascal/i3).
    ("VICTORY_TEXBACK_ASYNC", "1"),
    // Host RAM (16 GB): idle copies of title-memory windows capped once the process is under memory pressure
    // (shadow.rs `window_budget`, Watch/High bands only), spare snapshot buffers fewer. Unmeasured.
    ("VICTORY_WINDOW_BUDGET_MB", "1024"),
    ("VICTORY_SNAPSHOT_POOL", "64"),
    ("VKD3D_CONFIG", "descriptor_heap"),
    ("DXVK_CONFIG", "dxgi.hideNvidiaGpu = False"),
    // The stand-in for the traced indirect light, as in `TUNED`: with the ray-tracing structure builder off
    // (VIctory's default) rooms are otherwise black where no lamp or sun reaches.
    ("VICTORY_AMBIENT", "0.8"),
    // Screen-space occlusion over the stand-in (less light leaking into rooms) and per-cell smoothing of its
    // estimate (no flicker as the view turns): GPU only, +0.22 ms at 1280x720 measured on a GTX 1070.
    // Third value: thin occluders (grass) in front count less (the ground went black under the grass at Jason's
    // house; GPU test: blades 0.70 -> 0.98 of an open wall, a corner still 0.78).
    ("VICTORY_AMBIENT_AO", "1,1.5,4"),
    ("VICTORY_AMBIENT_SMOOTH", "150,1.5"),
    // Ported from 3cvil/M1LK as 1 (write-combining copy-back skipped, measured there on Windows), now 0: on Linux
    // with a GTX 1070 it turned the world white a few seconds in (2026-11-28 01:04 run); Run A with 0 kept 2.1-5.6k
    // draws a frame for 16 minutes with no white screen. `--override VICTORY_SKIP_WC_BACK=1` brings it back.
    ("VICTORY_SKIP_WC_BACK", "0"),
    // The title's watchdog ends the run when a heavy frame stalls its main thread for about 30 s (paging on 16 GB,
    // 4 cores): two byte-checked patches disarm it (victory-loader `watchdog`). On by default in M1LK's launcher,
    // in all its 20-minute runs (Windows); not measured on Linux.
    ("VICTORY_NO_WATCHDOG", "1"),
    // Zero-copy title memory (LINUX_NVIDIA_ZERO_COPY, same values): measured in Run Z (GTX 1070 / i3-8100, 14 min
    // in the world, no crash; regions in place 230 -> 407, /dev/nvidiactl pinned memory 4.5 -> 3.3 GB).
    ("VICTORY_INPLACE", "1"),
    ("VICTORY_INPLACE_VIEWS", "1"),
    ("VICTORY_INPLACE_STITCH", "1"),
];

/// Zero-copy title memory, part of `linux-nvidia`: the GPU reads and writes title memory in place through
/// vkd3d-proton's `OpenExistingHeapFromAddress1` instead of host copies. `VICTORY_INPLACE=1`: windows of title memory
/// outside buffers; `VICTORY_INPLACE_VIEWS=1`: also the page pool's views, through a view of ours (Wine only;
/// victory-gpu `inplace/wine.rs`); `VICTORY_INPLACE_STITCH=1`: views over pages of several sections. Level 2 (title
/// buffers too) now meets the profile's `VICTORY_LATE_WAIT=2` (shader writes in place are declared to the flights,
/// `VICTORY_INPLACE_DECLARE`) but is not measured in the game yet: `--override VICTORY_INPLACE=2` tries it.
/// `--override VICTORY_INPLACE=0` turns zero copy off (docs/low-end-pc.md).
pub const LINUX_NVIDIA_ZERO_COPY: &[(&str, &str)] =
    &[("VICTORY_INPLACE", "1"), ("VICTORY_INPLACE_VIEWS", "1"), ("VICTORY_INPLACE_STITCH", "1")];

/// Picture first (`--quality`): applied after the tuned set, before `--override`.
pub const QUALITY: &[(&str, &str)] = &[
    ("VICTORY_CARD_WINDOWS_MB", "0"),
    ("VICTORY_CARD_BUFFERS_MB", "1024"),
    ("VICTORY_TEXTURE_STAGE_MB", "192"),
];

/// Set on every launch, before the tuned set (the script sets them first).
pub const ALWAYS: &[(&str, &str)] = &[("VICTORY_DISCORD", "0")];

pub const GAME_DIR: &str = "VICTORY_GAME_DIR";
/// The tuned set carries `light`; `--dred` sets the full mode `1` after it (and after overrides), so it wins.
pub const DRED: &str = "VICTORY_D3D12_DRED";
pub const AUTO_A: &str = "VICTORY_AUTO_A";
pub const FRAMETIME_DUMP: &str = "VICTORY_FRAMETIME_DUMP";
pub const CARD_REHASH: &str = "VICTORY_CARD_REHASH_RUNS";
pub const SKIP_PIPELINES: &str = "VICTORY_SKIP_PIPELINES";
pub const XG_DLL: &str = "VICTORY_XG_DLL";
pub const XG_MODE: &str = "VICTORY_XG_MODE";

fn pairs(
    table: &'static [(&'static str, &'static str)],
) -> impl Iterator<Item = (String, OsString)> {
    table
        .iter()
        .map(|(k, v)| ((*k).to_string(), OsString::from(*v)))
}

/// Profile settings and switches. Explicit overrides are applied after XG validation.
pub fn base(args: &RunArgs) -> Vec<(String, OsString)> {
    base_with_cpus(args, logical_cpus())
}

/// [`base`] for a machine with `logical_cpus` logical CPUs.
pub fn base_with_cpus(args: &RunArgs, logical_cpus: usize) -> Vec<(String, OsString)> {
    let mut env = vec![(GAME_DIR.to_string(), args.game_dir.clone().into_os_string())];
    env.extend(pairs(ALWAYS));
    if !args.no_tuned_settings {
        match args.profile {
            Profile::WindowsNvidia => {
                env.extend(pairs(TUNED));
                env.extend(pairs(pool_sizes(logical_cpus).unwrap_or(&[])));
            }
            Profile::LinuxAmd => env.extend(pairs(LINUX_AMD)),
            Profile::LinuxNvidia => env.extend(pairs(LINUX_NVIDIA)),
            Profile::Defaults => {}
        }
    }
    if args.quality {
        env.extend(pairs(QUALITY));
    }
    if args.auto_a {
        env.push((AUTO_A.to_string(), OsString::from("150")));
    }
    if args.frametime_dump {
        env.push((FRAMETIME_DUMP.to_string(), OsString::from("1")));
    }
    if args.dred {
        env.push((DRED.to_string(), OsString::from("1")));
    }
    if args.batch_card_rehash {
        env.push((CARD_REHASH.to_string(), OsString::from("1")));
    }
    if let Some(skip) = args.skip_pipelines.as_deref().filter(|s| !s.is_empty()) {
        env.push((SKIP_PIPELINES.to_string(), OsString::from(skip)));
    }
    env
}

/// Your own copy of the GDK's offline PC `xg_xs.dll` (never in the repository): Microsoft's
/// library lays out the textures. `absolute` is the resolved path of an existing file.
pub fn xg(absolute: &Path, mode: &str) -> [(String, OsString); 2] {
    [
        (XG_DLL.to_string(), absolute.as_os_str().to_owned()),
        (XG_MODE.to_string(), OsString::from(mode)),
    ]
}
