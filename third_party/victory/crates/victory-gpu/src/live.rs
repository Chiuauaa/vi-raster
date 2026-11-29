//! Diagnostics: options switched while the title runs, from a control file
//! (`VICTORY_LIVE=<file>`), so that one session in the game measures several
//! settings in segments of the same scene, instead of a relaunch (and its
//! minutes of loading) for each.
//!
//! The file is looked at once every [`POLL`], at the end of a present. Only
//! lines written after the run began count (what the file held at the start
//! is left alone), each ending with a newline:
//!
//! - `VICTORY_<NAME>=<value>`: switches one of [`SWITCHABLE`]. Every switch
//!   asked at one look is applied together at the end of that present, after
//!   the flights in the air have landed (nothing sent ahead runs on the old
//!   setting while the new one is taken), and logged with the frame.
//! - `mark: <text>`: logged with the frame, for the analysis scripts'
//!   timeline (e.g. from a keyboard shortcut that appends a line).
//! - empty lines and lines starting with `#` are skipped.
//!
//! What can be switched, and why the others cannot, is in [`SWITCHABLE`] and
//! [`FIXED`]. Lists the title is recording at the switch may hold draws of
//! both settings: each option below is decided per draw, dispatch or copy
//! landed, so such a list is consistent either way.

use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// How often the file is looked at.
const POLL: Duration = Duration::from_secs(2);

/// The options that switch while the title runs, and what changes.
pub(crate) const SWITCHABLE: &[(&str, &str)] = &[
    ("VICTORY_SKIP_PIPELINES", "hashes, `@<file>` of them, or empty: decided per draw"),
    ("VICTORY_AMBIENT", "the stand-in for the indirect light: decided per dispatch"),
    ("VICTORY_AMBIENT_AO", "its occlusion: decided per dispatch"),
    ("VICTORY_AMBIENT_SMOOTH", "its cells' means: decided per dispatch (the means start again)"),
    ("VICTORY_SKIP_WC_BACK", "0 or 1 (not 2): decided per piece landed"),
    ("VICTORY_MESH_FIT", "0 or 1: decided per execution; the shared and spare fallback buffers are let go"),
];

/// Options a run keeps from its start, and why.
pub(crate) const FIXED: &[(&str, &str)] = &[
    (
        "VICTORY_LATE_WAIT",
        "read outside the submission lock where a submission is sent or a fence waited for (queue.rs, fence.rs), \
         and the relay, its stage and VICTORY_INPLACE's level are fixed from it at the start: a switch between \
         those reads could leave flights nobody settles",
    ),
    ("VICTORY_RELAY", "its thread and stage are fixed at the start, as late wait's"),
    ("VICTORY_INPLACE", "title memory opened in place stays so; its level is fixed with late wait's"),
    ("VICTORY_LAZY_BACK", "its runtime hooks are put in at the start; turning it off needs every deferred page fetched"),
    ("VICTORY_MESH_SHARED", "lists bake the shared buffer into their commands"),
    ("VICTORY_SKIP_WC_BACK=2", "whether a copy keeps its writes is asked once per copy and kept"),
];

/// The control file, if `VICTORY_LIVE` names one.
fn path() -> Option<&'static std::path::Path> {
    static PATH: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let p = std::env::var_os("VICTORY_LIVE").filter(|v| !v.is_empty())?;
        Some(std::path::PathBuf::from(p))
    })
    .as_deref()
}

/// Whether the control file is armed (`VICTORY_LIVE` is set): options that
/// may switch keep what they need for it from the start.
pub(crate) fn armed() -> bool {
    path().is_some()
}

/// Values the file set, by name.
static VALUES: RwLock<Vec<(String, String)>> = RwLock::new(Vec::new());

/// The value the control file gave `name`, once it gave one.
pub(crate) fn value(name: &str) -> Option<String> {
    if !armed() {
        return None;
    }
    let values = VALUES.read().unwrap_or_else(|e| e.into_inner());
    values.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
}

fn store(name: &str, value: &str) {
    let mut values = VALUES.write().unwrap_or_else(|e| e.into_inner());
    match values.iter_mut().find(|(n, _)| n == name) {
        Some(slot) => slot.1 = value.to_owned(),
        None => values.push((name.to_owned(), value.to_owned())),
    }
}

/// A line of the file.
#[derive(Debug, PartialEq)]
enum Line {
    Mark(String),
    Set(String, String),
    Unread(String),
}

fn parse_line(line: &str) -> Option<Line> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    if let Some(text) = line.strip_prefix("mark:") {
        return Some(Line::Mark(text.trim().to_owned()));
    }
    match line.split_once('=') {
        Some((name, value)) if name.trim().starts_with("VICTORY_") && !name.trim().contains(' ') => {
            Some(Line::Set(name.trim().to_owned(), value.trim().to_owned()))
        }
        _ => Some(Line::Unread(line.to_owned())),
    }
}

/// Where the file is read from.
struct Reader {
    /// Bytes looked at: past the last newline read.
    offset: u64,
    last: Instant,
}

/// The whole lines of `bytes` past `offset` (a file shorter than `offset`
/// was cut or written again: read from its start), and the new offset.
fn whole_lines(bytes: &[u8], offset: u64) -> (Vec<String>, u64) {
    let from = if bytes.len() as u64 >= offset { offset as usize } else { 0 };
    let rest = &bytes[from..];
    let Some(end) = rest.iter().rposition(|&b| b == b'\n') else {
        return (Vec::new(), from as u64);
    };
    let text = String::from_utf8_lossy(&rest[..end]);
    (text.lines().map(str::to_owned).collect(), (from + end + 1) as u64)
}

