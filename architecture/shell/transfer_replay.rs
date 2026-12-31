// One recovery per frame. Escape and the worker compete for the transition
// out of checking. Once publication starts it must finish or roll back.
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Default)]
pub(super) struct Gate(AtomicU8);
const CHECKING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;
impl Gate {
    pub(super) fn cancel(&self) {
        let _ = self
            .0
            .compare_exchange(CHECKING, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
    }
    pub(super) fn check(&self) -> Result<(), &'static str> {
        if self.0.load(Ordering::Acquire) == CANCELLED {
            Err("Recovery cancelled")
        } else {
            Ok(())
        }
    }
    pub(super) fn commit(&self) -> Result<(), &'static str> {
        self.0
            .compare_exchange(CHECKING, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| "Recovery cancelled")
    }
    pub(super) fn label(&self) -> &'static str {
        match self.0.load(Ordering::Acquire) {
            CANCELLED => "Stopping recovery",
            COMMITTING => "Moving files",
            _ => "Checking files",
        }
    }
}

pub(super) fn slots(start: usize) -> impl Iterator<Item = usize> {
    (0..128).map(move |i| 1 + (start + i) % 128)
}

// The active worker owns exactly one record until completion. A successful
// replay transfers it across the boundary. A failed one stays next in line.
use crate::rename::Direction;
const DEPTH: usize = 8;

#[derive(Default)]
pub(super) struct History<T> {
    done: Vec<T>,
    undone: Vec<T>,
}

impl<T> History<T> {
    pub(super) fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
    }

    pub(super) fn record(&mut self, report: super::Report, receipt: Option<T>) {
        if let Some(item) = receipt {
            self.undone.clear();
            if self.done.len() == DEPTH {
                self.done.remove(0);
            }
            self.done.push(item);
        } else if report.copied != 0 || report.failed != 0 {
            // Never step past an untracked mutation. A skipped or cancelled
            // paste with zero output and zero failures leaves both stacks intact.
            self.clear();
        }
    }

    pub(super) fn source(&mut self, direction: Direction) -> &mut Vec<T> {
        match direction {
            Direction::Undo => &mut self.done,
            Direction::Redo => &mut self.undone,
        }
    }

    fn finish(&mut self, direction: Direction, success: bool, item: T) {
        match (direction, success) {
            (Direction::Undo, true) | (Direction::Redo, false) => self.undone.push(item),
            (Direction::Redo, true) | (Direction::Undo, false) => self.done.push(item),
        }
    }
}

#[cfg(windows)]
pub(super) use worker::{Context, Replay};

#[cfg(windows)]
mod worker {
    use super::super::undo::Receipt;
    use super::{Gate, History};
    use crate::{rename::Direction, H};
    #[cfg(load_probe)]
    use std::time::Instant;
    use std::{
        path::PathBuf,
        sync::{
            mpsc::{self, Receiver, TryRecvError},
            Arc,
        },
        thread::{self, JoinHandle},
    };

    pub(in crate::transfer) struct Context {
        pub(in crate::transfer) gate: Arc<Gate>,
        pub(in crate::transfer) slot: usize,
        #[cfg(load_probe)]
        pub(in crate::transfer) frame: H,
        #[cfg(load_probe)]
        times: Vec<Instant>,
    }
    impl Context {
        #[cfg(load_probe)]
        pub(in crate::transfer) fn stamp(&mut self) {
            self.times.push(Instant::now());
        }

        #[cfg(load_probe)]
        fn publish(&mut self) {
            #[link(name = "user32")]
            extern "system" {
                fn SetPropW(h: H, key: *const u16, value: H) -> i32;
            }
            self.stamp();
            unsafe {
                SetPropW(
                    self.frame,
                    crate::wide("Lacksan.Replay.Complete").as_ptr(),
                    1,
                );
            }
            if self.times.len() != 6 {
                return;
            }
            for (name, pair) in ["Dispatch", "Verify", "Prepare", "Move", "Delivery"]
                .iter()
                .zip(self.times.windows(2))
            {
                let us = (pair[1] - pair[0]).as_micros() as H;
                // Offset by one so a zero interval differs from a missing property.
                unsafe {
                    SetPropW(
                        self.frame,
                        crate::wide(format!("Lacksan.Replay.{name}")).as_ptr(),
                        us + 1,
                    );
                }
            }
        }
    }

    type Outcome = Result<Vec<PathBuf>, &'static str>;
    pub(in crate::transfer) struct Replay {
        pub(in crate::transfer) gate: Arc<Gate>,
        pub(in crate::transfer) track: bool,
        pub(in crate::transfer) direction: Direction,
        worker: Option<JoinHandle<()>>,
        done: Receiver<(Context, Receipt, Outcome)>,
    }

