//! Diagnostics: the card's time by kind of work, by its own timestamps
//! (`VICTORY_PASS_SPANS=1`, which also turns on `VICTORY_CARD_SPANS`: the
//! busy time of the submissions is what the kinds are shares of).
//!
//! `spans` stamps whole submissions. Here the places that record one kind
//! of our work in a list put a timestamp before it and one behind it, and
//! resolve the pair into memory the PC reads, in the same list: nothing
//! waits for the card, and the stamps are read when a ring of slots has been
//! round, or for the frame-rate line, whichever slots the card has written
//! by then.
//!
//! # What the numbers mean
//!
//! A timestamp of the card is not a point of a serial timeline. D3D12 writes
//! it when the work recorded before it has finished, so each stamp is also
//! a wait for everything ahead of it on its queue: with the meter on, work
//! that would have overlapped a span's does not, and the sums are a little
//! higher than the same frame without it. What a span says is the time from
//! "everything recorded before was done" to "its own commands were done": its
//! work, and what the card waited for before and during it (barriers inside
//! it, work of other queues sharing the card). It is not a count of cycles
//! the kind's shaders ran.
//!
//! # Overlap
//!
//! Spans of one kind that nest (a pass that records its parts in spans of
//! their own) or run side by side on the card are not counted twice: the
//! spans a reading collects are put in order of their start, and each span
//! adds only the part after the latest end seen of its kind (`Run::add`, as
//! `spans::Sums::add` does for submissions). Its span still counts in the
//! number of spans. The same is done over all kinds together, and `Other` is
//! the busy time of the submissions less that union, so that two kinds that
//! overlap each other take their common time from `Other` once. The kinds'
//! own sums may then add up to more than the union.
//!
//! # Copy queues
//!
//! A list of a copy queue is stamped only if the device says
//! `CopyQueueTimestampQueriesSupported`; its spans are in the copy queue's
//! own clock and are summed apart, and are no part of the busy time of the
//! drawing queue. If it does not, the lists that were to be stamped are
//! counted as untimed, and nothing else is said of them.

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// What a span of ours is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    /// The mesh fallback's plan pass and compute pass (not its draws).
    MeshFallback,
    /// The hash and compare passes over copies in the card's memory.
    CardCompare,
    /// The ambient stand-in and its occlusion and smoothing passes.
    Ambient,
    /// Our uploads of title buffers and textures, and our copies back.
    Copies,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::MeshFallback, Kind::CardCompare, Kind::Ambient, Kind::Copies];

    fn name(self) -> &'static str {
        match self {
            Kind::MeshFallback => "MeshFallback",
            Kind::CardCompare => "CardCompare",
            Kind::Ambient => "Ambient",
            Kind::Copies => "Copies",
        }
    }

    fn of(code: u8) -> Option<Kind> {
        Kind::ALL.get(usize::from(code).checked_sub(1)?).copied()
    }
}

/// Whether the switch's value asks for the meter.
fn asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// Whether the meter is on (`VICTORY_PASS_SPANS=1`), asked once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| asked(std::env::var_os("VICTORY_PASS_SPANS").as_deref()))
}

/// Of one kind (or of all): spans, the ticks they add up to, and where the
/// last one ended.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Run {
    pub(crate) count: u64,
    pub(crate) ticks: u64,
    last: u64,
}

impl Run {
    /// A span from `start` to `end` (ticks), after those of earlier starts.
    /// What lies before the last end is already counted. False, and nothing
    /// added, for stamps the card did not write (0) or in the wrong order.
    fn add(&mut self, start: u64, end: u64) -> bool {
        if start == 0 || end < start {
            return false;
        }
        self.count += 1;
        self.ticks += end.saturating_sub(start.max(self.last));
        self.last = self.last.max(end);
        true
    }

    /// What was added since the last take; the last end is kept.
    fn take(&mut self) -> Run {
        std::mem::replace(self, Run { last: self.last, ..Run::default() })
    }
}

/// What the stamps read so far add up to, per kind and over all.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Tally {
    pub(crate) kinds: [Run; 4],
    pub(crate) all: Run,
    /// Spans whose stamps were unusable.
    pub(crate) bad: u64,
}

