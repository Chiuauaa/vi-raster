//! `VICTORY_SKIP_WC_BACK=1` (off by default), an experiment: what shaders
//! wrote to a card copy of title memory the title reserved write-combining
//! is not fetched back into title memory. The title's CPU hardly reads
//! such memory (a census found 97 of 100 MB a frame fetched back from it),
//! so the fetch is skipped. Expect artifacts where the title's CPU writes
//! part of a piece the card wrote: the next upload sends the stale bytes
//! there. Only a declared range wholly inside one write-combining
//! reservation is skipped; any other range is fetched as before.
//!
//! Measured by M1LK (RTX 4060 Laptop 8 GB, Windows, its test 5): the
//! copy-back went from 170 to 28 ms a frame, the median from 2.8 to 3.6 fps.
//! Not measured under Wine/vkd3d-proton.
//!
//! Ported from 3cvil/M1LK `crates/victory-gpu/src/wc_back.rs` (e2825136),
//! itself from martindevbr/VItoria-Spark; its `VICTORY_SKIP_WC_COMPARE`
//! (which skips the card's compare too) is not ported: a device removal was
//! reported with it.
//!
//! `VICTORY_SKIP_WC_BACK=2` (also off by default) goes further, as
//! itzwayago/VIctory-Tux's `VICTORY_WC_NO_BACK=1` does: a card copy of at
//! least `VICTORY_SKIP_WC_BACK_MIN_KB` (1024 unless set; 64 in VIctory-Tux's
//! launcher) lying wholly in write-combining memory keeps what shaders write
//! without the snapshot, the card's hash and compare, or the fetch: nothing
//! is deferred for it at all (`Shadow::gpu_writes`). Smaller copies and the
//! rest are as with `1`. Measured by VIctory-Tux (RTX 2060 SUPER 8 GB,
//! i5-11400F, Proton + vkd3d-proton, with its async texture read-backs and
//! other changes): copy-back 24.7 -> 6.1-12.3 ms a frame, no device lost in
//! its runs. Not measured on this tree; same caveat as `1`, and the card's
//! compare is skipped as in M1LK's `VICTORY_SKIP_WC_COMPARE` (see above).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// A reservation of `XMemVirtualAlloc`, as the title asked for it.
struct Reservation {
    len: usize,
    protect: u32,
}

static RESERVATIONS: Mutex<BTreeMap<usize, Reservation>> = Mutex::new(BTreeMap::new());

/// Pieces left out: count and bytes.
static SKIPPED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// The console's write-combining protection bit.
const WRITE_COMBINE: u32 = 0x400;

/// `VICTORY_SKIP_WC_BACK`: 0 off, 1 the fetch skipped, 2 also nothing
/// deferred for large copies ([`skip_whole`]).
fn mode() -> u8 {
    #[cfg(feature = "diagnostics")]
    {
        let live = LIVE_MODE.load(Ordering::Relaxed);
        if live != NOT_SET {
            return live;
        }
    }
    started_mode()
}

/// [`mode`] as the run began.
fn started_mode() -> u8 {
    static MODE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| parse_mode(std::env::var("VICTORY_SKIP_WC_BACK").ok().as_deref()))
}

/// The mode the control file set while the title runs (`crate::live`), or
/// [`NOT_SET`].
#[cfg(feature = "diagnostics")]
static LIVE_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(NOT_SET);
#[cfg(feature = "diagnostics")]
const NOT_SET: u8 = u8::MAX;

/// Switches between `0` and `1` while the title runs (`crate::live`, with
/// no flight in the air): the old mode and the new. `2` is not switched
/// either way: whether a copy keeps its writes is asked once per copy and
/// kept (`Shadow::gpu_writes`). Turning `1` off fetches what shaders write
/// from then on; what was left on the card before stays stale in title
/// memory until shaders write it again. The reservations are known because
/// [`title_memory_reserved`] keeps them whenever the control file is armed.
#[cfg(feature = "diagnostics")]
pub(crate) fn switch_live(value: &str) -> Result<(u8, u8), String> {
    let was = mode();
    let will = match value.trim() {
        "0" => 0,
        "1" => 1,
        other => return Err(format!("{other:?}: only 0 and 1 switch while the title runs")),
    };
    if was == 2 {
        return Err("the run began with 2, which is not switched".to_owned());
    }
    LIVE_MODE.store(will, Ordering::Relaxed);
    Ok((was, will))
}

/// [`mode`] of the switch's value: `1` and `2`, anything else off.
fn parse_mode(value: Option<&str>) -> u8 {
    match value.map(str::trim) {
        Some("1") => 1,
        Some("2") => 2,
        _ => 0,
    }
}

/// The smallest copy [`skip_whole`] leaves alone, in bytes
/// (`VICTORY_SKIP_WC_BACK_MIN_KB`, 1024 KiB unless set).
fn whole_min() -> usize {
    static MIN: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MIN.get_or_init(|| {
        std::env::var("VICTORY_SKIP_WC_BACK_MIN_KB")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(1024)
            .saturating_mul(1024)
    })
}

