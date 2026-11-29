//! View memory (the title's page pool) in place under Wine and
//! vkd3d-proton (`VICTORY_INPLACE_VIEWS=1`, off by default; with
//! `VICTORY_INPLACE` 1 or 2, which say what kinds of title memory are
//! asked for).
//!
//! Why [`super::place_for`] turns view memory down: on Windows the page
//! pool's section is made with `SEC_RESERVE` (refused as a heap), and a
//! heap opened on the title's own view would hold its pages, so the title
//! could not map other pages there. Neither holds the same way under Wine:
//!
//! - `xmem` makes the page pool's section with `SEC_COMMIT` there (a sparse
//!   file, free until touched), and tells it so
//!   ([`super::title_memory_section`]'s `committed`).
//! - vkd3d-proton (read from its source, `libs/vkd3d/device.c` and
//!   `memory.c`, not measured): `OpenExistingHeapFromAddress1` asks no
//!   question of the address (no `VirtualQuery`, no allocation base, no
//!   protection check) and imports `[address, address + size)` with
//!   `VK_EXT_external_memory_host`: a custom heap in the PC's memory,
//!   write-back, buffers only. Vulkan wants the address and size on the
//!   driver's `minImportedHostPointerAlignment` (the GTX 1070's driver
//!   reports 4 KiB); 64 KiB lines are used here.
//!   `OpenExistingHeapFromFileMapping` maps the whole section, opens that
//!   and unmaps it again: never used here (it would pin the whole pool).
//! - If the import fails, vkd3d-proton does NOT fail the call: it falls
//!   back to a fresh allocation of its own, and the GPU then reads and
//!   writes other memory than the title's. Hence the self-test ([`works`])
//!   before the first use and a look at each new region ([`check`]).
//! - Wine knows nothing of the import: `VirtualFree` and `VirtualProtect`
//!   do not fail with error 87 as on Windows. The driver holds the pages
//!   it imported; if the title gave its view another page, the GPU would
//!   keep the old one, unseen. So nothing is ever opened on the title's
//!   own views.
//!
//! What is done instead: each section gets one view of ours of all of it
//! ([`super::beside`], made once and kept), and parts of THAT view are
//! opened as heaps, a [`CHUNK`]-aligned stretch of the section's offsets
//! around what is asked for (a region). A region names section pages, not
//! title addresses: it stays right whatever the title maps where. What a
//! title address shows is looked up when a buffer is placed ([`cover`]); when
//! the title maps something else there, the placed buffer is let go as for
//! any memory in place ([`super::title_memory_freeing`], called by
//! `crate::watch` before every unmapping and remapping). Placing a buffer
//! over a stretch of pages whose views do not follow one another in the
//! section ([`Cover::Scattered`]) is not possible: those stay copies.
//!
//! The idea of keying what is opened by the section's offsets instead of the
//! title's addresses is also in Stellarr Studio's kelvaroq patch
//! `0063-uma.patch` (`inplace/pool.rs`, GPL-3.0-or-later); nothing of it is
//! copied here.
//!
//! What it costs, not measured: the driver pins every page of a region
//! (a page of the sparse file never touched becomes a page of RAM), and a
//! region is kept until its section goes ([`section_gone`]), since nothing
//! tells when the last placed buffer lets go of its heap. Hence
//! `VICTORY_INPLACE_VIEWS_MB` (2048) over all regions. The GPU reads these
//! buffers over PCIe instead of from its own memory.
//!
//! shortcut: after [`cover`] and [`super::beside`] the title may map other
//! pages at the address before the caller stores the buffer; the same
//! window exists in [`super::place_for`] and `crate::port`.

use super::*;

use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};

/// A region's line in the section: what is asked for is widened to it, so
/// that the next buffers nearby find a region open.
const CHUNK: u64 = 4 << 20;

/// The most bytes of the GPU's look at a new region ([`check`]).
const LOOK: usize = 64 << 10;

/// Indices of [`STATS`].
const REGIONS_NOW: usize = 0;
const REGION_BYTES: usize = 1;
const PLACED: usize = 2;
const NOT_ONE_RUN: usize = 3;
const NOT_COMMITTED: usize = 4;
const NO_VIEW: usize = 5;
const REFUSED: usize = 6;
const NO_BUFFER: usize = 7;
const OVER: usize = 8;
const LOOK_SAME: usize = 9;
const LOOK_UNKNOWN: usize = 10;
const LOOK_DIFFERS: usize = 11;
const LOOK_FAILED: usize = 12;
const VIEWS_KEPT: usize = 13;

/// Regions open now and their bytes; buffers placed in them since the
/// start; asks turned down (not one run of a section, section not
/// committed, no view of ours, refused by the host, no buffer, over
/// `VICTORY_INPLACE_VIEWS_MB`); new regions the GPU's look found the same,
/// could not tell, found different, could not read; views of ours kept
/// after their section went.
static STATS: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];

/// Set when a region read other bytes than the title's: the host imported
/// nothing (see the header); nothing more is opened in this run.
static DISABLED: AtomicBool = AtomicBool::new(false);

/// `VICTORY_INPLACE_VIEWS=1` under Wine: view memory that is one run of a
/// committed section is opened in place through a view of ours. Anything
/// else, or not under Wine: off, as before.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let asked = std::env::var("VICTORY_INPLACE_VIEWS").is_ok_and(|v| v.trim() == "1");
        if asked && !on_wine() {
            tracing::warn!("VICTORY_INPLACE_VIEWS=1 is for Wine and vkd3d-proton only: ignored on this host");
        }
        asked && on_wine()
    })
}

/// Whether we run under Wine (its ntdll exports `wine_get_version`); as
/// `victory-hle`'s `xmem::on_wine`.
fn on_wine() -> bool {
    static WINE: OnceLock<bool> = OnceLock::new();
    *WINE.get_or_init(|| {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        // SAFETY: plain lookups in ntdll, always loaded.
        unsafe {
            let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
        }
    })
}

