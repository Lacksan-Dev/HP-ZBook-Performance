// Counts and fixed labels only. Never copy a path, query, or window title
// into the live region. The native label stays readable without a listener.
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Loading,
    Unavailable,
    DestinationFailed,
    PublicUnavailable,
    Items(usize),
    Selected(usize),
    Rename(&'static str),
    Transfer(crate::transfer::Stage),
    Results(usize),
    Windows(usize),
}

impl Status {
    pub fn folder(
        count: usize,
        loading: bool,
        unavailable: bool,
        failed: bool,
        partial: bool,
    ) -> Self {
        if loading {
            Self::Loading
        } else if unavailable {
            Self::Unavailable
        } else if failed {
            Self::DestinationFailed
        } else if partial {
            Self::PublicUnavailable
        } else {
            Self::Items(count)
        }
    }

    pub fn with_selection(self, count: usize) -> Self {
        if matches!(self, Self::Items(_)) && count > 1 {
            Self::Selected(count)
        } else {
            self
        }
    }

    fn label(self) -> String {
        match self {
            Self::Loading => "Loading folder".into(),
            Self::Unavailable => "Folder unavailable".into(),
            Self::DestinationFailed => "Destination unavailable".into(),
            Self::PublicUnavailable => "Public folder unavailable".into(),
            Self::Transfer(stage) => stage.label(),
            Self::Rename(message) => message.into(),
            Self::Selected(n) => format!("{n} selected"),
            Self::Items(1) => "1 item".into(),
            Self::Items(n) => format!("{n} items"),
            Self::Results(1) => "1 result".into(),
            Self::Results(n) => format!("{n} results"),
            Self::Windows(1) => "1 window".into(),
            Self::Windows(n) => format!("{n} windows"),
        }
    }
}

#[derive(Default)]
pub struct Region {
    shown: Option<Status>,
    announced: Option<Status>,
    due: Option<Instant>,
}

impl Region {
    fn changed(&mut self, status: Status, now: Instant) {
        self.shown = Some(status);
        self.due = (self.shown != self.announced).then_some(now + QUIET);
    }

    fn ready(&mut self, now: Instant) -> bool {
        if self.due.is_some_and(|due| now >= due) {
            self.due = None;
            self.announced = self.shown;
            true
        } else {
            false
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::{wide, SetTimer, SetWindowTextW, H};

    const TIMER: usize = 3;
    #[link(name = "user32")]
    extern "system" {
        fn KillTimer(frame: H, id: usize) -> i32;
        fn NotifyWinEvent(event: u32, window: H, object: i32, child: i32);
    }

    impl Region {
        pub unsafe fn update(&mut self, frame: H, label: H, status: Status) {
            if label == 0 || self.shown == Some(status) {
                return;
            }
            if SetWindowTextW(label, wide(status.label()).as_ptr()) == 0 {
                return;
            }
            self.changed(status, Instant::now());
            if self.due.is_none() {
                KillTimer(frame, TIMER);
            } else if SetTimer(frame, TIMER, QUIET.as_millis() as u32, 0) == 0 {
                // If the timer cannot be allocated, announce immediately.
                self.due = Some(Instant::now());
                self.timer(frame, label, TIMER);
            }
        }

        pub unsafe fn timer(&mut self, frame: H, label: H, id: usize) -> bool {
            if id != TIMER {
                return false;
            }
            // A queued WM_TIMER can outlive a reset. Leave the new timer
            // armed until its deadline, then stop it before notifying clients.
            if self.ready(Instant::now()) {
                KillTimer(frame, TIMER);
                NotifyWinEvent(0x8019, label, -4, 0); // live region, OBJID_CLIENT, CHILDID_SELF
            }
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_describe_the_active_view() {
        for (count, items, results, windows) in [
            (0, "0 items", "0 results", "0 windows"),
            (1, "1 item", "1 result", "1 window"),
            (2049, "2049 items", "2049 results", "2049 windows"),
        ] {
            assert_eq!(Status::Items(count).label(), items);
            assert_eq!(Status::Results(count).label(), results);
            assert_eq!(Status::Windows(count).label(), windows);
        }
    }

    #[test]
    fn multiple_selection_preserves_diagnostics() {
        assert_eq!(Status::Items(4).with_selection(3).label(), "3 selected");
        assert_eq!(Status::Items(4).with_selection(1), Status::Items(4));
        assert_eq!(
            Status::PublicUnavailable.with_selection(3),
            Status::PublicUnavailable
        );
    }

    #[test]
    fn folder_failures_never_sound_like_empty_folders() {
        use Status::*;
        assert_eq!(Status::folder(0, true, true, false, false), Loading);
        assert_eq!(Status::folder(0, false, true, true, true), Unavailable);
        assert_eq!(
            Status::folder(7, false, false, true, true),
            DestinationFailed
        );
        assert_eq!(
            Status::folder(7, false, false, false, true),
            PublicUnavailable
        );
        assert_eq!(Status::folder(0, false, false, false, false), Items(0));
    }

    #[test]
    fn obsolete_timer_cannot_announce_a_partial_query() {
        let now = Instant::now();
        let mut r = Region::default();
        r.changed(Status::Results(512), now);
        r.changed(Status::Results(1), now + QUIET / 2);
        assert!(!r.ready(now + QUIET));
        assert!(r.ready(now + QUIET * 2));
        assert_eq!(r.announced, Some(Status::Results(1)));
        assert!(!r.ready(now + QUIET * 3));
    }

    #[test]
    fn returning_to_previous_count_cancels_a_transient_change() {
        let now = Instant::now();
        let mut r = Region::default();
        r.changed(Status::Items(4), now);
        assert!(r.ready(now + QUIET));
        r.changed(Status::Loading, now + QUIET);
        r.changed(Status::Items(4), now + QUIET);
        assert!(!r.ready(now + QUIET * 2));
        r.changed(Status::Windows(4), now + QUIET * 2);
        assert!(r.ready(now + QUIET * 3));
    }
}
