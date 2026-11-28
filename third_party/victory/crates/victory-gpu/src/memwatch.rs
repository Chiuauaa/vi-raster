//! Diagnostics: memory over time (`VICTORY_MEMWATCH=1`, off by default).
//!
//! Once a second, one line: the card's memory as the system counts it
//! (own and shared), the process's memory as Linux counts it (read from
//! `/proc/self/status` through Wine's `Z:` drive, with the PC's available
//! memory), and the host resources alive by kind with how many were made
//! and let go in that second. Every ten seconds the slope of the card's
//! and the process's memory over those ten seconds, to tell a leak (it
//! keeps growing) from a peak (it levels off).
//!
//! Every host texture the title renders to, writes as depth or writes
//! unordered (a "target") is logged as it is made: size, array/depth,
//! levels, format, samples, bytes, flags, frame, and how many of the same
//! shape are alive and were made since the start, to find targets made at
//! the wrong size, twice, or again every frame. Every ten seconds the
//! shapes holding the most bytes, and those made again in that time.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Kinds counted: textures the title fills, targets, host copies of title
/// buffers (in the PC's memory or the card's).
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Filled = 0,
    Target = 1,
    Buffer = 2,
    /// Card buffers lists hold for their own work: the mesh fallback's
    /// output and arguments, clamped indirect arguments.
    ListCard = 3,
    /// Mesh fallback buffers no list holds, kept for the next list.
    ListSpare = 4,
    /// Of [`Kind::ListCard`], the mesh fallback's output and argument
    /// buffers, held or spare (counted in both).
    MeshCard = 5,
}

const KINDS: usize = 6;
const NAMES: [&str; KINDS] = [
    "textures filled by the title",
    "targets",
    "host copies of title buffers",
    "card scratch held by lists",
    "spare mesh fallback buffers",
    "mesh fallback buffers (of the card scratch)",
];

/// Per kind: alive, bytes alive, made since the start, let go since the start.
static COUNTS: [[AtomicU64; 4]; KINDS] = [const { [const { AtomicU64::new(0) }; 4] }; KINDS];

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("VICTORY_MEMWATCH").is_some_and(|v| v == "1");
        if on {
            start();
        }
        on
    })
}

/// A resource of `kind` and `bytes` was made.
pub(crate) fn made(kind: Kind, bytes: u64) {
    if !on() {
        return;
    }
    let c = &COUNTS[kind as usize];
    c[0].fetch_add(1, Relaxed);
    c[1].fetch_add(bytes, Relaxed);
    c[2].fetch_add(1, Relaxed);
}

/// A resource of `kind` and `bytes` was let go.
pub(crate) fn gone(kind: Kind, bytes: u64) {
    if !on() {
        return;
    }
    let c = &COUNTS[kind as usize];
    c[0].fetch_sub(1, Relaxed);
    c[1].fetch_sub(bytes, Relaxed);
    c[3].fetch_add(1, Relaxed);
}

/// The shape of a target: width, height, depth or array size, levels,
/// format, samples, flags.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Shape {
    pub width: u64,
    pub height: u32,
    pub depth: u16,
    pub levels: u16,
    pub format: i32,
    pub samples: u32,
    pub flags: u32,
}

#[derive(Default, Clone, Copy)]
struct ShapeCount {
    alive: u64,
    bytes: u64,
    made: u64,
    /// Made since the last summary.
    made_lately: u64,
}

static SHAPES: Mutex<Option<HashMap<Shape, ShapeCount>>> = Mutex::new(None);

/// D3D12 resource flags: render target, depth, unordered access.
pub(crate) const TARGET_FLAGS: u32 = 0x7;

