// The supervisor owns logical slots. Only the UI thread may move or destroy its
// window. WM_NULL wakes an idle pump, while the private channel carries intent.
use super::{
    display, geometry::BoxPx, navigation::History, placement, resume, run_frame,
    settings::Settings, GetWindowThreadProcessId, PostMessageW, H,
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicIsize, Ordering},
        mpsc, Arc,
    },
    thread::{self, ThreadId},
    time::{Duration, Instant},
};

pub const RESCAN: u32 = 0x8000 + 48;
enum Event {
    Change,
    Preferences,
    Exit(ThreadId),
}

pub struct Session {
    events: mpsc::Sender<Event>,
    hwnd: Arc<AtomicIsize>,
    updates: mpsc::Receiver<BoxPx>,
    snapshot: mpsc::Sender<History>,
}
impl Session {
    pub fn register(&self, frame: H) {
        self.hwnd.store(frame, Ordering::Release);
    }
    pub fn save(&self, history: History) {
        let _ = self.snapshot.send(history);
    }
    pub fn preferences_changed(&self) {
        let _ = self.events.send(Event::Preferences);
    }
    pub fn preference_waker(&self) -> impl FnOnce() + Send + 'static {
        let events = self.events.clone();
        move || {
            let _ = events.send(Event::Preferences);
        }
    }
    pub fn changed(&self) {
        let _ = self.events.send(Event::Change);
    }
    pub unsafe fn apply(&self, frame: H) -> bool {
        let mut target = None;
        loop {
            match self.updates.try_recv() {
                Ok(area) => target = Some(area),
                Err(mpsc::TryRecvError::Disconnected) => return false,
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if let Some(area) = target {
            display::refit(frame, Some(area));
        }
        true
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.hwnd.store(0, Ordering::Release);
        let _ = self.events.send(Event::Exit(thread::current().id()));
    }
}

struct Worker {
    id: ThreadId,
    hwnd: Arc<AtomicIsize>,
    updates: Option<mpsc::Sender<BoxPx>>,
    snapshot: Option<mpsc::Receiver<History>>,
}
impl Worker {
    fn wake(&self) {
        wake_frame(self.hwnd.load(Ordering::Acquire));
    }
}

pub fn wake_frame(frame: H) {
    let mut pid = 0;
    unsafe {
        if frame != 0 && GetWindowThreadProcessId(frame, &mut pid) != 0 && pid == std::process::id()
        {
            PostMessageW(frame, 0, 0, 0);
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        // Disconnect before waking. Even a frame still starting up will observe it.
        self.updates.take();
        self.wake();
    }
}

pub fn run(home: &Path, start: &Path, mut areas: Vec<placement::Screen>, prefs: &Settings) -> bool {
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        let mut detached = resume::Detached::default();
        let launch = |area, pending| {
            let (snapshot, reply) = mpsc::channel();
            let (ready, wait) = mpsc::channel();
            let (updates, inbox) = mpsc::channel();
            let hwnd = Arc::new(AtomicIsize::new(0));
            let session = Session {
                events: tx.clone(),
                hwnd: hwnd.clone(),
                updates: inbox,
                snapshot,
            };
            let handle = thread::Builder::new()
                .name("shell-preview".into())
                .spawn_scoped(scope, move || {
                    let history = resume::restore(start, pending);
                    run_frame(
                        home,
                        history,
                        Some(area),
                        Some(ready),
                        Some(session),
                        prefs,
                        None,
                        None,
                    )
                })
                .ok()?;
            // Stagger common-control and icon initialization with a bounded wait.
            let _ = wait.recv_timeout(Duration::from_millis(750));
            Some(Worker {
                id: handle.thread().id(),
                hwnd,
                updates: Some(updates),
                snapshot: Some(reply),
            })
        };
        // Vacant slots preserve manual closes across repeated notifications.
        let mut slots: Vec<_> = areas
            .iter()
            .copied()
            .map(|area| launch(area.work, None))
            .collect();
        if slots.iter().all(Option::is_none) {
            return false;
        }
        let mut deadline = None;
        while slots.iter().any(Option::is_some) {
            let event = match deadline {
                None => rx.recv().ok(),
                Some(end) if Instant::now() >= end => None,
                Some(end) => rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .ok(),
            };
            match event {
                Some(Event::Exit(id)) => {
                    for slot in &mut slots {
                        if slot.as_ref().is_some_and(|worker| worker.id == id) {
                            *slot = None;
                        }
                    }
                }
                Some(Event::Preferences) => {
                    // Wake only. Each UI thread reads the latest revision,
                    // even when this event waited behind a monitor rescan.
                    for worker in slots.iter().flatten() {
                        worker.wake();
                    }
                }
                Some(Event::Change) => {
                    deadline.get_or_insert_with(|| Instant::now() + Duration::from_millis(100));
                }
                None => {
                    deadline = None;
                    let next = unsafe { display::screens() };
                    if next.is_empty() || next == areas {
                        continue;
                    }
                    let mapping = placement::assign(&areas, &next);
                    // Reserve the reply before dropping each removed worker.
                    // A manual close drops its receiver without caching anything.
                    for (i, slot) in slots.iter_mut().enumerate() {
                        if !mapping.contains(&Some(i)) {
                            if let Some(mut worker) = slot.take() {
                                if let Some(reply) = worker.snapshot.take() {
                                    detached.save(areas[i], reply);
                                }
                            }
                        }
                    }
                    slots = next
                        .iter()
                        .zip(mapping)
                        .map(|(&area, previous)| {
                            // A live slot moving here supersedes any older snapshot.
                            let pending = detached.take(area);
                            let Some(i) = previous else {
                                return launch(area.work, pending);
                            };
                            let worker = slots[i].take()?;
                            if area.work != areas[i].work {
                                if let Some(sender) = &worker.updates {
                                    let _ = sender.send(area.work);
                                    worker.wake();
                                }
                            }
                            Some(worker)
                        })
                        .collect();
                    areas = next;
                }
            }
        }
        true
    })
}