/// The most bytes of all regions at once (`VICTORY_INPLACE_VIEWS_MB`,
/// 2048): their pages are pinned in the PC's memory while they stand.
fn most() -> u64 {
    static MOST: OnceLock<u64> = OnceLock::new();
    *MOST.get_or_init(|| std::env::var("VICTORY_INPLACE_VIEWS_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(2048) << 20)
}

/// Part of our view of a section, opened as a heap: section offsets
/// `[from, to)`, our view's base address.
struct Region {
    section: usize,
    base: usize,
    from: u64,
    to: u64,
    heap: ID3D12Heap,
}

// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Region {}

static REGIONS: Mutex<Vec<Region>> = Mutex::new(Vec::new());

/// Sections a region was ever opened on, until they go: our view of them
/// must stay mapped (a placed buffer may still hold a heap on it).
static HELD: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// The probe's queue, kept for the look at new regions.
struct Kept(Rig);

// SAFETY: D3D12 objects are free-threaded and the event is a plain kernel
// handle; the mutex lets one thread use it at a time.
unsafe impl Send for Kept {}

static RIG: Mutex<Option<Kept>> = Mutex::new(None);

fn with_rig<T>(device: &ID3D12Device, f: impl FnOnce(&mut Rig) -> windows::core::Result<T>) -> windows::core::Result<T> {
    let mut kept = RIG.lock().unwrap_or_else(|e| e.into_inner());
    if kept.as_ref().is_none_or(|k| k.0.device.as_raw() != device.as_raw()) {
        *kept = Some(Kept(Rig::new(device)?));
    }
    match kept.as_mut() {
        Some(k) => f(&mut k.0),
        None => Err(windows::core::Error::empty()),
    }
}

/// Title memory `[start, start + len)` of view memory in place, if [`on`];
/// `None` leaves the caller to make a copy, as before. [`super::place_for`]
/// has checked [`super::level`].
pub(super) fn place_for(start: u64, len: u64, window: bool) -> Option<Placed> {
    if !on() || DISABLED.load(Ordering::Relaxed) {
        return None;
    }
    let host = crate::host::host()?;
    if !works(&host.device) {
        return None;
    }
    let tried = match place_in(&host.device, start, len) {
        Err((NOT_ONE_RUN, _)) if stitch_on() => place_stitched(&host.device, start, len),
        other => other,
    };
    match tried {
        Ok(placed) => {
            super::counted(window, len);
            let n = STATS[PLACED].fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 8 || n.is_power_of_two() {
                tracing::info!(start = format_args!("{start:#x}"), len, window, "view memory in place through a view of ours (VICTORY_INPLACE_VIEWS)");
            }
            Some(placed)
        }
        Err((at, why)) => {
            let n = STATS[at].fetch_add(1, Ordering::Relaxed) + 1;
            if at != NOT_ONE_RUN && (n <= 8 || n.is_power_of_two()) {
                tracing::warn!(start = format_args!("{start:#x}"), len, window, why, "view memory not in place: a copy as before");
            }
            None
        }
    }
}

/// The self-test's verdict on `device`, made once ([`self_test`]) and
/// logged.
fn works(device: &ID3D12Device) -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        let (ok, lines) = self_test(device);
        for line in &lines {
            tracing::info!("in place views self-test: {line}");
        }
        if !ok {
            tracing::warn!("in place views self-test failed: VICTORY_INPLACE_VIEWS does nothing in this run");
        }
        ok
    })
}

/// [`place_for`]'s work, without the switches: the region of our view of
/// the section that holds the pages of `[start, start + len)`, opened if
/// none does, and a buffer placed in it. `Err` with the statistic to count
/// and why.
pub(super) fn place_in(device: &ID3D12Device, start: u64, len: u64) -> Result<Placed, (usize, String)> {
    let at = start & !(K64 as u64 - 1);
    let end = (start + len.max(1)).next_multiple_of(K64 as u64);
    let bytes = end - at;
    let Cover::Run(section, offset) = cover(at as usize, bytes as usize) else {
        return Err((NOT_ONE_RUN, format!("not one run of a section: {:?}", cover(at as usize, bytes as usize))));
    };
    if offset % K64 as u64 != 0 {
        return Err((NOT_ONE_RUN, format!("section offset {offset:#x} off the 64 KiB lines")));
    }
    // The read guard goes at the end of the statement ([`beside`] may write).
    let known = views().sections.iter().find(|s| s.0 == section).map(|s| (s.1, s.2));
    let Some((size, committed)) = known else {
        return Err((NOT_COMMITTED, "the section is not known".to_owned()));
    };
    if !committed {
        return Err((NOT_COMMITTED, "the section is reserved, not committed".to_owned()));
    }
    let Some(ours) = beside(at as usize, bytes as usize) else {
        return Err((NO_VIEW, "no view of ours of the section".to_owned()));
    };
    let base = ours - offset as usize;
    if cover(at as usize, bytes as usize) != Cover::Run(section, offset) {
        return Err((NOT_ONE_RUN, "the title mapped other pages meanwhile".to_owned()));
    }
    let mut regions = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    let found = regions.iter().find(|r| r.section == section && r.base == base && r.from <= offset && offset + bytes <= r.to).map(|r| (r.from, r.heap.clone()));
    let (from, to, heap, new) = match found {
        // `to` is only used for a new region.
        Some((from, heap)) => (from, 0, heap, false),
        None => {
            let (from, to) = chunk(offset, offset + bytes, size);
            if STATS[REGION_BYTES].load(Ordering::Relaxed) + (to - from) > most() {
                return Err((OVER, format!("{} MB of regions already, over VICTORY_INPLACE_VIEWS_MB", STATS[REGION_BYTES].load(Ordering::Relaxed) >> 20)));
            }
            let heap = open(device, From::Part(base + from as usize, (to - from) as usize)).map_err(|e| (REFUSED, format!("refused by the host: {e}")))?;
            (from, to, heap, true)
        }
    };
    let buffer = place(device, &heap, offset - from, bytes).map_err(|e| (NO_BUFFER, format!("no buffer placed in the region: {e}")))?;
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() } + (start - at);
    let placed = Placed { buffer, heap, gpu, bias: start - at };
    if new {
        // A difference or a failure is counted by the caller, as any refusal.
        match check(device, &placed, ours + (start - at) as usize, len) {
            Ok(Canary::Differs) => {
                DISABLED.store(true, Ordering::Relaxed);
                tracing::warn!(
                    section = format_args!("{section:#x}"),
                    offset = format_args!("{offset:#x}"),
                    "a new region read other bytes than the title's (the host did not import the memory): VICTORY_INPLACE_VIEWS off for the rest of the run"
                );
                return Err((LOOK_DIFFERS, "the GPU read other bytes than the title's".to_owned()))
            }
            Ok(Canary::Same) => STATS[LOOK_SAME].fetch_add(1, Ordering::Relaxed),
            Ok(Canary::Unknown) => STATS[LOOK_UNKNOWN].fetch_add(1, Ordering::Relaxed),
            Err(e) => return Err((LOOK_FAILED, format!("the GPU's look at the region failed: {e}"))),
        };
        regions.push(Region { section, base, from, to, heap: placed.heap.clone() });
        STATS[REGIONS_NOW].fetch_add(1, Ordering::Relaxed);
        STATS[REGION_BYTES].fetch_add(to - from, Ordering::Relaxed);
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        if !held.contains(&section) {
            held.push(section);
        }
    }
    Ok(placed)
}