    impl Replay {
        pub(in crate::transfer) fn start(
            frame: H,
            root: PathBuf,
            folder: PathBuf,
            dest: PathBuf,
            direction: Direction,
            slot: usize,
            source: &mut Vec<Receipt>,
        ) -> Result<Self, &'static str> {
            let gate = Arc::new(Gate::default());
            let mut context = Context {
                gate: gate.clone(),
                slot,
                #[cfg(load_probe)]
                frame,
                #[cfg(load_probe)]
                times: vec![Instant::now()],
            };
            // Transfer ownership only after a successful spawn, preserving retry on failure.
            let (start, requests) = mpsc::channel::<Receipt>();
            let (tx, done) = mpsc::channel();
            let worker = thread::Builder::new()
                .name("copy-recovery".into())
                .spawn(move || {
                    let Ok(mut record) = requests.recv() else {
                        return;
                    };
                    #[cfg(load_probe)]
                    context.stamp();
                    let outcome = record
                        .replay(&root, &dest, direction, &mut context)
                        .map(|names| names.into_iter().map(|n| folder.join(n)).collect());
                    #[cfg(load_probe)]
                    context.stamp();
                    if tx.send((context, record, outcome)).is_ok() {
                        // Publish before waking. The frame timer backs up a full message queue.
                        unsafe {
                            crate::PostMessageW(frame, 0, 0, 0);
                        }
                    }
                })
                .map_err(|_| "Recovery unavailable")?;
            if let Err(e) = start.send(source.pop().unwrap()) {
                source.push(e.0);
                return Err("Recovery unavailable");
            }
            Ok(Self {
                gate,
                track: true,
                direction,
                worker: Some(worker),
                done,
            })
        }

        pub(in crate::transfer) fn take(
            &mut self,
            history: &mut History<Receipt>,
            slot: &mut usize,
        ) -> Option<Outcome> {
            match self.done.try_recv() {
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    history.clear();
                    Some(Err("Recovery failed"))
                }
                Ok((context, record, outcome)) => {
                    *slot = context.slot;
                    #[cfg(load_probe)]
                    {
                        let mut context = context;
                        context.publish();
                    }
                    if self.track {
                        if record.split {
                            // Neither direction may cross a failed compensation.
                            history.clear();
                        } else {
                            history.finish(self.direction, outcome.is_ok(), record);
                        }
                    }
                    Some(outcome)
                }
            }
        }
    }

    impl Drop for Replay {
        fn drop(&mut self) {
            self.gate.cancel();
            // Teardown must allow an already-started move or rollback to finish.
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn add(history: &mut History<usize>, item: usize) {
        history.record(
            super::super::Report {
                copied: 1,
                ..Default::default()
            },
            Some(item),
        );
    }

    fn step(history: &mut History<usize>, direction: Direction, success: bool) -> Option<usize> {
        let record = history.source(direction).pop()?;
        history.finish(direction, success, record);
        Some(record)
    }

    #[test]
    fn failed_replay_retries_same_record_in_either_direction() {
        use Direction::*;
        let mut h = History::default();
        for i in 1..=3 {
            add(&mut h, i);
        }
        assert_eq!(step(&mut h, Undo, true), Some(3));
        assert_eq!(step(&mut h, Undo, false), Some(2));
        assert_eq!(step(&mut h, Undo, true), Some(2));
        assert_eq!(step(&mut h, Redo, false), Some(2));
        assert_eq!(step(&mut h, Redo, true), Some(2));
        assert_eq!(step(&mut h, Redo, true), Some(3));
        assert_eq!(step(&mut h, Redo, true), None);
    }

    #[test]
    fn bounded_history_evicts_oldest_and_discards_only_future_on_branch() {
        use Direction::*;
        let mut h = History::default();
        for i in 0..=DEPTH {
            add(&mut h, i);
        }
        for i in (1..=DEPTH).rev() {
            assert_eq!(step(&mut h, Undo, true), Some(i));
        }
        assert_eq!(step(&mut h, Undo, true), None);
        assert_eq!(step(&mut h, Redo, true), Some(1));
        add(&mut h, 99);
        assert_eq!(step(&mut h, Redo, true), None);
        assert_eq!(step(&mut h, Undo, true), Some(99));
        assert_eq!(step(&mut h, Undo, true), Some(1));
    }

    #[test]
    fn untouched_paste_keeps_history_and_untracked_writes_clear_both_sides() {
        use super::super::Report;
        for report in [
            Report {
                copied: 1,
                ..Default::default()
            },
            Report {
                failed: 1,
                ..Default::default()
            },
            Report {
                copied: 1,
                cancelled: true,
                ..Default::default()
            },
            Report {
                copied: 1,
                skipped: 1,
                ..Default::default()
            },
        ] {
            let mut h = History::default();
            add(&mut h, 1);
            add(&mut h, 2);
            step(&mut h, Direction::Undo, true);
            h.record(
                Report {
                    skipped: 1,
                    ..Default::default()
                },
                None,
            );
            h.record(
                Report {
                    cancelled: true,
                    ..Default::default()
                },
                None,
            );
            assert_eq!((&h.done[..], &h.undone[..]), (&[1][..], &[2][..]));
            h.record(report, None);
            assert!(h.done.is_empty() && h.undone.is_empty());
        }
    }

    #[test]
    fn escape_before_commit_is_sticky() {
        let gate = Gate::default();
        assert_eq!(gate.label(), "Checking files");
        gate.cancel();
        gate.cancel();
        assert!(gate.check().is_err());
        assert!(gate.commit().is_err());
        assert_eq!(gate.label(), "Stopping recovery");
    }
    #[test]
    fn escape_cannot_split_an_active_commit() {
        let gate = Gate::default();
        gate.commit().unwrap();
        gate.cancel();
        assert_eq!(gate.label(), "Moving files");
        assert!(gate.check().is_ok());
    }
    #[test]
    fn slot_hint_probes_all_candidates_once_after_wrap() {
        for start in 0..128 {
            let mut order = slots(start).collect::<Vec<_>>();
            assert_eq!(order[0], start + 1);
            order.sort();
            assert_eq!(order, (1..=128).collect::<Vec<_>>());
        }
    }
}