impl Tally {
    /// The spans of one reading, in any order.
    pub(crate) fn add_all(&mut self, spans: &mut [(Kind, u64, u64)]) {
        spans.sort_by_key(|&(_, start, end)| (start, end));
        for &(kind, start, end) in spans.iter() {
            if self.kinds[kind as usize].add(start, end) {
                self.all.add(start, end);
            } else {
                self.bad += 1;
            }
        }
    }

    fn take(&mut self) -> Tally {
        let bad = std::mem::take(&mut self.bad);
        Tally { kinds: self.kinds.each_mut().map(Run::take), all: self.all.take(), bad }
    }
}

/// The busy ticks of the submissions that no span accounts for: the title's
/// own rendering, and what was not stamped.
pub(crate) fn other_ticks(busy: u64, all: &Run) -> u64 {
    busy.saturating_sub(all.ticks)
}

/// Spans each side keeps stamps of before they are used again.
const SLOTS: usize = 4096;

/// The stamps of one clock (one kind of queue): a ring of slots, two
/// stamps each, resolved into a read-back buffer.
struct Domain {
    _heap: ID3D12QueryHeap,
    _back: ID3D12Resource,
    heap: ID3D12QueryHeap,
    back: ID3D12Resource,
    /// The mapped words, two a slot.
    data: usize,
    ticks_per_ms: f64,
    /// Spans begun; a slot is the count modulo `SLOTS`.
    next: AtomicU64,
    /// What each slot holds: 0 nothing, else the kind's number plus one.
    kinds: Vec<AtomicU8>,
    tally: Mutex<Tally>,
    /// Spans whose slot was taken again before it was read.
    lost: AtomicU64,
}

// SAFETY: free-threaded objects and a mapping read at whole words.
unsafe impl Send for Domain {}
// SAFETY: as above; the rest is atomics and a lock.
unsafe impl Sync for Domain {}

/// The slot of the `n`th span begun.
fn slot_of(n: u64) -> usize {
    (n % SLOTS as u64) as usize
}

impl Domain {
    fn new(device: &ID3D12Device, heap_type: D3D12_QUERY_HEAP_TYPE, frequency: u64) -> windows::core::Result<Domain> {
        let size = 16 * SLOTS as u64;
        // SAFETY: plain object creation; a fresh mapping of that size.
        unsafe {
            let mut heap: Option<ID3D12QueryHeap> = None;
            device.CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC { Type: heap_type, Count: 2 * SLOTS as u32, NodeMask: 0 },
                &mut heap,
            )?;
            let heap = heap.ok_or_else(windows::core::Error::empty)?;
            let mut back: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: size,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut back,
            )?;
            let back = back.ok_or_else(windows::core::Error::empty)?;
            let mut data = std::ptr::null_mut();
            back.Map(0, None, Some(&mut data))?;
            std::ptr::write_bytes(data.cast::<u8>(), 0, size as usize);
            Ok(Domain {
                _heap: heap.clone(),
                _back: back.clone(),
                heap,
                back,
                data: data as usize,
                ticks_per_ms: frequency as f64 / 1000.0,
                next: AtomicU64::new(0),
                kinds: (0..SLOTS).map(|_| AtomicU8::new(0)).collect(),
                tally: Mutex::new(Tally::default()),
                lost: AtomicU64::new(0),
            })
        }
    }

    /// The two words of a slot.
    fn words(&self, slot: usize) -> *mut u64 {
        // SAFETY: inside the mapping, which holds two words a slot.
        unsafe { (self.data as *mut u64).add(2 * slot) }
    }

    /// The stamps of a slot as the card has written them so far.
    fn read(&self, slot: usize) -> (u64, u64) {
        let at = self.words(slot);
        // SAFETY: inside the mapping; written by the card at whole words.
        unsafe { (at.read_volatile(), at.add(1).read_volatile()) }
    }

    fn clear(&self, slot: usize) {
        let at = self.words(slot);
        // SAFETY: as above.
        unsafe {
            at.write_volatile(0);
            at.add(1).write_volatile(0);
        }
    }

    /// A stamp before the work, in `list`. Its slot, or none if the ring is
    /// being run over (the stamps of the span that held it are lost).
    fn begin(&self, list: &ID3D12GraphicsCommandList, kind: Kind) -> u32 {
        let n = self.next.fetch_add(1, Relaxed);
        let slot = slot_of(n);
        // The words first: what the card wrote for the span before is read
        // by now, or is given up.
        self.clear(slot);
        if self.kinds[slot].swap(kind as u8 + 1, Relaxed) != 0 {
            self.lost.fetch_add(1, Relaxed);
        }
        // SAFETY: an open list; the slot's two queries are this span's.
        unsafe { list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * slot as u32) };
        // Every so many spans the stamps the card has written are read, so
        // that the ring is clear when it comes round (a lock another thread
        // holds means it is being read).
        if slot % (SLOTS / 4) == SLOTS / 4 - 1
            && let Ok(mut tally) = self.tally.try_lock()
        {
            self.harvest(&mut tally);
        }
        slot as u32 + 1
    }

    /// The stamp behind the work, and the pair into memory the PC reads.
    fn end(&self, list: &ID3D12GraphicsCommandList, slot: u32) {
        let slot = slot - 1;
        // SAFETY: an open list of the queue the heap serves; the buffer is
        // ours, in the state a read-back buffer is.
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * slot + 1);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * slot, 2, &self.back, 16 * u64::from(slot));
        }
    }

    /// Every slot the card has written both stamps of goes to the tally, and
    /// is free. The rest stay: the card has not run their list yet.
    fn harvest(&self, tally: &mut Tally) {
        let mut done = Vec::new();
        for slot in 0..SLOTS {
            let code = self.kinds[slot].load(Relaxed);
            let Some(kind) = Kind::of(code) else {
                continue;
            };
            let (start, end) = self.read(slot);
            if (start == 0 || end == 0) || self.kinds[slot].compare_exchange(code, 0, Relaxed, Relaxed).is_err() {
                continue;
            }
            self.clear(slot);
            done.push((kind, start, end));
        }
        tally.add_all(&mut done);
    }

    /// What was read since the last take, after reading what is there now.
    fn take(&self) -> (Tally, u64) {
        let mut tally = self.tally.lock().unwrap_or_else(|e| e.into_inner());
        self.harvest(&mut tally);
        (tally.take(), self.lost.swap(0, Relaxed))
    }
}

