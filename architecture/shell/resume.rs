// Keep a bounded, process-local handoff, never a cached directory listing.
// Each retiring frame has its own channel. Late replies cannot overwrite a
// newer generation or an actively navigated frame.
use super::{navigation::History, placement::Screen};
use std::{collections::VecDeque, path::Path, sync::mpsc::Receiver, time::Duration};

const LIMIT: usize = 8;
#[derive(Default)]
pub struct Detached(VecDeque<(Screen, Receiver<History>)>);

impl Detached {
    pub fn save(&mut self, area: Screen, incoming: Receiver<History>) {
        self.take(area);
        if self.0.len() == LIMIT {
            self.0.pop_front();
        }
        self.0.push_back((area, incoming));
    }

    pub fn take(&mut self, area: Screen) -> Option<Receiver<History>> {
        let i = self.0.iter().position(|(key, _)| key.same_slot(&area))?;
        self.0.remove(i).map(|(_, reply)| reply)
    }
}

// Called on the replacement thread before it creates a window. Give a retiring
// pump a short grace period if the display reappears during teardown.
pub fn restore(start: &Path, pending: Option<Receiver<History>>) -> History {
    pending
        .and_then(|rx| rx.recv_timeout(Duration::from_millis(150)).ok())
        .unwrap_or_else(|| History::new(start.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{geometry::BoxPx, navigation::Action};
    use std::sync::mpsc;

    fn slot(x: i32) -> Screen {
        Screen {
            id: None,
            work: BoxPx {
                x,
                y: 0,
                w: 1280,
                h: 720,
            },
        }
    }

    #[test]
    fn replacement_cannot_consume_a_moved_panels_history() {
        let mut cache = Detached::default();
        let mut original = slot(0);
        original.id = Some([1; 128]);
        let mut replacement = original;
        replacement.id = Some([2; 128]);
        let (tx, rx) = mpsc::channel();
        cache.save(original, rx);
        tx.send(History::new("expected".into())).unwrap();
        assert!(cache.take(replacement).is_none());
        assert!(cache.take(slot(0)).is_none());
        let moved = Screen {
            work: BoxPx {
                x: -1600,
                y: 120,
                w: 1600,
                h: 900,
            },
            ..original
        };
        assert_eq!(
            restore(Path::new("fallback"), cache.take(moved)).current(),
            Path::new("expected")
        );
        assert!(cache.take(original).is_none());
    }

    #[test]
    fn exact_slot_resumes_once_with_both_directions_and_reordered_selection() {
        let mut cache = Detached::default();
        let root = Path::new("root");
        let mut h = History::new(root.into());
        let list = |_: &Path| Ok(());
        h.navigate(Action::Open("child".into()), list).unwrap();
        h.remember(Some(&"child/b".into()));
        h.navigate(Action::Open("next".into()), list).unwrap();
        h.navigate(Action::Back, list).unwrap();
        let (tx, rx) = mpsc::channel();
        cache.save(slot(-1280), rx);
        tx.send(h).unwrap();
        assert!(cache.take(slot(0)).is_none());
        let mut resumed = restore(root, cache.take(slot(-1280)));
        assert_eq!(resumed.current(), Path::new("child"));
        assert_eq!(
            resumed.selection(&["child/a".into(), "child/b".into()]),
            Some(1)
        );
        assert!(resumed.can_back() && resumed.can_forward());
        resumed.navigate(Action::Forward, list).unwrap();
        assert_eq!(resumed.current(), Path::new("next"));
        assert_eq!(restore(root, cache.take(slot(-1280))).current(), root);
    }

    #[test]
    fn stale_or_abandoned_handoffs_fall_back_without_crossing_slots() {
        let root = Path::new("root");
        let mut cache = Detached::default();
        let (old, rx) = mpsc::channel();
        cache.save(slot(1), rx);
        let (new, rx) = mpsc::channel();
        cache.save(slot(1), rx);
        assert!(old.send(History::new("stale".into())).is_err());
        drop(new);
        assert_eq!(restore(root, cache.take(slot(1))).current(), root);
        for i in 0..=LIMIT {
            cache.save(slot(i as i32), mpsc::channel().1);
        }
        assert!(cache.take(slot(0)).is_none());
        assert!(cache.take(slot(1)).is_some());
    }

    #[test]
    fn late_handoff_cannot_replace_fallback() {
        let (tx, rx) = mpsc::channel();
        let root = Path::new("root");
        assert_eq!(restore(root, Some(rx)).current(), root);
        assert!(tx.send(History::new("late".into())).is_err());
    }
}
