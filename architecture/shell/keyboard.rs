// Focus stays inside a single preview. Use the current view's actual ID so
// that a hidden list retained for reuse can never become a focus stop.
const TOOLBAR: &[i32] = &[6, 7, 4, 1, 2, 3, 5];
const TASKBAR: &[i32] = &[20, 21, 22, 23, 24, 25];
const INBOX: i32 = 27;
const ALL: i32 = 24;

fn cycle(
    order: &[i32],
    current: i32,
    reverse: bool,
    available: impl Fn(i32) -> bool,
) -> Option<i32> {
    let start = order.iter().position(|&id| id == current)?;
    let step = if reverse { order.len() - 1 } else { 1 };
    (1..order.len())
        .map(|i| order[(start + i * step) % order.len()])
        .find(|&id| available(id))
}

fn region(current: i32, view: i32, reverse: bool, available: impl Fn(i32) -> bool) -> Option<i32> {
    // Start at All so a disappearing task cannot change the landing point.
    let toolbar = TOOLBAR.iter().copied().find(|&id| available(id))?;
    let anchor = match current {
        1..=7 => toolbar,
        20..=25 => ALL,
        27..=31 | 33..=35 => INBOX,
        id if id == view => view,
        _ => return None, // Leave both edits and IME conversion alone.
    };
    cycle(&[toolbar, view, ALL, INBOX], anchor, reverse, available)
}

#[cfg(windows)]
pub mod native {
    use super::*;
    use crate::{GetDlgCtrlID, GetKeyState, IsWindowVisible, SendMessageW, SetFocus, H};

    pub const CLICK: u32 = 0x8000 + 50;

    // BN_CLICKED is synchronous and can reenter the frame. Queue only values.
    // Snapshot the task handle so an old click cannot switch to a replacement.
    thread_local! {
        static TARGETS: std::cell::Cell<[H; crate::SLOTS]> = const {
            std::cell::Cell::new([0; crate::SLOTS])
        };
    }

    pub fn set_targets(tasks: &[crate::Task]) {
        TARGETS.set(std::array::from_fn(|i| tasks.get(i).map_or(0, |t| t.hwnd)));
    }

    pub unsafe fn clicked(frame: H, id: usize, source: H) -> bool {
        if !matches!(id, 1..=7 | 20..=24) || GetDlgItem(frame, id as i32) != source {
            return false;
        }
        if IsWindowEnabled(source) != 0 {
            let target = if (20..=23).contains(&id) {
                TARGETS.get()[id - 20]
            } else {
                0
            };
            crate::PostMessageW(frame, CLICK, id, target);
        }
        true
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetDlgItem(parent: H, id: i32) -> H;
        fn IsWindowEnabled(h: H) -> i32;
    }

    pub unsafe fn navigate(frame: H, source: H, list: H, key: usize, repeat: bool) -> bool {
        if !matches!(key, 9 | 0x75 | 0x78) || GetKeyState(0x11) < 0 || GetKeyState(0x12) < 0 {
            return false;
        }
        let id = GetDlgCtrlID(source);
        if id == 0 || GetDlgItem(frame, id) != source {
            return false;
        }
        if key == 9 || !matches!(id, 10 | 12) {
            // WM_CHANGEUISTATE, UIS_CLEAR / UISF_HIDEFOCUS. Preserve mnemonic policy.
            SendMessageW(frame, 0x127, 0x10002, 0);
        }
        let reverse = GetKeyState(0x10) < 0;
        let available = |id| {
            let h = GetDlgItem(frame, id);
            h != 0 && IsWindowVisible(h) != 0 && IsWindowEnabled(h) != 0
        };
        let target = match key {
            0x75 => region(id, GetDlgCtrlID(list), reverse, available),
            9 if TOOLBAR.contains(&id) => cycle(TOOLBAR, id, reverse, available),
            9 if TASKBAR.contains(&id) => cycle(TASKBAR, id, reverse, available),
            _ => None,
        };
        if let Some(next) = target {
            if key != 0x75 || !repeat {
                SetFocus(GetDlgItem(frame, next));
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_round_trips_use_only_the_active_view_and_open_drawer() {
        for view in [9, 13, 14, 15] {
            for open in [false, true] {
                let enabled = |id| !matches!(id, 6 | 7) && (id != INBOX || open);
                let mut stops = vec![4, view, ALL];
                if open {
                    stops.push(INBOX);
                }
                for (&from, &to) in stops.iter().zip(stops.iter().cycle().skip(1)) {
                    assert_eq!(region(from, view, false, enabled), Some(to));
                    assert_eq!(region(to, view, true, enabled), Some(from));
                }
            }
        }
    }

    #[test]
    fn skip_disabled_buttons_and_wrap_both_ways() {
        for group in [TOOLBAR, TASKBAR] {
            for mask in 1..(1 << group.len()) {
                let enabled = |id| mask & (1 << group.iter().position(|&v| v == id).unwrap()) != 0;
                for &id in group.iter().filter(|&&id| enabled(id)) {
                    if let Some(next) = cycle(group, id, false, enabled) {
                        assert_ne!(next, id);
                        assert!(enabled(next));
                        assert_eq!(cycle(group, next, true, enabled), Some(id));
                    } else {
                        assert_eq!(group.iter().filter(|&&x| enabled(x)).count(), 1);
                    }
                }
            }
        }
    }

    #[test]
    fn region_navigation_preserves_edits_and_skips_inactive_lists() {
        for id in [10, 12, 9, 13, 0, 32] {
            assert_eq!(region(id, 14, false, |_| true), None);
        }
        assert_eq!(region(35, 14, true, |_| true), Some(ALL));
        assert_eq!(region(25, 14, true, |_| true), Some(14));
        assert_eq!(region(5, 14, false, |_| true), Some(14));
    }
}
