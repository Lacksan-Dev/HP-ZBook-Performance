// Per-frame history. Store only fixed event categories, never path or edit text.
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

// Odd revisions mute alerts. A stalled frame can miss a complete on/off
// cycle and still needs to retire the badge from before that cycle.
#[derive(Clone, Default)]
pub struct QuietMode(Arc<AtomicU64>);

impl QuietMode {
    // Even a complete on/off cycle during startup supersedes a late profile.
    pub fn restore_if_untouched(&self) {
        let _ = self
            .0
            .compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed);
    }

    // A delayed reset may clear only the exact live choice the user saw.
    pub fn reset_if_unchanged(&self, revision: u64) {
        if revision & 1 != 0 {
            let _ = self.0.compare_exchange(
                revision,
                revision.wrapping_add(1),
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
        }
    }

    pub fn set(&self, enabled: bool) -> bool {
        // Two frames acting on the same displayed state request the same
        // value. Blindly toggling twice would cancel their intent.
        self.0
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |rev| {
                (rev & 1 != u64::from(enabled)).then(|| rev.wrapping_add(1))
            })
            .is_ok()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Notice {
    Destination,
    FolderLost,
    FolderRecovered,
    PublicLost,
    PublicRecovered,
    Shortcut,
    OpenFailed,
}
impl Notice {
    fn text(self) -> &'static str {
        match self {
            Self::Destination => "Destination unavailable. Check the address and try again.",
            Self::FolderLost => "Folder unavailable. Use Back or Desktop.",
            Self::FolderRecovered => "Folder available again.",
            Self::PublicLost => "Public Desktop unavailable. Showing personal items.",
            Self::PublicRecovered => "Public Desktop available again.",
            Self::Shortcut => "Shortcut missing. Refresh Programs.",
            Self::OpenFailed => "Opening the selected item failed.",
        }
    }
}

const LIMIT: usize = 32;
#[derive(Default)]
pub struct Inbox {
    rows: VecDeque<(Notice, u32)>,
    unread: usize,
    revision: u64,
}
impl Inbox {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn quiet(&self) -> bool {
        self.revision & 1 != 0
    }
    pub fn sync(&mut self, mode: &QuietMode) -> bool {
        let revision = mode.0.load(Ordering::Relaxed);
        if self.revision == revision {
            return false;
        }
        self.revision = revision;
        self.read();
        true
    }
    pub fn clear(&mut self) {
        self.rows.clear();
        self.read();
    }
    pub fn unread(&self) -> usize {
        self.unread
    }
    pub fn read(&mut self) {
        self.unread = 0;
    }
    pub fn labels(&self) -> impl Iterator<Item = String> + '_ {
        self.rows.iter().map(|&(kind, n)| {
            if n == 1 {
                kind.text().to_owned()
            } else {
                format!("{} (x{n})", kind.text())
            }
        })
    }
    // Preserve the selected entry as newer alerts arrive. If it ages out,
    // leave selection empty so Delete cannot act on a different alert.
    pub fn push(&mut self, kind: Notice, selected: Option<usize>) -> Option<usize> {
        if let Some((last, count)) = self.rows.front_mut() {
            if *last == kind {
                *count = count.saturating_add(1);
                if !self.quiet() {
                    self.unread = self.unread.max(1);
                }
                return selected;
            }
        }
        self.rows.push_front((kind, 1));
        self.rows.truncate(LIMIT);
        if !self.quiet() {
            self.unread = (self.unread + 1).min(LIMIT);
        }
        selected
            .and_then(|i| i.checked_add(1))
            .filter(|&i| i < self.rows.len())
    }
    pub fn dismiss(&mut self, index: usize) -> Option<usize> {
        self.rows.remove(index)?;
        if index < self.unread {
            self.unread -= 1;
        }
        self.rows.len().checked_sub(1).map(|last| last.min(index))
    }
}