/// `VICTORY_INPLACE_STITCH=1` (with [`on`]): title memory whose pages are
/// not one run of a section ([`Cover::Scattered`], `NOT_ONE_RUN`: 470
/// windows in run1, 2026-11-28, each a copy) is opened in place through a
/// stitched view ([`place_stitched`]). Off by default until a run measures it.
fn stitch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("VICTORY_INPLACE_STITCH").is_ok_and(|v| v.trim() == "1"))
}

/// A piece of a stitched view: `bytes` of `section` from `offset`, all on
/// 64 KiB lines.
type Piece = (usize, u64, u64);

/// A stitched view of ours: the title's pieces, mapped one after the other
/// from `base` into a placeholder of ours, and the heap opened over all of
/// it. Kept until one of its sections goes ([`section_gone`]); its views
/// are never unmapped (a placed buffer may still hold the heap: the same
/// rule as our views of whole sections, [`HELD`]).
struct Stitch {
    pieces: Vec<Piece>,
    /// The title address it was made for: a later ask inside
    /// `[title_at, title_at + bytes)` while the title still shows the same
    /// pieces there takes it, at its offset.
    title_at: usize,
    base: usize,
    bytes: u64,
    heap: ID3D12Heap,
}

// SAFETY: D3D12 heaps are free-threaded; the rest is plain data.
unsafe impl Send for Stitch {}

static STITCHES: Mutex<Vec<Stitch>> = Mutex::new(Vec::new());

/// Stitched views open now, their bytes, buffers placed in them, and
/// stitched views given up (holes or pieces off the 64 KiB lines, a
/// section not committed, the mapping refused, the title mapping other
/// pages meanwhile).
static STITCHED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The pieces the title's views show `[at, at + len)` (64 KiB aligned) as,
/// consecutive pieces of one section joined; `None` if a view is missing
/// or a piece is off the 64 KiB lines.
fn pieces(at: usize, len: usize) -> Option<Vec<Piece>> {
    pieces_in(&views().views, at, len)
}

fn pieces_in(views: &BTreeMap<usize, (usize, usize, u64)>, at: usize, len: usize) -> Option<Vec<Piece>> {
    let end = at.checked_add(len)?;
    let (&first, _) = views.range(..=at).next_back()?;
    let mut out: Vec<Piece> = Vec::new();
    let mut reached = at;
    let mut view = first;
    while reached < end {
        let &(bytes, section, offset) = views.get(&view)?;
        if view > reached || view + bytes <= reached {
            return None;
        }
        let from = offset + (reached - view) as u64;
        let n = ((view + bytes).min(end) - reached) as u64;
        if !from.is_multiple_of(K64 as u64) || !n.is_multiple_of(K64 as u64) {
            return None;
        }
        match out.last_mut() {
            Some(last) if last.0 == section && last.1 + last.2 == from => last.2 += n,
            _ => out.push((section, from, n)),
        }
        reached += n as usize;
        view = reached;
    }
    Some(out)
}

/// Maps `pieces` one after the other into a new placeholder of ours: its
/// base, or why not (and nothing is left mapped).
///
/// SAFETY: the caller holds the title's sections open (they are known to
/// [`super::title_memory_section`]).
unsafe fn map_stitched(pieces: &[Piece]) -> Result<usize, String> {
    let bytes: u64 = pieces.iter().map(|p| p.2).sum();
    // SAFETY (the whole function): our own placeholder and views of it.
    unsafe {
        let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
        let hole = mem::VirtualAlloc2(process, std::ptr::null(), bytes as usize, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0)
            .cast::<u8>();
        if hole.is_null() {
            return Err(format!("no placeholder of {bytes} bytes: {}", std::io::Error::last_os_error()));
        }
        let mut at = 0usize;
        let mut mapped: Vec<mem::MEMORY_MAPPED_VIEW_ADDRESS> = Vec::new();
        let undo = |mapped: &[mem::MEMORY_MAPPED_VIEW_ADDRESS]| {
            for &v in mapped {
                mem::UnmapViewOfFile2(process, v, mem::MEM_PRESERVE_PLACEHOLDER);
            }
            // The placeholders left, split or not, from the hole on.
            let mut free = 0usize;
            while free < bytes as usize {
                let mut info: mem::MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                if mem::VirtualQuery(hole.add(free).cast(), &mut info, size_of::<mem::MEMORY_BASIC_INFORMATION>()) == 0 || info.RegionSize == 0 {
                    break;
                }
                mem::VirtualFree(hole.add(free).cast(), 0, mem::MEM_RELEASE);
                free += info.RegionSize;
            }
        };
        for (i, &(section, offset, n)) in pieces.iter().enumerate() {
            if i + 1 < pieces.len() && mem::VirtualFree(hole.add(at).cast(), n as usize, mem::MEM_RELEASE | mem::MEM_PRESERVE_PLACEHOLDER) == 0 {
                let why = format!("placeholder not split: {}", std::io::Error::last_os_error());
                undo(&mapped);
                return Err(why);
            }
            let view = mem::MapViewOfFile3(section as _, process, hole.add(at).cast(), offset, n as usize, mem::MEM_REPLACE_PLACEHOLDER, mem::PAGE_READWRITE, std::ptr::null_mut(), 0);
            if view.Value != hole.add(at).cast() {
                let why = format!("piece {i} not mapped: {}", std::io::Error::last_os_error());
                undo(&mapped);
                return Err(why);
            }
            mapped.push(view);
            at += n as usize;
        }
        Ok(hole as usize)
    }
}