/// With `VICTORY_SKIP_WC_BACK=2`: whether shader writes into the card copy of
/// `[at, at + len)` are left on the card with nothing deferred (no snapshot,
/// compare or fetch): a copy of [`whole_min`] bytes or more wholly inside one
/// write-combining reservation. Asked once per copy (`Shadow::gpu_writes`
/// keeps the answer).
pub(crate) fn skip_whole(at: usize, len: usize) -> bool {
    if mode() != 2 || len < whole_min() {
        return false;
    }
    let Some(end) = at.checked_add(len) else {
        return false;
    };
    let whole = all_wc_in(&RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner()), &[(at, end)]);
    if whole {
        let n = WHOLE[0].fetch_add(1, Ordering::Relaxed) + 1;
        let b = WHOLE[1].fetch_add(len as u64, Ordering::Relaxed) + len as u64;
        if n.is_power_of_two() {
            tracing::info!(
                "VICTORY_SKIP_WC_BACK=2: {n} card copies ({} MB) of write-combining memory keep what shaders write, nothing compared",
                b >> 20
            );
        }
    }
    whole
}

/// Copies [`skip_whole`] said yes to: count and bytes.
static WHOLE: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

fn on() -> bool {
    static SAID: std::sync::Once = std::sync::Once::new();
    let on = mode() != 0;
    if on {
        SAID.call_once(|| {
            tracing::warn!(
                "VICTORY_SKIP_WC_BACK=1: shader writes to write-combining title memory are NOT copied back (experiment)"
            );
        });
    }
    on
}

/// Whether the reservations are kept: with the switch on, or with the
/// control file armed (it may turn the switch on later).
fn keeps_reservations() -> bool {
    #[cfg(feature = "diagnostics")]
    if crate::live::armed() {
        return true;
    }
    on()
}

/// The runtime reserved `[at, at + len)` for the title (`XMemVirtualAlloc`
/// at an address of its choice), with the title's own `protect` (before
/// the runtime cleans it of console bits). Kept only with the experiment on
/// or the control file armed ([`keeps_reservations`]).
pub fn title_memory_reserved(at: usize, len: usize, protect: u32) {
    if !keeps_reservations() || at == 0 || len == 0 {
        return;
    }
    RESERVATIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(at, Reservation { len, protect });
}

/// Every declared title range must lie wholly inside a single write-combining
/// reservation.
fn all_wc_in(reservations: &BTreeMap<usize, Reservation>, ranges: &[(usize, usize)]) -> bool {
    !ranges.is_empty()
        && ranges.iter().all(|&(from, to)| {
            // Seeking from the exclusive end also detects a new reservation
            // beginning inside the range. An allocation ending at `to` fits.
            from < to
                && reservations
                    .range(..to)
                    .next_back()
                    .is_some_and(|(&base, r)| {
                        base <= from
                            && r.protect & WRITE_COMBINE != 0
                            && base.checked_add(r.len).is_some_and(|end| to <= end)
                    })
        })
}

/// Whether the piece of `bytes` bytes of a copy whose declared range is
/// `declared` is left on the card. A mixed declaration keeps every piece, so
/// the normal read-back covers it in full.
pub(crate) fn skip_back(declared: (usize, usize), bytes: u64) -> bool {
    if !on() {
        return false;
    }
    let wc = all_wc_in(
        &RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner()),
        &[declared],
    );
    if wc {
        let n = SKIPPED[0].fetch_add(1, Ordering::Relaxed) + 1;
        let b = SKIPPED[1].fetch_add(bytes, Ordering::Relaxed) + bytes;
        if n.is_power_of_two() {
            tracing::info!(
                "VICTORY_SKIP_WC_BACK: {n} pieces ({} MB) of write-combining memory left on the card so far",
                b >> 20
            );
        }
    }
    wc
}

#[cfg(test)]
mod tests {
    use super::{Reservation, all_wc_in};
    use std::collections::BTreeMap;

    fn map(items: &[(usize, usize, u32)]) -> BTreeMap<usize, Reservation> {
        items
            .iter()
            .map(|&(at, len, protect)| (at, Reservation { len, protect }))
            .collect()
    }

    #[test]
    fn a_range_inside_one_write_combining_reservation_counts() {
        let m = map(&[(0x1000, 0x1000, 0x400 | 4)]);
        assert!(all_wc_in(&m, &[(0x1000, 0x2000)]));
        assert!(all_wc_in(&m, &[(0x1800, 0x1900)]));
    }

    #[test]
    fn the_switch_has_two_modes() {
        assert_eq!(super::parse_mode(None), 0);
        assert_eq!(super::parse_mode(Some("0")), 0);
        assert_eq!(super::parse_mode(Some("1")), 1);
        assert_eq!(super::parse_mode(Some(" 2 ")), 2);
        assert_eq!(super::parse_mode(Some("3")), 0);
    }

    #[test]
    fn mixed_or_spanning_ranges_do_not() {
        let m = map(&[(0x1000, 0x1000, 0x400 | 4), (0x2000, 0x1000, 4)]);
        assert!(!all_wc_in(&m, &[(0x1800, 0x2800)]));
        assert!(!all_wc_in(&m, &[(0x2000, 0x2800)]));
        assert!(!all_wc_in(&m, &[]));
        assert!(!all_wc_in(&m, &[(0x500, 0x1800)]));
    }
}
