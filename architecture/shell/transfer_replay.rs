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

#[cfg(windows)]
pub(super) use worker::{Context, Replay};

#[cfg(windows)]
mod worker {
    use super::super::undo::Receipt;
    use super::Gate;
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
            receipt: &mut Option<Receipt>,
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
            if let Err(e) = start.send(receipt.take().unwrap()) {
                *receipt = Some(e.0);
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
            receipt: &mut Option<Receipt>,
            slot: &mut usize,
        ) -> Option<Outcome> {
            match self.done.try_recv() {
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("Recovery failed")),
                Ok((context, record, outcome)) => {
                    *slot = context.slot;
                    #[cfg(load_probe)]
                    {
                        let mut context = context;
                        context.publish();
                    }
                    if self.track {
                        *receipt = Some(record);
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