/// [`place_in`] for title memory whose pages are not one run of a section:
/// the title's pieces mapped in its order into a placeholder of ours (a
/// stitched view, made once for those pieces and kept) and opened as one
/// heap, a buffer placed in it. Measured feasible on the GTX 1070 under
/// Wine with vkd3d-proton master 71cae09: pages of two sections out of
/// order read and written in place
/// (`warp_a_stitched_view_of_two_sections_opens_as_one_heap`). Its views
/// name section pages, so they stay right whatever the title maps where;
/// when the title maps other pages at the address, the placed buffer is let
/// go as any memory in place (`crate::watch` calls
/// [`super::title_memory_freeing`]).
pub(super) fn place_stitched(device: &ID3D12Device, start: u64, len: u64) -> Result<Placed, (usize, String)> {
    let give_up = |why: String| {
        STITCHED[3].fetch_add(1, Ordering::Relaxed);
        Err((NOT_ONE_RUN, why))
    };
    let at = start & !(K64 as u64 - 1);
    let end = (start + len.max(1)).next_multiple_of(K64 as u64);
    let bytes = end - at;
    crate::watch::lazy_back::materialize(at as usize, bytes as usize);
    let Some(pieces) = pieces(at as usize, bytes as usize) else {
        return give_up("stitched: a hole, or a piece off the 64 KiB lines".to_owned());
    };
    {
        let v = views();
        if !pieces.iter().all(|p| v.sections.iter().any(|s| s.0 == p.0 && s.2)) {
            return give_up("stitched: a section not known or not committed".to_owned());
        }
    }
    let mut stitches = STITCHES.lock().unwrap_or_else(|e| e.into_inner());
    // One made for a stretch around this one that still shows the same
    // pieces (the common case: several buffers in one window), else one of
    // exactly these pieces made for another address.
    let around = stitches.iter().find(|st| {
        st.title_at <= at as usize
            && end as usize <= st.title_at + st.bytes as usize
            && self::pieces(st.title_at, st.bytes as usize).as_ref() == Some(&st.pieces)
    });
    let found = around
        .map(|st| (st.base, st.heap.clone(), at - st.title_at as u64))
        .or_else(|| stitches.iter().find(|st| st.pieces == pieces).map(|st| (st.base, st.heap.clone(), 0)));
    let (base, heap, within, new) = match found {
        Some((base, heap, within)) => (base, heap, within, false),
        None => {
            if STATS[REGION_BYTES].load(Ordering::Relaxed) + STITCHED[1].load(Ordering::Relaxed) + bytes > most() {
                return Err((OVER, format!("{} MB in place already, over VICTORY_INPLACE_VIEWS_MB", (STATS[REGION_BYTES].load(Ordering::Relaxed) + STITCHED[1].load(Ordering::Relaxed)) >> 20)));
            }
            // SAFETY: every section of the pieces is known (checked above).
            let base = match unsafe { map_stitched(&pieces) } {
                Ok(base) => base,
                Err(why) => return give_up(format!("stitched: {why}")),
            };
            // The title may have mapped other pages there meanwhile: then
            // the stitched view stands for nothing it shows (kept: a later
            // ask for the same pieces finds it unopened, harmless).
            if self::pieces(at as usize, bytes as usize).as_ref() != Some(&pieces) {
                return give_up("stitched: the title mapped other pages meanwhile".to_owned());
            }
            let heap = open(device, From::Part(base, bytes as usize)).map_err(|e| (REFUSED, format!("stitched view refused by the host: {e}")))?;
            (base, heap, 0, true)
        }
    };
    let buffer = place(device, &heap, within, bytes).map_err(|e| (NO_BUFFER, format!("no buffer placed in the stitched view: {e}")))?;
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() } + (start - at);
    let placed = Placed { buffer, heap, gpu, bias: start - at };
    if new {
        match check(device, &placed, base + (start - at) as usize, len) {
            Ok(Canary::Differs) => {
                DISABLED.store(true, Ordering::Relaxed);
                tracing::warn!(pieces = pieces.len(), bytes, "a stitched view read other bytes than the title's (the host did not import the memory): VICTORY_INPLACE_VIEWS off for the rest of the run");
                return Err((LOOK_DIFFERS, "the GPU read other bytes than the title's".to_owned()));
            }
            Ok(Canary::Same) => STATS[LOOK_SAME].fetch_add(1, Ordering::Relaxed),
            Ok(Canary::Unknown) => STATS[LOOK_UNKNOWN].fetch_add(1, Ordering::Relaxed),
            Err(e) => return Err((LOOK_FAILED, format!("the GPU's look at the stitched view failed: {e}"))),
        };
        let n = STITCHED[0].fetch_add(1, Ordering::Relaxed) + 1;
        STITCHED[1].fetch_add(bytes, Ordering::Relaxed);
        if n <= 8 || n.is_power_of_two() {
            tracing::info!(start = format_args!("{start:#x}"), bytes, pieces = pieces.len(), "title memory in place through a stitched view (VICTORY_INPLACE_STITCH)");
        }
        stitches.push(Stitch { pieces, title_at: at as usize, base, bytes, heap: placed.heap.clone() });
    }
    STITCHED[2].fetch_add(1, Ordering::Relaxed);
    Ok(placed)
}

/// The region's span of section offsets for the ask `[from, to)` (64 KiB
/// aligned): out to [`CHUNK`] lines, not past the section's `size`.
fn chunk(from: u64, to: u64, size: u64) -> (u64, u64) {
    let lo = from - from % CHUNK;
    let hi = to.next_multiple_of(CHUNK).min(size.next_multiple_of(K64 as u64)).max(to);
    (lo, hi)
}

/// What the GPU's look at a region tells.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Canary {
    /// It read what the CPU reads there.
    Same,
    /// Nothing to tell by: zeros, or bytes the title changed meanwhile.
    Unknown,
    /// It read other bytes: the host imported nothing.
    Differs,
}

/// The verdict on `got`, what the GPU read, against what the CPU read just
/// `before` and just `after`. Only bytes the CPU saw the same both times
/// and not zero count (the title may be writing meanwhile; a fresh
/// allocation reads zeros); most of them wrong is a difference.
fn canary(got: &[u8], before: &[u8], after: &[u8]) -> Canary {
    let (mut right, mut wrong) = (0usize, 0usize);
    for ((&g, &b), &a) in got.iter().zip(before).zip(after) {
        if b != a || b == 0 {
            continue;
        }
        if g == b {
            right += 1;
        } else {
            wrong += 1;
        }
    }
    if wrong > right {
        Canary::Differs
    } else if right > 0 && wrong == 0 {
        Canary::Same
    } else {
        Canary::Unknown
    }
}

/// The GPU reads up to [`LOOK`] bytes of `placed` from the title memory's
/// first byte; the CPU reads the same bytes at `ours` (our view, which no
/// guard covers) just before and just after.
fn check(device: &ID3D12Device, placed: &Placed, ours: usize, len: u64) -> windows::core::Result<Canary> {
    let n = (len.max(1) as usize).min(LOOK);
    let read = |into: &mut Vec<u8>| {
        // SAFETY: our view of the section, mapped for good, holds the
        // `n` bytes from `ours` (inside the region just opened).
        unsafe { std::ptr::copy_nonoverlapping(ours as *const u8, into.as_mut_ptr(), n) };
    };
    let (mut before, mut after) = (vec![0u8; n], vec![0u8; n]);
    read(&mut before);
    let got = with_rig(device, |rig| rig.fetch(&placed.buffer, placed.bias, n))?;
    read(&mut after);
    Ok(canary(&got, &before, &after))
}