/// A span begun: where its stamps are. Given to [`Meter::end`] (or
/// [`end`]) with the list it began in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    /// 0 none (the meter is off, or the list is untimed), 1 the drawing
    /// queue's clock, 2 the copy queue's.
    side: u8,
    slot: u32,
}

impl Span {
    pub(crate) const NONE: Span = Span { side: 0, slot: 0 };
}

/// What a take of the meter gives.
pub(crate) struct Taken {
    pub(crate) direct: Tally,
    pub(crate) copy: Tally,
    /// Lists of a copy queue that could not be stamped, by kind.
    pub(crate) untimed: [u64; 4],
    /// Spans whose stamps were lost to a ring run over.
    pub(crate) lost: u64,
}

/// The stamps of a device: the drawing queue's and, if the device can, a
/// copy queue's.
pub(crate) struct Meter {
    direct: Domain,
    copy: Option<Domain>,
    untimed: [AtomicU64; 4],
}

impl Meter {
    /// For lists of `device`'s drawing queue, whose clock runs at
    /// `frequency` ticks a second.
    pub(crate) fn new(device: &ID3D12Device, frequency: u64) -> windows::core::Result<Meter> {
        let direct = Domain::new(device, D3D12_QUERY_HEAP_TYPE_TIMESTAMP, frequency)?;
        let copy = copy_queue_stamps(device)
            .then(|| Domain::new(device, D3D12_QUERY_HEAP_TYPE_COPY_QUEUE_TIMESTAMP, copy_frequency(device)?))
            .and_then(|made| {
                made.inspect_err(|e| tracing::warn!(error = %e, "no stamps for the copy queue's lists")).ok()
            });
        Ok(Meter { direct, copy, untimed: [const { AtomicU64::new(0) }; 4] })
    }