/// A target of `shape` and `bytes` was made (with [`made`]).
pub(crate) fn target_made(shape: Shape, bytes: u64) {
    if !on() {
        return;
    }
    let (alive, ever) = {
        let mut shapes = SHAPES.lock().unwrap_or_else(|e| e.into_inner());
        let c = shapes.get_or_insert_default().entry(shape).or_default();
        c.alive += 1;
        c.bytes += bytes;
        c.made += 1;
        c.made_lately += 1;
        (c.alive, c.made)
    };
    // Every one the first 64 times a shape is made, then every 64th: a shape
    // made every frame would flood the log.
    if ever <= 64 || ever % 64 == 0 {
        tracing::info!(
            frame = crate::frame::current(),
            width = shape.width,
            height = shape.height,
            depth_or_array = shape.depth,
            levels = shape.levels,
            format = shape.format,
            format_name = format_name(shape.format),
            samples = shape.samples,
            flags = format_args!("{:#x} ({})", shape.flags, flag_names(shape.flags)),
            mb = format_args!("{:.1}", bytes as f64 / 1048576.0),
            alive_of_shape = alive,
            made_of_shape = ever,
            "memwatch: target made"
        );
    }
}

/// A target of `shape` and `bytes` was let go (with [`gone`]).
pub(crate) fn target_gone(shape: Shape, bytes: u64) {
    if !on() {
        return;
    }
    let mut shapes = SHAPES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = shapes.get_or_insert_default().get_mut(&shape) {
        c.alive = c.alive.saturating_sub(1);
        c.bytes = c.bytes.saturating_sub(bytes);
    }
}

fn flag_names(flags: u32) -> String {
    let mut out = Vec::new();
    if flags & 1 != 0 {
        out.push("target");
    }
    if flags & 2 != 0 {
        out.push("depth");
    }
    if flags & 4 != 0 {
        out.push("unordered");
    }
    out.join("+")
}

/// The commonest DXGI formats by name; others by number.
fn format_name(format: i32) -> &'static str {
    match format {
        2 => "R32G32B32A32_FLOAT",
        10 => "R16G16B16A16_FLOAT",
        11 => "R16G16B16A16_UNORM",
        16 => "R32G32_FLOAT",
        19 => "R32G8X24_TYPELESS",
        20 => "D32_FLOAT_S8X24_UINT",
        23 => "R10G10B10A2_TYPELESS",
        24 => "R10G10B10A2_UNORM",
        26 => "R11G11B10_FLOAT",
        27 => "R8G8B8A8_TYPELESS",
        28 => "R8G8B8A8_UNORM",
        34 => "R16G16_FLOAT",
        35 => "R16G16_UNORM",
        39 => "R32_TYPELESS",
        40 => "D32_FLOAT",
        41 => "R32_FLOAT",
        42 => "R32_UINT",
        44 => "R24G8_TYPELESS",
        45 => "D24_UNORM_S8_UINT",
        49 => "R8G8_UNORM",
        53 => "R16_TYPELESS",
        54 => "R16_FLOAT",
        55 => "D16_UNORM",
        56 => "R16_UNORM",
        57 => "R16_UINT",
        61 => "R8_UNORM",
        62 => "R8_UINT",
        87 => "B8G8R8A8_UNORM",
        _ => "",
    }
}

/// Linux's count of this process's memory, in KiB: resident anonymous,
/// file, shared, and swapped; and the PC's available memory.
fn process_memory() -> Option<[u64; 5]> {
    let status = match own_status_path() {
        Some(path) => std::fs::read_to_string(path).ok()?,
        None => std::fs::read_to_string("/proc/self/status").ok()?,
    };
    let meminfo = std::fs::read_to_string("Z:\\proc\\meminfo")
        .or_else(|_| std::fs::read_to_string("/proc/meminfo"))
        .unwrap_or_default();
    Some(parse_memory(&status, &meminfo))
}

/// This process's `status` under Wine. `Z:\\proc\\self` is not it: Wine has
/// the wineserver read such files, so `self` is the wineserver. The process
/// is the one whose command line starts with this executable's file name
/// (Wine puts the Windows command line there; the launcher, which names our
/// executable only as an argument, is not taken). Looked for once.
fn own_status_path() -> Option<&'static str> {
    static PATH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let exe = exe.file_name()?.to_string_lossy().to_ascii_lowercase();
        let found: Vec<String> = std::fs::read_dir("Z:\\proc")
            .ok()?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|pid| pid.bytes().all(|b| b.is_ascii_digit()))
            .filter(|pid| {
                std::fs::read(format!("Z:\\proc\\{pid}\\cmdline"))
                    .is_ok_and(|cmdline| starts_with_exe(&cmdline, &exe))
            })
            .collect();
        if found.len() != 1 {
            tracing::warn!(?found, %exe, "memwatch: not one process of this executable; process memory not read");
            return None;
        }
        tracing::info!(pid = %found[0], "memwatch: this process's Linux memory is read from its /proc entry");
        Some(format!("Z:\\proc\\{}\\status", found[0]))
    })
    .as_deref()
}