/// The runtime lets go of `section` (or gives its handle to another): its
/// regions are forgotten (their heaps go with the last buffer placed in
/// them). Whether a region was ever opened on it: then our view of it must
/// stay mapped.
pub(super) fn section_gone(section: usize) -> bool {
    {
        // Its stitched views: forgotten (their heaps go with the last buffer
        // placed in them; their views stay mapped, as our views do).
        let mut stitches = STITCHES.lock().unwrap_or_else(|e| e.into_inner());
        stitches.retain(|st| {
            let keep = st.pieces.iter().all(|p| p.0 != section);
            if !keep {
                STITCHED[0].fetch_sub(1, Ordering::Relaxed);
                STITCHED[1].fetch_sub(st.bytes, Ordering::Relaxed);
                STATS[VIEWS_KEPT].fetch_add(1, Ordering::Relaxed);
            }
            keep
        });
    }
    {
        let mut regions = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
        regions.retain(|r| {
            let keep = r.section != section;
            if !keep {
                STATS[REGIONS_NOW].fetch_sub(1, Ordering::Relaxed);
                STATS[REGION_BYTES].fetch_sub(r.to - r.from, Ordering::Relaxed);
            }
            keep
        });
    }
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let Some(i) = held.iter().position(|&s| s == section) else {
        return false;
    };
    held.swap_remove(i);
    STATS[VIEWS_KEPT].fetch_add(1, Ordering::Relaxed);
    true
}

/// The line for [`super::say`], while [`on`].
pub(super) fn line() -> Option<String> {
    if !on() {
        return None;
    }
    let s: Vec<u64> = STATS.iter().map(|s| s.load(Ordering::Relaxed)).collect();
    Some(format!(
        "view memory in place (VICTORY_INPLACE_VIEWS=1){}: {} regions of our views open ({} MB pinned), {} buffers placed in them since the start; \
         turned down: {} not one run of a section, {} section not committed, {} no view of ours, {} refused by the host, {} no buffer, \
         {} over VICTORY_INPLACE_VIEWS_MB; the GPU's look at new regions: {} same, {} nothing to tell, {} different, {} failed; \
         {} views of ours kept after their section went{}",
        if DISABLED.load(Ordering::Relaxed) { " OFF after a difference" } else { "" },
        s[REGIONS_NOW],
        s[REGION_BYTES] >> 20,
        s[PLACED],
        s[NOT_ONE_RUN],
        s[NOT_COMMITTED],
        s[NO_VIEW],
        s[REFUSED],
        s[NO_BUFFER],
        s[OVER],
        s[LOOK_SAME],
        s[LOOK_UNKNOWN],
        s[LOOK_DIFFERS],
        s[LOOK_FAILED],
        s[VIEWS_KEPT],
        if stitch_on() {
            format!(
                "; stitched views (VICTORY_INPLACE_STITCH=1): {} open ({} MB pinned), {} buffers placed in them, {} given up",
                STITCHED[0].load(Ordering::Relaxed),
                STITCHED[1].load(Ordering::Relaxed) >> 20,
                STITCHED[2].load(Ordering::Relaxed),
                STITCHED[3].load(Ordering::Relaxed)
            )
        } else {
            String::new()
        },
    ))
}