    /// Whether lists of a copy queue are stamped.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn copy_timed(&self) -> bool {
        self.copy.is_some()
    }

    /// A span of `kind` begins in `list`, a list of the drawing queue.
    pub(crate) fn begin(&self, list: &ID3D12GraphicsCommandList, kind: Kind) -> Span {
        Span { side: 1, slot: self.direct.begin(list, kind) }
    }

    /// A span of `kind` begins in `list`, a list of a copy queue: untimed,
    /// and counted so, if the device does not stamp them.
    pub(crate) fn begin_copy(&self, list: &ID3D12GraphicsCommandList, kind: Kind) -> Span {
        match &self.copy {
            Some(copy) => Span { side: 2, slot: copy.begin(list, kind) },
            None => {
                self.untimed[kind as usize].fetch_add(1, Relaxed);
                Span::NONE
            }
        }
    }

    /// The span ends, in the list it began in.
    pub(crate) fn end(&self, list: &ID3D12GraphicsCommandList, span: Span) {
        match (span.side, &self.copy) {
            (1, _) => self.direct.end(list, span.slot),
            (2, Some(copy)) => copy.end(list, span.slot),
            _ => {}
        }
    }

    /// What the card has stamped since the last take.
    pub(crate) fn take(&self) -> Taken {
        let (direct, lost) = self.direct.take();
        let (copy, lost_copy) = self.copy.as_ref().map_or((Tally::default(), 0), Domain::take);
        Taken { direct, copy, untimed: self.untimed.each_ref().map(|n| n.swap(0, Relaxed)), lost: lost + lost_copy }
    }

    /// The drawing queue's ticks in a millisecond.
    pub(crate) fn ticks_per_ms(&self) -> f64 {
        self.direct.ticks_per_ms
    }
}

/// Whether the device stamps the lists of copy queues.
///
/// Off unless `VICTORY_PASS_COPY_STAMPS=1`: on a GTX 1070 under Wine with
/// vkd3d-proton (master 71cae09) a copy-queue list with timestamp queries
/// and their resolve never finished (the plain copy did, in the same test:
/// `pass_meter_times_a_copy_queue_list_or_says_untimed`, 2026-11-28), and in
/// a run that would stall the title's copies. Copy spans are then counted
/// as untimed.
pub(crate) fn copy_queue_stamps(device: &ID3D12Device) -> bool {
    if !std::env::var_os("VICTORY_PASS_COPY_STAMPS").is_some_and(|v| v == "1") {
        return false;
    }
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
    // SAFETY: a plain query into a structure of the size said.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS3, (&raw mut options).cast(), size_of_val(&options) as u32)
    };
    asked.is_ok() && options.CopyQueueTimestampQueriesSupported.as_bool()
}

/// The ticks a second of a copy queue, by a queue made to ask.
fn copy_frequency(device: &ID3D12Device) -> windows::core::Result<u64> {
    // SAFETY: plain object creation and a query.
    unsafe {
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_COPY,
            ..Default::default()
        })?;
        queue.GetTimestampFrequency()
    }
}

static METER: OnceLock<Option<Meter>> = OnceLock::new();

/// The host's meter, if it is on and the host has a card.
fn meter() -> Option<&'static Meter> {
    if !on() {
        return None;
    }
    METER
        .get_or_init(|| {
            let host = super::host()?;
            // SAFETY: a plain query.
            let frequency = unsafe { host.queue.GetTimestampFrequency() }.ok()?;
            Meter::new(&host.device, frequency)
                .inspect_err(|e| tracing::warn!(error = %e, "no stamps for kinds of work"))
                .ok()
        })
        .as_ref()
}

/// Whether the host's meter was made (tests: nothing is, with the switch off).
#[cfg(test)]
pub(crate) fn made() -> bool {
    METER.get().is_some_and(Option::is_some)
}

/// A span of `kind` begins in `list`, a list of the host's drawing queue.
/// Nothing, behind one check, if `VICTORY_PASS_SPANS` is not 1.
pub(crate) fn begin(list: &ID3D12GraphicsCommandList, kind: Kind) -> Span {
    meter().map_or(Span::NONE, |m| m.begin(list, kind))
}

/// As [`begin`], in a list of a copy queue.
pub(crate) fn begin_copy(list: &ID3D12GraphicsCommandList, kind: Kind) -> Span {
    meter().map_or(Span::NONE, |m| m.begin_copy(list, kind))
}

/// The span ends, in the list it began in.
pub(crate) fn end(list: &ID3D12GraphicsCommandList, span: Span) {
    if span != Span::NONE
        && let Some(m) = meter()
    {
        m.end(list, span);
    }
}