/// Whether the first argument of a `/proc/<pid>/cmdline` (NUL or space
/// separated, quoted or not) is a path to `exe` (a lower-case file name).
fn starts_with_exe(cmdline: &[u8], exe: &str) -> bool {
    let text = String::from_utf8_lossy(cmdline).to_ascii_lowercase();
    let text = text.trim_start_matches('"');
    let first = text.split(['\0', '"']).next().unwrap_or("");
    let first = if first.ends_with(exe) { first } else { first.split(' ').next().unwrap_or("") };
    first.ends_with(exe) && first.rsplit(['\\', '/']).next() == Some(exe)
}

/// [`process_memory`] from the text of `/proc/self/status` and `/proc/meminfo`.
fn parse_memory(status: &str, meminfo: &str) -> [u64; 5] {
    let field = |text: &str, name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    [
        field(status, "RssAnon:"),
        field(status, "RssFile:"),
        field(status, "RssShmem:"),
        field(status, "VmSwap:"),
        field(meminfo, "MemAvailable:"),
    ]
}

fn start() {
    let spawned = std::thread::Builder::new().name("victory-memwatch".into()).spawn(|| {
        let mut last = [[0u64; 4]; KINDS];
        // (card own MB, process resident + swapped MB) a second.
        let mut history: std::collections::VecDeque<(u64, u64)> = std::collections::VecDeque::new();
        let mut tick = 0u64;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            tick += 1;
            line(&mut last, &mut history);
            if tick % 10 == 0 {
                trend(&history);
                shapes_summary();
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "memwatch: no thread");
    }
}

fn line(last: &mut [[u64; 4]; KINDS], history: &mut std::collections::VecDeque<(u64, u64)>) {
    let mb = |b: u64| b >> 20;
    let card = crate::host::host().and_then(|h| h.video_memory());
    let [own_budget, own_used, shared_budget, shared_used] = card.unwrap_or_default();
    let [anon, file, shmem, swap, available] = process_memory().unwrap_or_default();
    let mut kinds = String::new();
    for (i, name) in NAMES.iter().enumerate() {
        let now = COUNTS[i].each_ref().map(|c| c.load(Relaxed));
        let made = now[2] - last[i][2];
        let gone = now[3] - last[i][3];
        last[i] = now;
        kinds.push_str(&format!("; {name} {} alive {} MB (+{made} -{gone})", now[0], mb(now[1])));
    }
    let process_mb = (anon + file + shmem + swap) >> 10;
    history.push_back((mb(own_used), process_mb));
    if history.len() > 11 {
        history.pop_front();
    }
    tracing::info!(
        "memwatch: frame {}; card own {} of {} MB, shared {} of {} MB; process resident anon {} file {} shmem {} MB, swapped {} MB; PC available {} MB{kinds}; card copies of buffers {} MB; tiles given {} MB",
        crate::frame::current(),
        mb(own_used),
        mb(own_budget),
        mb(shared_used),
        mb(shared_budget),
        anon >> 10,
        file >> 10,
        shmem >> 10,
        swap >> 10,
        available >> 10,
        mb(crate::shadow::live_span_bytes()),
        mb(crate::tiles::given_total()),
    );
}

/// The slope over the last ten seconds.
fn trend(history: &std::collections::VecDeque<(u64, u64)>) {
    let (Some(first), Some(last)) = (history.front(), history.back()) else {
        return;
    };
    let seconds = (history.len() - 1).max(1) as f64;
    let card = (last.0 as f64 - first.0 as f64) / seconds;
    let process = (last.1 as f64 - first.1 as f64) / seconds;
    // Up in every one of the seconds: growing, not a step.
    let card_up = history.iter().zip(history.iter().skip(1)).all(|(a, b)| b.0 >= a.0);
    let process_up = history.iter().zip(history.iter().skip(1)).all(|(a, b)| b.1 >= a.1);
    tracing::info!(
        "memwatch: last {seconds:.0} s: card {card:+.1} MB/s{}, process {process:+.1} MB/s{}",
        if card_up && card > 1.0 { " (up every second)" } else { "" },
        if process_up && process > 1.0 { " (up every second)" } else { "" },
    );
}

fn shapes_summary() {
    let mut shapes = SHAPES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(shapes) = shapes.as_mut() else {
        return;
    };
    let mut by_bytes: Vec<(Shape, ShapeCount)> = shapes.iter().map(|(s, c)| (*s, *c)).collect();
    by_bytes.sort_by_key(|(_, c)| std::cmp::Reverse(c.bytes));
    let total: u64 = by_bytes.iter().map(|(_, c)| c.bytes).sum();
    let top: Vec<String> = by_bytes
        .iter()
        .take(12)
        .filter(|(_, c)| c.alive > 0)
        .map(|(s, c)| {
            format!(
                "{}x{}x{} {} {} {}: {} alive {:.0} MB, made {}",
                s.width,
                s.height,
                s.depth,
                if format_name(s.format).is_empty() { "?" } else { format_name(s.format) },
                s.format,
                flag_names(s.flags),
                c.alive,
                c.bytes as f64 / 1048576.0,
                c.made
            )
        })
        .collect();
    let again: Vec<String> = by_bytes
        .iter()
        .filter(|(_, c)| c.made_lately >= 5)
        .map(|(s, c)| format!("{}x{} {} {}: {} in 10 s", s.width, s.height, s.format, flag_names(s.flags), c.made_lately))
        .collect();
    for (_, c) in shapes.iter_mut() {
        c.made_lately = 0;
    }
    tracing::info!(
        "memwatch: targets alive {:.0} MB; most bytes: {}; made 5 or more times in the last 10 s: {}",
        total as f64 / 1048576.0,
        top.join(" | "),
        if again.is_empty() { "none".to_owned() } else { again.join(" | ") }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_fields_are_read_from_proc_text() {
        let status = "Name:\tmain\nRssAnon:\t  366716 kB\nRssFile:\t 3082564 kB\nRssShmem:\t      52 kB\nVmSwap:\t 7000000 kB\n";
        let meminfo = "MemTotal:       16279548 kB\nMemAvailable:    2930000 kB\n";
        assert_eq!(parse_memory(status, meminfo), [366716, 3082564, 52, 7000000, 2930000]);
        assert_eq!(parse_memory("", ""), [0; 5]);
    }

    /// Under Wine, Linux's own count of this process is read through `Z:`.
    #[test]
    fn process_memory_is_read_under_wine() {
        if !std::path::Path::new("Z:\\proc\\self\\status").exists() {
            return;
        }
        let [anon, ..] = process_memory().expect("readable");
        assert!(anon > 0);
        // Ours, not the wineserver's (which `Z:\\proc\\self` is).
        let status = std::fs::read_to_string(own_status_path().expect("this process found")).unwrap();
        assert!(!status.contains("wineserver"), "{status}");
    }

    /// The process is told by its first argument, not by our name among
    /// the arguments (the launcher's).
    #[test]
    fn the_process_is_told_by_its_first_argument() {
        assert!(starts_with_exe(b"Z:\\games\\target\\release\\victory.exe\0--x\0", "victory.exe"));
        assert!(starts_with_exe(b"\"Z:\\a b\\victory.exe\" --x", "victory.exe"));
        assert!(starts_with_exe(b"/home/u/victory.exe", "victory.exe"));
        assert!(!starts_with_exe(
            b"Z:\\anyxboxx.exe\0run\0--victory-exe\0Z:\\release\\victory.exe\0",
            "victory.exe"
        ));
        assert!(!starts_with_exe(b"Z:\\x\\notvictory.exe", "victory.exe"));
        assert!(!starts_with_exe(b"", "victory.exe"));
    }

    #[test]
    fn target_flags_are_named() {
        assert_eq!(flag_names(0x1), "target");
        assert_eq!(flag_names(0x2), "depth");
        assert_eq!(flag_names(0x5), "target+unordered");
        assert_eq!(flag_names(0x0), "");
        assert_eq!(format_name(10), "R16G16B16A16_FLOAT");
        assert_eq!(format_name(9999), "");
    }
}