/// The end of the title's present (diagnostics): at most once a [`POLL`],
/// the file's new lines; marks logged, switches applied.
pub(crate) fn presented() {
    let Some(path) = path() else {
        return;
    };
    static READER: Mutex<Option<Reader>> = Mutex::new(None);
    let mut reader = READER.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let Some(r) = reader.as_mut() else {
        // What the file holds already is not this run's.
        let offset = std::fs::metadata(path).map_or(0, |m| m.len());
        tracing::info!(
            path = %path.display(),
            left_alone = offset,
            switchable = ?SWITCHABLE.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            "control file armed (VICTORY_LIVE): lines added from now on switch options or mark the log"
        );
        *reader = Some(Reader { offset, last: now });
        return;
    };
    if now - r.last < POLL {
        return;
    }
    r.last = now;
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let (lines, offset) = whole_lines(&bytes, r.offset);
    r.offset = offset;
    drop(reader);
    let frame = crate::queue::presented();
    let mut sets = Vec::new();
    for line in lines.iter().filter_map(|l| parse_line(l)) {
        match line {
            Line::Mark(text) => tracing::info!(frame, "live mark: {text}"),
            Line::Set(name, value) => sets.push((name, value)),
            Line::Unread(text) => {
                tracing::warn!(frame, line = text, "control file: not `VICTORY_<NAME>=<value>` nor `mark: <text>`")
            }
        }
    }
    if sets.is_empty() {
        return;
    }
    // Nothing sent ahead runs on the old settings past this point.
    crate::host::settle_for_live();
    for (name, value) in sets {
        match apply(&name, &value) {
            Ok(what) => tracing::info!(frame, "live switch {name}={value}: {what}"),
            Err(why) => tracing::warn!(frame, "live switch {name}={value} refused: {why}"),
        }
    }
}

/// Applies one switch; what changed, or why it was refused.
fn apply(name: &str, value: &str) -> Result<String, String> {
    if let Some((_, why)) = FIXED.iter().find(|(n, _)| *n == name) {
        return Err(format!("fixed for the run: {why}"));
    }
    match name {
        "VICTORY_SKIP_PIPELINES" => {
            let hashes = crate::pipeline::skip_value(value)?;
            let (was, now) = crate::pipeline::set_skipped(hashes);
            Ok(format!("{was} -> {now} shader hashes skipped"))
        }
        "VICTORY_AMBIENT" | "VICTORY_AMBIENT_AO" | "VICTORY_AMBIENT_SMOOTH" => {
            store(name, value);
            Ok("from the next dispatch".to_owned())
        }
        "VICTORY_SKIP_WC_BACK" => {
            let (was, will) = crate::wc_back::switch_live(value)?;
            Ok(format!("mode {was} -> {will}"))
        }
        "VICTORY_MESH_FIT" => {
            if value != "0" && value != "1" {
                return Err("0 or 1".to_owned());
            }
            store(name, value);
            let freed = crate::host::mesh_fit_switched();
            Ok(format!("from the next execution; {} MB of fallback buffers let go", freed >> 20))
        }
        _ => Err("not switched while the title runs: relaunch with it".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_marks_switches_or_left_out() {
        assert_eq!(parse_line("  mark: entered the car "), Some(Line::Mark("entered the car".into())));
        assert_eq!(
            parse_line("VICTORY_AMBIENT_AO = 1,1.5"),
            Some(Line::Set("VICTORY_AMBIENT_AO".into(), "1,1.5".into()))
        );
        assert_eq!(parse_line("VICTORY_SKIP_PIPELINES="), Some(Line::Set("VICTORY_SKIP_PIPELINES".into(), "".into())));
        assert_eq!(parse_line("# a comment"), None);
        assert_eq!(parse_line("   "), None);
        assert_eq!(parse_line("FOO=1"), Some(Line::Unread("FOO=1".into())));
        assert_eq!(parse_line("hello"), Some(Line::Unread("hello".into())));
    }

    #[test]
    fn only_whole_new_lines_are_read() {
        let text = b"old line\nmark: a\nVICTORY_MESH_FIT=1\nhalf";
        // The run began after "old line\n" (9 bytes).
        let (lines, offset) = whole_lines(text, 9);
        assert_eq!(lines, ["mark: a", "VICTORY_MESH_FIT=1"]);
        assert_eq!(offset, 36);
        // Nothing new but the half line: nothing read, the offset stays.
        assert_eq!(whole_lines(text, offset), (Vec::new(), 36));
        // The half line ends.
        let more = b"old line\nmark: a\nVICTORY_MESH_FIT=1\nhalf done\n";
        assert_eq!(whole_lines(more, offset), (vec!["half done".to_owned()], more.len() as u64));
        // A file cut shorter is read from its start.
        assert_eq!(whole_lines(b"mark: b\n", 36), (vec!["mark: b".to_owned()], 8));
    }

    #[test]
    fn fixed_options_are_refused_and_unknown_ones_too() {
        assert!(apply("VICTORY_LATE_WAIT", "0").unwrap_err().contains("fixed for the run"));
        assert!(apply("VICTORY_INPLACE", "1").is_err());
        assert!(apply("VICTORY_NONE_SUCH", "1").unwrap_err().contains("relaunch"));
        assert!(apply("VICTORY_MESH_FIT", "2").is_err());
        assert!(apply("VICTORY_SKIP_WC_BACK", "2").is_err());
    }

    #[test]
    fn every_option_is_either_switchable_or_fixed_never_both() {
        for (name, _) in SWITCHABLE {
            assert!(FIXED.iter().all(|(f, _)| f != name), "{name}");
        }
    }
}
