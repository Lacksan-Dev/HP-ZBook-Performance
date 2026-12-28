// A blocked filesystem call can occupy one reader while the other serves a
// replacement. At most one waiting request and one unpublished result survive.
use super::navigation::{Action, History};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
};

type Rows = Vec<PathBuf>;
pub type Outcome = io::Result<Option<(History, Rows)>>;
struct Job {
    history: History,
    action: Action,
    cancelled: Arc<AtomicBool>,
}

fn check(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::ErrorKind::Interrupted.into())
    } else {
        Ok(())
    }
}

pub(super) fn scan(path: &Path, cancel: &AtomicBool) -> io::Result<Rows> {
    check(cancel)?;
    let mut rows = Vec::new();
    for entry in path.read_dir()? {
        check(cancel)?;
        rows.push(entry?.path());
    }
    check(cancel)?;
    rows.sort_unstable();
    Ok(rows)
}

#[derive(Default)]
struct Queue {
    waiting: Option<Job>,
    result: Option<Outcome>,
    stop: bool,
}
#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}
impl Shared {
    fn run(&self, notify: impl Fn(), read: impl Fn(&Path, &AtomicBool) -> io::Result<Rows>) {
        loop {
            let Job {
                mut history,
                action,
                cancelled,
            } = {
                let q = self.queue.lock().unwrap();
                let mut q = self
                    .wake
                    .wait_while(q, |q| q.waiting.is_none() && !q.stop)
                    .unwrap();
                if q.stop {
                    return;
                }
                q.waiting.take().unwrap()
            };
            let outcome = history
                .navigate(action, |p| {
                    check(&cancelled)?;
                    read(p, &cancelled)
                })
                .map(|rows| rows.map(|entries| (history, entries)));
            let mut q = self.queue.lock().unwrap();
            if !cancelled.load(Ordering::Relaxed) && !q.stop {
                q.result = Some(outcome);
                drop(q);
                notify();
            }
        }
    }
}

pub struct Loader {
    shared: Arc<Shared>,
    active: Option<Arc<AtomicBool>>,
}
impl Loader {
    #[cfg(any(not(load_probe), test))]
    pub fn start(notify: impl Fn() + Send + Copy + 'static) -> Option<Self> {
        Self::with_reader(notify, scan)
    }
    pub(super) fn with_reader(
        notify: impl Fn() + Send + Copy + 'static,
        read: impl Fn(&Path, &AtomicBool) -> io::Result<Rows> + Send + Clone + 'static,
    ) -> Option<Self> {
        let shared = Arc::new(Shared::default());
        for i in 0..2 {
            let worker = shared.clone();
            let read = read.clone();
            if thread::Builder::new()
                .name(format!("folder-reader-{i}"))
                .spawn(move || worker.run(notify, read))
                .is_err()
            {
                if i == 0 {
                    return None;
                }
                break;
            }
        }
        Some(Self {
            shared,
            active: None,
        })
    }
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }
    pub fn cancel(&mut self) {
        if let Some(token) = self.active.take() {
            let mut q = self.shared.queue.lock().unwrap();
            token.store(true, Ordering::Relaxed);
            q.waiting = None;
            q.result = None;
        }
    }
    pub fn submit(&mut self, history: &History, action: Action) {
        self.cancel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.active = Some(cancelled.clone());
        self.shared.queue.lock().unwrap().waiting = Some(Job {
            history: history.clone(),
            action,
            cancelled,
        });
        self.shared.wake.notify_one();
    }
    pub fn take(&mut self) -> Option<Outcome> {
        let result = self.shared.queue.lock().unwrap().result.take()?;
        self.active = None;
        Some(result)
    }
}
impl Drop for Loader {
    fn drop(&mut self) {
        self.cancel();
        self.shared.queue.lock().unwrap().stop = true;
        self.shared.wake.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};
    #[test]
    fn newer_visit_can_finish_while_old_read_is_blocked() {
        let (started, seen) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let gate = Arc::new(Mutex::new(gate));
        let (ended, done) = mpsc::channel();
        let mut loader = Loader::with_reader(
            || {},
            move |path, cancel| {
                if path == Path::new("slow") {
                    started.send(()).unwrap();
                    gate.lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap();
                    ended.send(check(cancel).is_err()).unwrap();
                }
                Ok(vec![path.join("file")])
            },
        )
        .unwrap();
        let h = History::new("origin".into());
        loader.submit(&h, Action::Open("slow".into()));
        seen.recv_timeout(Duration::from_secs(2)).unwrap();
        loader.submit(&h, Action::Open("latest".into()));
        let start = std::time::Instant::now();
        let (mut next, rows) = loop {
            if let Some(result) = loader.take() {
                break result.unwrap().unwrap();
            }
            assert!(start.elapsed() < Duration::from_secs(2));
            thread::sleep(Duration::from_millis(1));
        };
        release.send(()).unwrap();
        assert!(done.recv_timeout(Duration::from_secs(2)).unwrap());
        assert_eq!(next.current(), Path::new("latest"));
        assert_eq!(rows, vec![Path::new("latest").join("file")]);
        next.navigate(Action::Back, |_| Ok(vec![])).unwrap();
        assert_eq!(next.current(), h.current());
        assert!(!next.can_back());
    }

    #[test]
    fn cancel_discards_unconsumed_result() {
        let mut loader = Loader::start(|| {}).unwrap();
        loader.submit(&History::new("origin".into()), Action::Open(".".into()));
        let start = std::time::Instant::now();
        while loader.shared.queue.lock().unwrap().result.is_none() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
        loader.cancel();
        assert!(loader.take().is_none() && !loader.busy());
    }
}
