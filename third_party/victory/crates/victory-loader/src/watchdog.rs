//! `VICTORY_NO_WATCHDOG=1` (off by default): the title's watchdog thread
//! ends the process on purpose when its main thread has not advanced for
//! about 30 one-second ticks, which a slow PC (paging, a 4-core CPU) reaches
//! on heavy frames. Two places do it: the handler it calls (a deliberate
//! write to address 0) and, when the handler returns or is unset, a
//! fallback right after the call (another write to 0, then `int3`). The
//! first patch jumps over the call and the fallback, back to the loop's
//! normal path; the second makes the handler harmless if something else
//! calls it.
//!
//! Each site is compared byte for byte first and left alone, said so, if it
//! differs (another build): only per-build offsets and the short byte
//! signatures to compare live here (rule 1 of AGENTS.md).
//!
//! Ported from 3cvil/M1LK `crates/victory-loader/src/hooks.rs` (e2825136),
//! itself from martindevbr/VItoria-Spark. M1LK applies it by default in its
//! launcher; its 20-minute runs (tests 3-6) ran with it. A third patch that
//! made the watchdog thread return at once was reverted there: that thread
//! also does work the title needs before it draws (the run never rendered).

use crate::resolution::Site;

/// The switch.
pub const ENV: &str = "VICTORY_NO_WATCHDOG";

/// Whether `value` of [`ENV`] turns the patches on: anything but `0`.
pub fn asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v != "0")
}

/// One place to change: the bytes compared ([`Site::bytes`]) and what goes
/// there instead, of the same length.
pub struct Patch {
    pub site: Site,
    pub code: &'static [u8],
}

/// The two patches (game_scarlett_master.exe 1.0.2.1, image offsets).
pub const PATCHES: [Patch; 2] = [
    Patch {
        site: Site {
            at: 0x2215c27,
            what: "watchdog: skip the call and the fallback fault",
            // mov rax, [rip + disp32] (the handler pointer)
            bytes: &[0x48, 0x8b, 0x05, 0x1a, 0x07, 0xfa, 0x04],
        },
        // jmp +0x18 (to the loop's normal continuation), then NOPs
        code: &[0xeb, 0x18, 0x90, 0x90, 0x90, 0x90, 0x90],
    },
    Patch {
        site: Site {
            at: 0x23cf683,
            what: "watchdog: handler's deliberate fault",
            // mov dword [0], imm32
            bytes: &[0xc7, 0x04, 0x25, 0, 0, 0, 0, 0x21, 0xd4, 0x8b, 0x4d],
        },
        // an eleven-byte NOP
        code: &[0x66, 0x66, 0x2e, 0x0f, 0x1f, 0x84, 0, 0, 0, 0, 0],
    },
];

/// Applies the patches whose bytes match, if [`ENV`] asks for them; a line
/// each in the log and on standard output. Returns how many applied.
///
/// # Safety
/// The image of `size` bytes at `base` stays mapped and no thread runs its
/// code yet.
#[cfg(windows)]
pub unsafe fn apply_asked(base: usize, size: usize) -> usize {
    use crate::frame_rate::Patched;
    if !asked(std::env::var_os(ENV).as_deref()) {
        return 0;
    }
    let mut applied = 0;
    for patch in &PATCHES {
        // SAFETY: the caller's promise.
        let done = unsafe { crate::resolution::write(base, size, &patch.site, patch.code) };
        let offset = format!("{:#x}", patch.site.at);
        match done {
            Patched::Done => {
                applied += 1;
                tracing::info!(site = %offset, what = patch.site.what, "watchdog: patched")
            }
            Patched::Differs => {
                tracing::warn!(site = %offset, what = patch.site.what, "watchdog: not patched, the title's bytes there are not the ones expected (another build?)")
            }
            Patched::Failed(why) => {
                tracing::warn!(site = %offset, what = patch.site.what, why, "watchdog: not patched")
            }
        }
        println!("watchdog: {} at title+{offset}: {done:?}", patch.site.what);
    }
    tracing::warn!(
        applied,
        "{ENV}: the title's watchdog is disarmed ({applied} of {} patches applied); a stalled main thread no longer ends the run",
        PATCHES.len()
    );
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_replacement_is_as_long_as_what_it_replaces() {
        for p in &PATCHES {
            assert_eq!(p.code.len(), p.site.bytes.len(), "{}", p.site.what);
            assert_ne!(p.code, p.site.bytes, "{}", p.site.what);
        }
    }

    #[test]
    fn the_jump_lands_inside_the_loop_it_skips_to() {
        // jmp rel8 from the end of its two bytes.
        let p = &PATCHES[0];
        assert_eq!(p.code[0], 0xeb);
        assert_eq!(p.code[1], 0x18);
        assert!(p.code[2..].iter().all(|&b| b == 0x90));
    }

    #[test]
    fn the_switch() {
        use std::ffi::OsStr;
        assert!(!asked(None));
        assert!(!asked(Some(OsStr::new("0"))));
        assert!(asked(Some(OsStr::new("1"))));
    }
}