/// What this PC's host makes of a heap opened on part of a view of a
/// committed section, the way `xmem` makes the page pool under Wine, on
/// memory of the test's own: a second view stands for the title's. The
/// GPU must read what the CPU wrote through the other view, also after the
/// heap was opened, and its writes must show there. Whether a shader's
/// write through unordered access shows is told too, but not required (it
/// needs `D3DCompile`). The views stay mapped (512 KiB): the host may let
/// go of the import a moment after the heap's last reference.
pub(super) fn self_test(device: &ID3D12Device) -> (bool, Vec<String>) {
    const SIZE: usize = 8 * K64;
    let mut lines = Vec::new();
    if device.cast::<ID3D12Device13>().is_err() {
        lines.push("no ID3D12Device13 (OpenExistingHeapFromAddress1): parts of a view cannot be opened".to_owned());
        return (false, lines);
    }
    let mut rig = match Rig::new(device) {
        Ok(rig) => rig,
        Err(e) => {
            lines.push(format!("no queue of its own: {e}"));
            return (false, lines);
        }
    };
    let invalid = windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    // SAFETY: plain section creation.
    let handle = unsafe { mem::CreateFileMappingW(invalid, std::ptr::null(), mem::PAGE_READWRITE | mem::SEC_COMMIT, 0, SIZE as u32, std::ptr::null()) };
    if handle.is_null() {
        lines.push(format!("no committed section to try with: {}", std::io::Error::last_os_error()));
        return (false, lines);
    }
    // SAFETY: two views of all of the section just made.
    let (ours, title) = unsafe {
        (
            mem::MapViewOfFile(handle, mem::FILE_MAP_WRITE, 0, 0, SIZE).Value.cast::<u8>(),
            mem::MapViewOfFile(handle, mem::FILE_MAP_WRITE, 0, 0, SIZE).Value.cast::<u8>(),
        )
    };
    // SAFETY: the views keep the section; the handle is ours.
    unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
    if ours.is_null() || title.is_null() {
        lines.push(format!("no views of the section: {}", std::io::Error::last_os_error()));
        return (false, lines);
    }
    // The part: pages 1..5 of our view; the title's view shows the same.
    let bytes = 4 * K64;
    // SAFETY: inside the views (8 pages).
    let (part, shown) = unsafe { (ours.add(K64), title.add(K64)) };
    fill(shown, bytes, 5);
    let opened = open(device, From::Part(part as usize, bytes));
    lines.push(format!("a part of a view of a committed section (OpenExistingHeapFromAddress1): {}", hr(&opened)));
    let Ok(heap) = &opened else {
        return (false, lines);
    };
    lines.push(describe(heap));
    let placed = place(device, heap, 0, bytes as u64);
    lines.push(format!("a buffer placed in it: {}", hr(&placed)));
    let Ok(buffer) = &placed else {
        return (false, lines);
    };
    let reads = rig.fetch(buffer, 0, bytes).is_ok_and(|got| same(shown, &got));
    fill(shown, bytes, 91);
    let later = rig.fetch(buffer, 0, bytes).is_ok_and(|got| same(shown, &got));
    let new: Vec<u8> = (0..K64).map(|i| (i as u8) ^ 0x6c).collect();
    // SAFETY: inside the title's view.
    let writes = rig.store(buffer, K64 as u64, &new).is_ok() && same(unsafe { shown.add(K64) }, &new);
    // SAFETY: the first 12 bytes of the part, through the title's view.
    let shader = unsafe {
        shown.cast::<[u32; 3]>().write_unaligned([40, 2, 0]);
        let shaded = rig.shade(buffer.GetGPUVirtualAddress());
        shaded.is_ok() && shown.cast::<[u32; 3]>().read_unaligned()[2] == 42
    };
    lines.push(format!(
        "the GPU reads what the CPU wrote through another view {reads}, and what it wrote after the heap was opened {later}; \
         the CPU reads through the other view what the GPU copied there {writes}; and what a shader wrote {shader} (not required)"
    ));
    let ok = reads && later && writes;
    lines.push(format!(
        "VERDICT: view memory can be used in place through a view of ours: {ok}{}",
        if ok { "" } else { " (the host may have fallen back to memory of its own: vkd3d-proton does so when the import fails)" }
    ));
    (ok, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pieces of a stretch of title memory: views cut to the stretch,
    /// consecutive pages of one section joined, in the title's order; a
    /// hole or a piece off the 64 KiB lines gives none.
    #[test]
    fn pieces_follow_the_title_views_and_join_runs_of_a_section() {
        let k = K64;
        let (a, b, x) = (0xa0usize, 0xb0usize, 0x10_0000_0000usize);
        let mut views = BTreeMap::new();
        // A 0..2, B 4..5, A 2..3, A 3..4 (this one continues the one before).
        views.insert(x, (2 * k, a, 0u64));
        views.insert(x + 2 * k, (k, b, 4 * k as u64));
        views.insert(x + 3 * k, (k, a, 2 * k as u64));
        views.insert(x + 4 * k, (k, a, 3 * k as u64));
        let kk = k as u64;
        assert_eq!(pieces_in(&views, x, 5 * k), Some(vec![(a, 0, 2 * kk), (b, 4 * kk, kk), (a, 2 * kk, 2 * kk)]));
        // From inside the first view, to inside nothing past the last: a hole.
        assert_eq!(pieces_in(&views, x + k, 2 * k), Some(vec![(a, kk, kk), (b, 4 * kk, kk)]));
        assert_eq!(pieces_in(&views, x, 6 * k), None, "past the last view: a hole");
        assert_eq!(pieces_in(&views, x - k, 2 * k), None, "before the first view: a hole");
        // A view off the 64 KiB lines in its section.
        views.insert(x + 5 * k, (k, b, 0x1000));
        assert_eq!(pieces_in(&views, x + 4 * k, 2 * k), None, "a piece off the lines");
    }

    /// The whole stitched path: title views of two sections out of order
    /// (as `xmem` maps physical pages: one view per page), registered as
    /// the runtime does, are placed through a stitched view. The GPU reads
    /// the title's bytes and its writes show in the title's views; the same
    /// pieces asked again find the same view; a section going forgets it.
    /// On the card under Wine (no software adapter there: `warp_or_card`).
    #[test]
    fn warp_scattered_title_memory_is_used_in_place_through_a_stitched_view() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp_or_card() else {
            eprintln!("stitched path: no device; skipped");
            return;
        };
        if device.cast::<ID3D12Device13>().is_err() {
            eprintln!("stitched path: no ID3D12Device13; skipped");
            return;
        }
        const K: usize = 64 << 10;
        // The title's order: (section, page).
        const ORDER: [(usize, usize); 4] = [(1, 2), (0, 0), (0, 1), (1, 0)];
        // SAFETY (the whole test): the sections, placeholder and views made
        // here.
        unsafe {
            let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
            let sections: Vec<_> = (0..2)
                .map(|_| {
                    let s = mem::CreateFileMappingW(
                        windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                        std::ptr::null(),
                        mem::PAGE_READWRITE | mem::SEC_COMMIT,
                        0,
                        4 * K as u32,
                        std::ptr::null(),
                    );
                    assert!(!s.is_null());
                    crate::inplace::title_memory_section(s as usize, 4 * K as u64, true);
                    s
                })
                .collect();
            let hole = mem::VirtualAlloc2(process, std::ptr::null(), 4 * K, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0)
                .cast::<u8>();
            assert!(!hole.is_null());
            for page in 0..3 {
                assert!(mem::VirtualFree(hole.add(page * K).cast(), K, mem::MEM_RELEASE | mem::MEM_PRESERVE_PLACEHOLDER) != 0);
            }
            let mut views = Vec::new();
            for (page, &(s, from)) in ORDER.iter().enumerate() {
                let view = mem::MapViewOfFile3(sections[s], process, hole.add(page * K).cast(), (from * K) as u64, K, mem::MEM_REPLACE_PLACEHOLDER, mem::PAGE_READWRITE, std::ptr::null_mut(), 0);
                assert!(!view.Value.is_null(), "{}", std::io::Error::last_os_error());
                crate::inplace::title_memory_view(view.Value as usize, K, sections[s] as usize, (from * K) as u64);
                views.push(view);
            }
            let base = hole as u64;
            let (start, len) = (base + 0x80, (4 * K - 0x80) as u64);
            assert!(matches!(place_in(&device, start, len), Err((NOT_ONE_RUN, _))), "one region cannot hold it: the case for stitching");
            for (i, b) in std::slice::from_raw_parts_mut(start as *mut u8, len as usize).iter_mut().enumerate() {
                *b = (i * 11 + 5) as u8;
            }
            let open_before = STITCHED[0].load(Ordering::Relaxed);
            let placed = place_stitched(&device, start, len).unwrap_or_else(|e| panic!("not placed: {e:?}"));
            assert_eq!(placed.bias, 0x80);
            assert_eq!(STITCHED[0].load(Ordering::Relaxed), open_before + 1, "one stitched view opened");
            let mut rig = Rig::new(&device).unwrap();
            let got = rig.fetch(&placed.buffer, placed.bias, len as usize).unwrap();
            let want = std::slice::from_raw_parts(start as *const u8, len as usize);
            let wrong = got.iter().zip(want).position(|(a, b)| a != b);
            assert!(wrong.is_none(), "the GPU reads other bytes than the title's from byte {wrong:?}");
            // A GPU write in the title's page 3 (section 1, page 0).
            rig.store(&placed.buffer, placed.bias + (3 * K - 0x80) as u64, &[0x77; 300]).unwrap();
            assert!(std::slice::from_raw_parts(hole.add(3 * K), 300).iter().all(|&b| b == 0x77), "the GPU's write shows in the title's view");
            // The same pieces again: the same stitched view.
            let second = place_stitched(&device, base, 100).unwrap_or_else(|e| panic!("not placed: {e:?}"));
            assert_eq!(STITCHED[0].load(Ordering::Relaxed), open_before + 1, "an ask inside the stretch takes its stitched view");
            assert_eq!(second.heap.as_raw(), placed.heap.as_raw());
            drop((placed, second));
            // A section goes: its stitched view is forgotten.
            crate::inplace::title_memory_section_gone(sections[1] as usize);
            assert_eq!(STITCHED[0].load(Ordering::Relaxed), open_before, "forgotten with its section");
            assert!(STITCHES.lock().unwrap().iter().all(|st| st.pieces.iter().all(|p| p.0 != sections[1] as usize)));
            eprintln!("stitched path: 4 title pages of 2 sections placed in place, read and written by the GPU");
            for view in views {
                mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER);
            }
            crate::inplace::views_gone(base as usize, 4 * K);
            crate::inplace::title_memory_section_gone(sections[0] as usize);
            for page in 0..4 {
                mem::VirtualFree(hole.add(page * K).cast(), 0, mem::MEM_RELEASE);
            }
            for s in sections {
                windows_sys::Win32::Foundation::CloseHandle(s);
            }
        }
    }

    /// Only bytes the CPU saw unchanged and not zero tell anything.
    #[test]
    fn the_look_tells_only_by_bytes_that_stood_still() {
        let title = [7u8, 0, 9, 9, 3, 3, 1, 1];
        assert_eq!(canary(&title, &title, &title), Canary::Same);
        // A fresh allocation of the host's: zeros where the title has bytes.
        assert_eq!(canary(&[0; 8], &title, &title), Canary::Differs);
        // All zeros: nothing to tell by.
        assert_eq!(canary(&[0; 8], &[0; 8], &[0; 8]), Canary::Unknown);
        // The title writing meanwhile: those bytes do not count.
        let after = [8u8, 0, 10, 10, 4, 4, 2, 2];
        assert_eq!(canary(&[5; 8], &title, &after), Canary::Unknown);
        // One byte off among many right: not a difference, not the same.
        let mut got = title;
        got[2] = 0;
        assert_eq!(canary(&got, &title, &title), Canary::Unknown);
    }

    /// A region is the ask widened to the chunk lines, inside the section.
    #[test]
    fn a_region_is_the_ask_out_to_the_chunk_lines() {
        let k = K64 as u64;
        assert_eq!(chunk(k, 7 * k, 8 * k), (0, 8 * k), "a small section: all of it");
        assert_eq!(chunk(CHUNK + k, CHUNK + 2 * k, 1 << 32), (CHUNK, 2 * CHUNK));
        assert_eq!(chunk(CHUNK - k, CHUNK + k, 1 << 32), (0, 2 * CHUNK), "across a line: both chunks");
        assert_eq!(chunk(3 * CHUNK, 3 * CHUNK + k, 3 * CHUNK + 2 * k), (3 * CHUNK, 3 * CHUNK + 2 * k), "the section's end");
    }

    /// The self-test on the software adapter: a part of a view of a
    /// committed section opens and the GPU sees the other view's bytes.
    #[test]
    fn warp_self_test_opens_part_of_a_view_of_a_committed_section() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        if device.cast::<ID3D12Device13>().is_err() {
            return;
        }
        let (ok, lines) = self_test(&device);
        for line in &lines {
            eprintln!("in place views self-test: {line}");
        }
        assert!(ok, "{}", lines.join("\n"));
    }

    /// A run of a committed section, mapped as `xmem` maps physical pages
    /// (views of consecutive pages in turn), is placed through our view of
    /// the whole section: the GPU reads the title's bytes at the buffer's
    /// offset and its writes show in the title's views; a second buffer in
    /// the same chunk finds the region; the section's going forgets it.
    #[test]
    fn warp_a_run_of_a_committed_section_is_used_in_place_through_our_view() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        if device.cast::<ID3D12Device13>().is_err() {
            return;
        }
        const K: usize = 64 << 10;
        // SAFETY (the whole test): the section, placeholder and views made
        // here.
        unsafe {
            let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
            let section = mem::CreateFileMappingW(
                windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                std::ptr::null(),
                mem::PAGE_READWRITE | mem::SEC_COMMIT,
                0,
                8 * K as u32,
                std::ptr::null(),
            );
            assert!(!section.is_null());
            crate::inplace::title_memory_section(section as usize, 8 * K as u64, true);
            let hole = mem::VirtualAlloc2(process, std::ptr::null(), 8 * K, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0)
                .cast::<u8>();
            assert!(!hole.is_null());
            // Two views, pages 0..3 and 3..8 of the section, in turn.
            mem::VirtualFree(hole.cast(), 3 * K, mem::MEM_RELEASE | mem::MEM_PRESERVE_PLACEHOLDER);
            let mut views = Vec::new();
            for (page, n) in [(0usize, 3usize), (3, 5)] {
                let view = mem::MapViewOfFile3(section, process, hole.add(page * K).cast(), (page * K) as u64, n * K, mem::MEM_REPLACE_PLACEHOLDER, mem::PAGE_READWRITE, std::ptr::null_mut(), 0);
                assert!(!view.Value.is_null(), "{}", std::io::Error::last_os_error());
                crate::inplace::title_memory_view(view.Value as usize, n * K, section as usize, (page * K) as u64);
                views.push(view);
            }
            let base = hole as u64;
            let (start, len) = (base + K as u64 + 0x40, 5 * K as u64);
            // Bytes before the region opens: the GPU's look finds them.
            fill(start as *mut u8, len as usize, 3);
            let regions = REGIONS.lock().unwrap().len();
            let placed = place_in(&device, start, len).unwrap_or_else(|e| panic!("not placed: {e:?}"));
            assert_eq!(placed.bias, 0x40);
            assert_eq!(REGIONS.lock().unwrap().len(), regions + 1, "one region opened");
            let mut rig = Rig::new(&device).unwrap();
            for (i, b) in std::slice::from_raw_parts_mut(start as *mut u8, len as usize).iter_mut().enumerate() {
                *b = (i * 7 + 3) as u8;
            }
            let got = rig.fetch(&placed.buffer, placed.bias, len as usize).unwrap();
            assert!(got == std::slice::from_raw_parts(start as *const u8, len as usize), "the GPU reads the title's bytes, across both views");
            rig.store(&placed.buffer, placed.bias + 3 * K as u64, &[0x5a; 256]).unwrap();
            assert!(std::slice::from_raw_parts((start + 3 * K as u64) as *const u8, 256).iter().all(|&b| b == 0x5a), "the GPU's write shows in the title's view");
            // Another buffer in the same chunk: the same region.
            let second = place_in(&device, base + 6 * K as u64, 100).unwrap_or_else(|e| panic!("not placed: {e:?}"));
            assert_eq!(REGIONS.lock().unwrap().len(), regions + 1, "one region for the chunk");
            assert_eq!(second.bias, 0);
            drop((placed, second));
            // The title's views may change under the heap: it is on ours.
            for view in views {
                assert!(mem::UnmapViewOfFile2(process, view, mem::MEM_PRESERVE_PLACEHOLDER) != 0, "the title's own view can be unmapped");
            }
            crate::inplace::views_gone(base as usize, 8 * K);
            assert!(matches!(place_in(&device, start, len), Err((NOT_ONE_RUN, _))), "nothing shown there any more");
            // The section goes: its region is forgotten, our view stays.
            crate::inplace::title_memory_section_gone(section as usize);
            assert_eq!(REGIONS.lock().unwrap().iter().filter(|r| r.section == section as usize).count(), 0);
            assert!(!HELD.lock().unwrap().contains(&(section as usize)));
            mem::VirtualFree(hole.cast(), 0, mem::MEM_RELEASE);
            mem::VirtualFree(hole.add(3 * K).cast(), 0, mem::MEM_RELEASE);
            windows_sys::Win32::Foundation::CloseHandle(section);
        }
    }

    /// Feasibility of a stitched view (zero copy for title windows whose
    /// pages are not one run of a section, `NOT_ONE_RUN`: 470 windows in
    /// run1, 2026-11-28): pages of TWO sections, out of order, mapped one
    /// after the other into one placeholder of ours, open as ONE heap
    /// (`OpenExistingHeapFromAddress1` over the whole stitched range). The
    /// GPU must read each section's bytes in the stitched order and its
    /// writes must show in the right section, seen through another view.
    /// vkd3d-proton falls back to memory of its own when an import fails
    /// (module notes): then the GPU reads zeros and the test fails.
    #[test]
    fn warp_a_stitched_view_of_two_sections_opens_as_one_heap() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp_or_card() else {
            eprintln!("stitched view: no device; skipped");
            return;
        };
        if device.cast::<ID3D12Device13>().is_err() {
            eprintln!("stitched view: no ID3D12Device13; skipped");
            return;
        }
        const K: usize = 64 << 10;
        const PAGES: usize = 4;
        // The stitched order: (section, page of it).
        const ORDER: [(usize, usize); PAGES] = [(0, 3), (1, 0), (0, 1), (1, 2)];
        // SAFETY (the whole test): the sections, placeholder and views made
        // here, all of PAGES * K bytes or one page.
        unsafe {
            let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
            let sections: Vec<_> = (0..2)
                .map(|_| {
                    let s = mem::CreateFileMappingW(
                        windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                        std::ptr::null(),
                        mem::PAGE_READWRITE | mem::SEC_COMMIT,
                        0,
                        (PAGES * K) as u32,
                        std::ptr::null(),
                    );
                    assert!(!s.is_null(), "{}", std::io::Error::last_os_error());
                    s
                })
                .collect();
            // The title's side: a whole view of each section, with a pattern
            // that names section and offset.
            let whole: Vec<*mut u8> = sections
                .iter()
                .map(|&s| {
                    let v = mem::MapViewOfFile(s, mem::FILE_MAP_WRITE, 0, 0, PAGES * K).Value.cast::<u8>();
                    assert!(!v.is_null(), "{}", std::io::Error::last_os_error());
                    v
                })
                .collect();
            let byte = |section: usize, offset: usize| (offset * 13 + section * 101 + 7) as u8;
            for (s, &v) in whole.iter().enumerate() {
                for i in 0..PAGES * K {
                    *v.add(i) = byte(s, i);
                }
            }
            // Ours: one placeholder, split into pages, each replaced by a
            // view of the page ORDER names.
            let hole = mem::VirtualAlloc2(process, std::ptr::null(), PAGES * K, mem::MEM_RESERVE | mem::MEM_RESERVE_PLACEHOLDER, mem::PAGE_NOACCESS, std::ptr::null_mut(), 0)
                .cast::<u8>();
            assert!(!hole.is_null(), "{}", std::io::Error::last_os_error());
            for page in 0..PAGES - 1 {
                assert!(mem::VirtualFree(hole.add(page * K).cast(), K, mem::MEM_RELEASE | mem::MEM_PRESERVE_PLACEHOLDER) != 0, "split: {}", std::io::Error::last_os_error());
            }
            let mut stitched = Vec::new();
            for (page, &(s, from)) in ORDER.iter().enumerate() {
                let view = mem::MapViewOfFile3(sections[s], process, hole.add(page * K).cast(), (from * K) as u64, K, mem::MEM_REPLACE_PLACEHOLDER, mem::PAGE_READWRITE, std::ptr::null_mut(), 0);
                assert!(view.Value == hole.add(page * K).cast(), "page {page}: {}", std::io::Error::last_os_error());
                stitched.push(view);
            }
            let expected: Vec<u8> = ORDER.iter().flat_map(|&(s, from)| (0..K).map(move |i| byte(s, from * K + i))).collect();
            assert!(std::slice::from_raw_parts(hole, PAGES * K) == &expected[..], "the CPU sees the stitched order");
            // One heap over the whole stitched range, one buffer in it.
            let heap = open(&device, crate::inplace::From::Part(hole as usize, PAGES * K)).unwrap_or_else(|e| panic!("the stitched range was refused as a heap: {e}"));
            let buffer = crate::inplace::place(&device, &heap, 0, (PAGES * K) as u64).unwrap_or_else(|e| panic!("no buffer in the stitched heap: {e}"));
            let mut rig = Rig::new(&device).unwrap();
            let got = rig.fetch(&buffer, 0, PAGES * K).unwrap();
            let wrong = got.iter().zip(&expected).position(|(a, b)| a != b);
            assert!(wrong.is_none(), "the GPU reads other bytes than the sections' from byte {wrong:?} (zeros: the import fell back to memory of the host's)");
            // A GPU write in stitched page 1 (section 1, page 0) shows in that
            // section's own view, and only there.
            rig.store(&buffer, K as u64 + 0x100, &[0xa5; 256]).unwrap();
            assert!(std::slice::from_raw_parts(whole[1].add(0x100), 256).iter().all(|&b| b == 0xa5), "the GPU's write shows in section 1 page 0");
            assert!((0..256).all(|i| *whole[0].add(0x100 + i) == byte(0, 0x100 + i)), "section 0 is untouched");
            // A CPU write through the title's view of section 0 page 1 is what
            // the GPU reads at stitched page 2.
            fill(whole[0].add(K), 512, 0x3c);
            let again = rig.fetch(&buffer, 2 * K as u64, 512).unwrap();
            assert!(again == std::slice::from_raw_parts(whole[0].add(K), 512), "the GPU reads the title's later write");
            eprintln!("stitched view: {PAGES} pages of 2 sections, out of order, read and written in place by the GPU");
            drop((buffer, heap));
            for view in stitched {
                mem::UnmapViewOfFile2(process, view, 0);
            }
            for (&v, &s) in whole.iter().zip(&sections) {
                mem::UnmapViewOfFile(mem::MEMORY_MAPPED_VIEW_ADDRESS { Value: v.cast() });
                windows_sys::Win32::Foundation::CloseHandle(s);
            }
        }
    }
}
