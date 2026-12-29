// Per-frame history. Store only fixed event categories, never path or edit text.
use std::collections::VecDeque;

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
    quiet: bool,
}
impl Inbox {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    pub fn quiet(&self) -> bool {
        self.quiet
    }
    pub fn set_quiet(&mut self, quiet: bool) {
        self.quiet = quiet;
        if quiet {
            self.read();
        }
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
                if !self.quiet {
                    self.unread = self.unread.max(1);
                }
                return selected;
            }
        }
        self.rows.push_front((kind, 1));
        self.rows.truncate(LIMIT);
        if !self.quiet {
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
        n.set_quiet(true);
        assert_eq!(n.unread(), 0);
        assert_eq!(n.push(FolderLost, Some(0)), Some(1));
        n.push(FolderLost, None);
        assert_eq!(n.unread(), 0);
        assert!(n.labels().next().unwrap().ends_with("(x2)"));
        n.set_quiet(false);
        assert_eq!(n.unread(), 0);
        assert_eq!(n.labels().count(), 2);
        n.push(FolderLost, None);
        assert_eq!(n.unread(), 1);
        n.push(FolderRecovered, None);
        assert_eq!(n.unread(), 2);
    }

    #[test]
    fn clearing_or_evicting_messages_preserves_only_this_frames_setting() {
        let mut n = Inbox::default();
        n.set_quiet(true);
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
