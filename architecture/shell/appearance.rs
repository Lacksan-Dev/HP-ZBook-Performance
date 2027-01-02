// Only the optional content palette belongs to the preview. Windows contrast
// themes and an unavailable accessibility query both take precedence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Palette {
    Native,
    WhiteOnBlack,
    SystemContrast,
    Unknown,
}

fn choose(requested: bool, system: Option<bool>) -> Palette {
    match system {
        Some(true) => Palette::SystemContrast,
        None => Palette::Unknown,
        Some(false) if requested => Palette::WhiteOnBlack,
        Some(false) => Palette::Native,
    }
}

#[cfg(windows)]
pub use native::*;

#[cfg(windows)]
mod native {
    use super::{choose, Palette};
    use crate::{EnableWindow, GetFocus, InvalidateRect, PostMessageW, SendMessageW, SetFocus, H};
    use std::{cell::Cell, ptr::null};

    // The shell owns one frame per UI thread. Never borrow a RefCell or hold
    // the settings lock across reentrant Win32 calls.
    thread_local! {
        static ACTIVE: Cell<Option<(bool, Palette)>> = const { Cell::new(None) };
        static DIRTY: Cell<bool> = const { Cell::new(true) };
        #[cfg(scope_probe)]
        static SIMULATED: Cell<Option<bool>> = const { Cell::new(None) };
    }

    #[repr(C)]
    struct HighContrast {
        size: u32,
        flags: u32,
        scheme: *mut u16,
    }

    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            action: u32,
            size: u32,
            data: *mut HighContrast,
            flags: u32,
        ) -> i32;
        fn GetSysColor(index: i32) -> u32;
        fn GetDlgItem(frame: H, id: i32) -> H;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn GetStockObject(index: i32) -> H;
        fn SetBkColor(dc: H, color: u32) -> u32;
        fn SetTextColor(dc: H, color: u32) -> u32;
    }

    unsafe fn system_contrast() -> Option<bool> {
        #[cfg(scope_probe)]
        if let Some(value) = SIMULATED.get() {
            return Some(value);
        }
        let mut state = HighContrast {
            size: std::mem::size_of::<HighContrast>() as u32,
            flags: 0,
            scheme: std::ptr::null_mut(),
        };
        // SPI_GETHIGHCONTRAST only. Ignore the scheme name.
        (SystemParametersInfoW(0x0042, state.size, &mut state, 0) != 0)
            .then_some(state.flags & 1 != 0)
    }

    #[cfg(scope_probe)]
    pub unsafe fn simulate(frame: H, value: usize) {
        SIMULATED.set(match value {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        });
        // WM_SETTINGCHANGE can carry a pointer, so deliver synchronously
        // on this frame's own UI thread, even with a null string.
        SendMessageW(frame, 0x001a, 0x0043, 0);
    }

    pub unsafe fn changed(frame: H) {
        if !DIRTY.replace(true) {
            PostMessageW(frame, 0, 0, 0);
        }
    }

    pub fn next_choice() -> Option<bool> {
        match ACTIVE.get()? {
            (requested, Palette::Native | Palette::WhiteOnBlack) => Some(!requested),
            _ => None,
        }
    }

    fn inverted() -> bool {
        matches!(ACTIVE.get(), Some((_, Palette::WhiteOnBlack)))
    }

    // WM_CTLCOLORLISTBOX and WM_CTLCOLOREDIT. Stock brushes belong to GDI.
    pub unsafe fn brush(dc: H) -> Option<H> {
        if !inverted() || dc == 0 {
            return None;
        }
        let brush = GetStockObject(4); // BLACK_BRUSH
        if brush == 0 {
            return None;
        }
        SetBkColor(dc, 0);
        SetTextColor(dc, 0x00ff_ffff);
        Some(brush)
    }

    pub unsafe fn apply_list(view: H) {
        let (background, text) = if inverted() {
            (0, 0x00ff_ffff)
        } else {
            (GetSysColor(5), GetSysColor(8)) // COLOR_WINDOW, COLOR_WINDOWTEXT
        };
        SendMessageW(view, 0x1001, 0, background as H); // LVM_SETBKCOLOR
        SendMessageW(view, 0x1026, 0, background as H); // LVM_SETTEXTBKCOLOR
        SendMessageW(view, 0x1024, 0, text as H); // LVM_SETTEXTCOLOR
    }

    pub unsafe fn sync(frame: H, requested: bool) {
        if !DIRTY.replace(false) && ACTIVE.get().is_some_and(|(old, _)| old == requested) {
            return;
        }
        let palette = choose(requested, system_contrast());
        ACTIVE.set(Some((requested, palette)));
        let check = GetDlgItem(frame, 35);
        let enabled = next_choice().is_some();
        if !enabled && GetFocus() == check {
            SetFocus(GetDlgItem(frame, 31));
        }
        EnableWindow(check, i32::from(enabled));
        let checked = matches!(palette, Palette::WhiteOnBlack | Palette::SystemContrast);
        SendMessageW(check, 0xf1, usize::from(checked), 0);
        for id in [9, 10, 12, 13, 14, 15, 27, 36, 37] {
            let child = GetDlgItem(frame, id);
            if child != 0 {
                if matches!(id, 13 | 14) {
                    apply_list(child);
                }
                InvalidateRect(child, null(), 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_contrast_and_failed_queries_always_use_system_colors() {
        for requested in [false, true] {
            assert_eq!(choose(requested, Some(true)), Palette::SystemContrast);
            assert_eq!(choose(requested, None), Palette::Unknown);
        }
    }

    #[test]
    fn leaving_a_system_theme_restores_the_session_preference() {
        for (requested, expected) in [(false, Palette::Native), (true, Palette::WhiteOnBlack)] {
            let modes = [Some(false), Some(true), None, Some(false)]
                .map(|system| choose(requested, system));
            assert_eq!(
                modes,
                [
                    expected,
                    Palette::SystemContrast,
                    Palette::Unknown,
                    expected
                ]
            );
        }
    }
}