/// `busy` ticks of the drawing queue's submissions, as `spans` read them,
/// of `frames` frames: the line of what the kinds of work took of them.
pub(crate) fn line(frames: f64, busy: u64) {
    let Some(Some(meter)) = METER.get() else {
        return;
    };
    let taken = meter.take();
    tracing::info!("{}", describe(frames, busy, &taken, meter.ticks_per_ms(), meter.copy.as_ref().map(|c| c.ticks_per_ms)));
}

/// The line: per frame, per kind, the milliseconds on the card, the spans
/// and the share of the busy time; then `Other`.
fn describe(frames: f64, busy: u64, taken: &Taken, ticks_per_ms: f64, copy_ticks_per_ms: Option<f64>) -> String {
    let ms = |ticks: u64| ticks as f64 / ticks_per_ms / frames;
    let share = |ticks: u64| if busy == 0 { 0.0 } else { 100.0 * ticks as f64 / busy as f64 };
    let mut text = String::from("the card's time by kind of work per frame (VICTORY_PASS_SPANS, in its stamps)");
    for kind in Kind::ALL {
        let run = taken.direct.kinds[kind as usize];
        text += &format!(
            "; {} {:.2} ms in {:.1} spans ({:.1}% of busy)",
            kind.name(),
            ms(run.ticks),
            run.count as f64 / frames,
            share(run.ticks)
        );
        let copied = taken.copy.kinds[kind as usize];
        if let (Some(rate), true) = (copy_ticks_per_ms, copied.count > 0) {
            text += &format!(
                " and on the copy queue {:.2} ms in {:.1} spans",
                copied.ticks as f64 / rate / frames,
                copied.count as f64 / frames
            );
        }
        let untimed = taken.untimed[kind as usize];
        if untimed > 0 {
            text += &format!(" and {:.1} lists of the copy queue untimed (it has no timestamps)", untimed as f64 / frames);
        }
    }
    let other = other_ticks(busy, &taken.direct.all);
    text += &format!("; Other {:.2} ms ({:.1}% of busy), busy {:.2} ms", ms(other), share(other), ms(busy));
    if taken.direct.bad + taken.copy.bad + taken.lost > 0 {
        text += &format!(
            "; {:.1} spans a frame had stamps that could not be used and {:.1} lost their slot",
            (taken.direct.bad + taken.copy.bad) as f64 / frames,
            taken.lost as f64 / frames
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_of(spans: &[(u64, u64)]) -> Run {
        let mut run = Run::default();
        for &(start, end) in spans {
            run.add(start, end);
        }
        run
    }

    #[test]
    fn the_switch_is_one_and_nothing_else() {
        use std::ffi::OsStr;
        assert!(asked(Some(OsStr::new("1"))));
        assert!(!asked(Some(OsStr::new("0"))));
        assert!(!asked(Some(OsStr::new(""))));
        assert!(!asked(None));
    }

    #[test]
    fn spans_that_overlap_or_nest_are_counted_once() {
        // Side by side, nested, overlapping at the end, a gap.
        let run = run_of(&[(100, 150), (140, 200), (160, 170), (300, 310)]);
        assert_eq!((run.count, run.ticks, run.last), (4, 110, 310));
        // The same spans given in the other order, by `Tally`, are the same.
        let mut tally = Tally::default();
        tally.add_all(&mut [
            (Kind::Ambient, 300, 310),
            (Kind::Ambient, 160, 170),
            (Kind::Ambient, 140, 200),
            (Kind::Ambient, 100, 150),
        ]);
        assert_eq!(tally.kinds[Kind::Ambient as usize], run);
        assert_eq!(tally.all, run);
    }

    #[test]
    fn stamps_the_card_did_not_write_count_for_nothing() {
        let mut tally = Tally::default();
        tally.add_all(&mut [
            (Kind::Copies, 0, 0),
            (Kind::Copies, 0, 50),
            (Kind::Copies, 90, 80),
            (Kind::Copies, 10, 30),
        ]);
        assert_eq!(tally.bad, 3);
        assert_eq!((tally.kinds[Kind::Copies as usize].count, tally.kinds[Kind::Copies as usize].ticks), (1, 20));
        assert_eq!((tally.all.count, tally.all.ticks), (1, 20));
        // A start before the stamps' counter wrapped round the end is not a span.
        let mut wrapped = Run::default();
        assert!(!wrapped.add(u64::MAX - 5, 3));
        assert_eq!(wrapped, Run::default());
    }

    #[test]
    fn kinds_do_not_take_each_others_time_but_other_takes_the_union() {
        let mut tally = Tally::default();
        tally.add_all(&mut [
            (Kind::MeshFallback, 100, 200),
            (Kind::CardCompare, 150, 250),
            (Kind::Copies, 400, 420),
        ]);
        assert_eq!(tally.kinds[Kind::MeshFallback as usize].ticks, 100);
        assert_eq!(tally.kinds[Kind::CardCompare as usize].ticks, 100);
        // The union is 100..250 and 400..420: 170 of 1000 busy.
        assert_eq!(tally.all.ticks, 170);
        assert_eq!(other_ticks(1000, &tally.all), 830);
        // Spans that add up to more than the busy time leave nothing, not a wrap.
        assert_eq!(other_ticks(100, &tally.all), 0);
        assert_eq!(other_ticks(0, &Run::default()), 0);
    }

    #[test]
    fn a_take_keeps_where_the_last_span_ended() {
        let mut tally = Tally::default();
        tally.add_all(&mut [(Kind::Ambient, 100, 200)]);
        let first = tally.take();
        assert_eq!(first.kinds[Kind::Ambient as usize].ticks, 100);
        // The next reading's span began inside the last one's end.
        tally.add_all(&mut [(Kind::Ambient, 150, 230)]);
        let second = tally.take();
        assert_eq!((second.kinds[Kind::Ambient as usize].count, second.kinds[Kind::Ambient as usize].ticks), (1, 30));
        assert_eq!(tally.take(), Tally { kinds: [Run { last: 230, ..Run::default() }; 4], all: Run { last: 230, ..Run::default() }, bad: 0 }
            .tap_kinds(Kind::Ambient));
    }

    impl Tally {
        /// For the test above: only the kind that was used keeps a last end.
        fn tap_kinds(mut self, used: Kind) -> Tally {
            for kind in Kind::ALL {
                if kind != used {
                    self.kinds[kind as usize] = Run::default();
                }
            }
            self
        }
    }

    #[test]
    fn the_ring_comes_round() {
        assert_eq!(slot_of(0), 0);
        assert_eq!(slot_of(SLOTS as u64 - 1), SLOTS - 1);
        assert_eq!(slot_of(SLOTS as u64), 0);
        assert_eq!(slot_of(3 * SLOTS as u64 + 7), 7);
        assert_eq!(Kind::of(0), None);
        assert_eq!(Kind::of(Kind::Copies as u8 + 1), Some(Kind::Copies));
        assert_eq!(Kind::of(5), None);
    }

    #[test]
    fn the_line_says_each_kind_and_other() {
        let mut direct = Tally::default();
        direct.add_all(&mut [(Kind::Ambient, 1_000, 11_000), (Kind::Copies, 20_000, 22_000)]);
        let mut taken = Taken { direct, copy: Tally::default(), untimed: [0, 0, 0, 6], lost: 0 };
        // 10,000 ticks a millisecond, two frames, 40,000 busy.
        let text = describe(2.0, 40_000, &taken, 10_000.0, None);
        assert!(text.contains("Ambient 0.50 ms in 0.5 spans (25.0% of busy)"), "{text}");
        assert!(text.contains("Copies 0.10 ms in 0.5 spans (5.0% of busy) and 3.0 lists of the copy queue untimed"), "{text}");
        assert!(text.contains("MeshFallback 0.00 ms in 0.0 spans (0.0% of busy)"), "{text}");
        assert!(text.contains("Other 1.40 ms (70.0% of busy), busy 2.00 ms"), "{text}");
        taken.direct.bad = 2;
        assert!(describe(2.0, 40_000, &taken, 10_000.0, None).contains("1.0 spans a frame had stamps"));
        // No busy time: no shares, and no division by it.
        assert!(describe(1.0, 0, &Taken { direct: Tally::default(), copy: Tally::default(), untimed: [0; 4], lost: 0 }, 10_000.0, None)
            .contains("Other 0.00 ms (0.0% of busy)"));
    }
}