#[cfg(test)]
mod tests {
    use super::{Notice::*, *};
    #[test]
    fn empty_history_and_open_failures_are_frame_local() {
        let mut left = Inbox::default();
        let right = Inbox::default();
        left.push(OpenFailed, None);
        assert!(!left.is_empty() && right.is_empty());
        assert_eq!(right.unread(), 0);
        assert_eq!(left.labels().next().unwrap(), OpenFailed.text());
    }
    #[test]
    fn quiet_keeps_history_without_replaying_badges() {
        let mut n = Inbox::default();
        n.push(Destination, None);
        let mode = QuietMode::default();
        assert!(mode.set(true));
        assert!(n.sync(&mode));
        assert_eq!(n.unread(), 0);
        assert_eq!(n.push(FolderLost, Some(0)), Some(1));
        n.push(FolderLost, None);
        assert_eq!(n.unread(), 0);
        assert!(n.labels().next().unwrap().ends_with("(x2)"));
        assert!(mode.set(false));
        assert!(n.sync(&mode));
        assert_eq!(n.unread(), 0);
        assert_eq!(n.labels().count(), 2);
        n.push(FolderLost, None);
        assert_eq!(n.unread(), 1);
        n.push(FolderRecovered, None);
        assert_eq!(n.unread(), 2);
    }

    #[test]
    fn concurrent_enable_requests_coalesce_and_reconnected_frames_inherit() {
        let mode = QuietMode::default();
        std::thread::scope(|scope| {
            let a = scope.spawn(|| mode.set(true));
            let b = scope.spawn(|| mode.set(true));
            assert_ne!(a.join().unwrap(), b.join().unwrap());
        });
        let mut fresh = Inbox::default();
        assert!(fresh.sync(&mode));
        assert!(fresh.quiet() && fresh.is_empty());
        assert!(!fresh.sync(&mode));
        assert!(!Inbox::default().sync(&QuietMode::default()));
    }

    #[test]
    fn slow_frame_catches_up_without_replaying_or_sharing_history() {
        let mode = QuietMode::default();
        let mut slow = Inbox::default();
        let mut fast = Inbox::default();
        slow.push(FolderLost, None);
        assert!(mode.set(true));
        assert!(fast.sync(&mode));
        fast.push(Destination, None);
        assert!(mode.set(false));
        assert!(slow.sync(&mode));
        assert!(!slow.quiet());
        assert_eq!(slow.unread(), 0);
        assert_eq!(slow.labels().collect::<Vec<_>>(), [FolderLost.text()]);
        assert_eq!(fast.labels().collect::<Vec<_>>(), [Destination.text()]);
        slow.push(FolderRecovered, None);
        assert!(!mode.set(false));
        assert!(!slow.sync(&mode));
        assert_eq!(slow.unread(), 1);
    }

    #[test]
    fn clearing_or_evicting_messages_preserves_quiet_mode() {
        let mut n = Inbox::default();
        let mode = QuietMode::default();
        mode.set(true);
        n.sync(&mode);
        for _ in 0..LIMIT {
            n.push(Shortcut, None);
            n.push(OpenFailed, None);
        }
        assert_eq!(n.labels().count(), LIMIT);
        assert_eq!(n.unread(), 0);
        n.clear();
        assert!(n.is_empty() && n.quiet());
        n.push(Destination, None);
        assert_eq!(n.unread(), 0);
        assert!(!Inbox::default().quiet());
    }

    #[test]
    fn coalesces_retries_and_marks_a_repeat_unread_after_viewing() {
        let mut n = Inbox::default();
        n.push(Destination, None);
        n.read();
        assert_eq!(n.push(Destination, Some(0)), Some(0));
        assert_eq!(n.unread(), 1);
        assert_eq!(n.labels().count(), 1);
        assert!(n.labels().next().unwrap().ends_with("(x2)"));
    }
    #[test]
    fn preserves_selection_through_recovery_and_dismissal() {
        let mut n = Inbox::default();
        n.push(FolderLost, None);
        assert_eq!(n.push(FolderRecovered, Some(0)), Some(1));
        assert_eq!(n.labels().next().unwrap(), FolderRecovered.text());
        assert_eq!(n.dismiss(1), Some(0));
        assert_eq!(n.dismiss(99), None);
        assert_eq!(n.unread(), 1);
        assert_eq!(n.dismiss(0), None);
        assert_eq!(n.unread(), 0);
    }
    #[test]
    fn bounded_history_retires_selection_without_retargeting() {
        let mut n = Inbox::default();
        for i in 0..LIMIT {
            n.push(
                if i % 2 == 0 {
                    PublicLost
                } else {
                    PublicRecovered
                },
                None,
            );
        }
        assert_eq!(n.push(Shortcut, Some(LIMIT - 1)), None);
        assert_eq!(n.labels().count(), LIMIT);
        assert_eq!(n.unread(), LIMIT);
        n.read();
        assert_eq!(n.labels().count(), LIMIT);
        assert_eq!(n.unread(), 0);
    }
}
