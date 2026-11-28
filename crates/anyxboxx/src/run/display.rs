//! The title's output fitted to the monitor: without `VICTORY_OUTPUT` and
//! `VICTORY_DISPLAY_MODE`, VIctory reports 3840x2160 to the title and the
//! title makes its render targets for a 4K output whatever the monitor is
//! (run 3 on a 720p monitor: card memory full at world entry). `run` now
//! sets both to the largest of the title's modes that fits the monitor,
//! except on Series S, whose FidelityFX upscaler only ships 1080p tables
//! (see [`SERIES_S_OUTPUT`]).

use std::ffi::OsString;

use super::{Console, steps::Env};

pub const OUTPUT: &str = "VICTORY_OUTPUT";
pub const DISPLAY_MODE: &str = "VICTORY_DISPLAY_MODE";

/// The sizes the title has a display mode for (`victory-loader`'s `resolution::MODES`), smallest first.
pub const TITLE_MODES: [(u32, u32); 5] = [
    (1280, 720),
    (1664, 936),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

/// Series S renders at 2/3 (1280x720) and upscales with the title's
/// FidelityFX upscaler, which the console asks for a maximum upscale size of
/// 1920x1080. The shipping `amd_fidelityfx_upscaler_xbox.dll` only carries
/// the fixed-resolution Quality tables for that size: with a 1280x720 output
/// the title logs `FSR_API_DEBUG_ERROR: ... maxUpscaleSize must be 1920x1080;
/// received 1280x720` and later divides by zero (`0xC0000094` at
/// `+0x28f03e8`, run of 27/11). A 4K output is refused the same way. Series S
/// therefore keeps 1920x1080 whatever the monitor is; the render targets stay
/// at the size the console makes and the compositor scales the picture down.
pub const SERIES_S_OUTPUT: (u32, u32) = (1920, 1080);

/// The largest title mode no wider and no taller than `screen`; the smallest
/// one if none fits.
pub fn best_mode(screen: (u32, u32)) -> (u32, u32) {
    TITLE_MODES
        .iter()
        .rev()
        .find(|(w, h)| *w <= screen.0 && *h <= screen.1)
        .copied()
        .unwrap_or(TITLE_MODES[0])
}

/// The output size to set for `console` on `screen`: Series S always asks for
/// [`SERIES_S_OUTPUT`] (its upscaler's only shipping configuration); other
/// consoles take the largest title mode that fits the monitor.
pub fn output_for(console: Console, screen: Option<(u32, u32)>) -> Option<(u32, u32)> {
    match console {
        Console::SeriesS => Some(SERIES_S_OUTPUT),
        Console::SeriesX => screen.map(best_mode),
    }
}

/// The primary monitor's size, as Windows (or Wine) reports it.
#[cfg(windows)]
pub fn screen_size() -> Option<(u32, u32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    // SAFETY: plain queries without arguments to check.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

#[cfg(not(windows))]
pub fn screen_size() -> Option<(u32, u32)> {
    None
}

/// Adds `VICTORY_OUTPUT` and `VICTORY_DISPLAY_MODE` for `console` and `screen`.
/// Series S always gets its required 1920x1080 output; Series X keeps explicit
/// values from `env` (a profile, `--override`) or the caller's environment.
/// Returns the size set.
pub fn fit_output(
    env: &mut Env,
    console: Console,
    screen: Option<(u32, u32)>,
    inherited: impl Fn(&str) -> bool,
) -> Option<(u32, u32)> {
    // FidelityFX's shipping tables are fixed to 1920x1080 in the Series S path. A caller-supplied
    // output is not safe here: the game logs a configuration mismatch and later divides by zero.
    // Put both values in the child environment so they also override inherited variables.
    if console == Console::SeriesS {
        for name in [OUTPUT, DISPLAY_MODE] {
            let value = OsString::from("1920x1080");
            let mut found = false;
            for (_key, existing) in env.iter_mut().filter(|(key, _)| key == name) {
                *existing = value.clone();
                found = true;
            }
            if !found {
                env.push((name.to_string(), value));
            }
        }
        return Some(SERIES_S_OUTPUT);
    }

    let set = |name: &str| env.iter().any(|(k, _)| k == name) || inherited(name);
    if set(OUTPUT) || set(DISPLAY_MODE) {
        return None;
    }
    let (w, h) = output_for(console, screen)?;
    let size = OsString::from(format!("{w}x{h}"));
    env.push((OUTPUT.to_string(), size.clone()));
    env.push((DISPLAY_MODE.to_string(), size));
    Some((w, h))
}
