// One background reader per shell. The UI owns folder history and selection.
use super::{
    directory_events::{wait, Event, Notification, WAIT_TIMEOUT},
    folder_items::{self, Listing as Rows},
    H,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
};

pub const READY: u32 = 0x8000 + 44;
#[link(name = "user32")]
extern "system" {
    fn PostMessageW(h: H, m: u32, w: usize, l: H) -> i32;
}
type Listing = io::Result<Rows>;

// Navigation and refresh already carry a complete listing. Startup and return
// from Programs can consume the watcher’s first scan, even for an empty folder.
pub fn initial(
    loaded: Option<Rows>,
    background: bool,
    fallback: impl FnOnce() -> Listing,
) -> Option<Listing> {
    match loaded {
        Some(rows) => Some(Ok(rows)),
        None if background => None,
        None => Some(fallback()),
    }
}
#[derive(Default)]
struct State {
    generation: u64,
    folder: Option<PathBuf>,
    latest: Option<Listing>,
}
impl State {
    fn follow(&mut self, folder: Option<&Path>) {
        // Even A -> B -> A and F5 invalidate a slow read of the original A.
        self.folder = folder.map(Path::to_owned);
        self.invalidate();
    }

    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.latest = None;
    }

    fn refresh_current(&mut self, expected: &Path) -> bool {
        if self.folder.as_deref() != Some(expected) {
            return false;
        }
        // Drop queued pre-copy listings and reject reads still in flight.
        self.invalidate();
        true
    }
    fn publish(&mut self, generation: u64, rows: Listing) -> bool {
        if self.generation != generation || self.folder.is_none() {
            return false;
        }
        self.latest = Some(rows);
        true
    }
}
struct Shared {
    stop: Event,
    changed: Event,
    state: Mutex<State>,
}
pub struct Watch(Arc<Shared>);
impl Watch {
    pub fn start(frame: H) -> Option<Self> {
        let shared = Arc::new(Shared {
            stop: Event::new(true)?,
            changed: Event::new(false)?,
            state: Mutex::default(),
        });
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("folder-monitor".into())
            .spawn(move || run(frame, worker))
            .ok()?;
        Some(Self(shared))
    }
    pub fn follow(&self, path: Option<&Path>) {
        if let Ok(mut state) = self.0.state.lock() {
            state.follow(path);
        }
        self.0.changed.signal();
    }
    // A completed batch can preempt the normal notification delay.
    // Keep the subscription path and perform all enumeration on the worker.
    pub fn refresh_current(&self, expected: &Path) {
        let accepted = self
            .0
            .state
            .lock()
            .is_ok_and(|mut state| state.refresh_current(expected));
        if accepted {
            self.0.changed.signal();
        }
    }

    pub fn take(&self) -> Option<Listing> {
        self.0.state.lock().ok()?.latest.take()
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.0.stop.signal();
    }
}
fn run(frame: H, shared: Arc<Shared>) {
    let commands = [shared.stop.0, shared.changed.0];
    #[cfg(load_probe)]
    let mut held = false;
    loop {
        let (generation, path) = {
            let Ok(state) = shared.state.lock() else {
                return;
            };
            (state.generation, state.folder.clone())
        };
        let Some(path) = path else {
            if wait(&commands, u32::MAX) != 1 {
                return;
            }
            continue;
        };
        // Arm before scanning to cover files created between navigation and subscription.
        let public = folder_items::shared(&path);
        let local_watch = Notification::open(&path, false);
        let public_watch = public.and_then(|p| Notification::open(p, false));
        let armed = local_watch.is_some() && (public.is_none() || public_watch.is_some());
        #[cfg(load_probe)]
        if path.file_name().is_some_and(|name| name == "SlowStartup") {
            super::gate(frame, &path, false);
        }
        let entries = folder_items::read(&path, || Ok(()));
        #[cfg(load_probe)]
        let paused = !held && path.ends_with("RefreshRace");
        #[cfg(load_probe)]
        if paused {
            held = true;
            // Pause an old snapshot before its generation is checked.
            super::hold_probe(frame, 15);
        }
        let delay = if armed && entries.as_ref().is_ok_and(|rows| !rows.public_unavailable) {
            30_000
        } else {
            2_000
        };
        if wait(&commands[..1], 0) == 0 {
            return;
        }
        let accepted = {
            let Ok(mut state) = shared.state.lock() else {
                return;
            };
            state.publish(generation, entries)
        };
        #[cfg(load_probe)]
        if paused {
            #[link(name = "user32")]
            extern "system" {
                fn SetPropW(h: H, key: *const u16, value: H) -> i32;
            }
            unsafe {
                SetPropW(
                    frame,
                    super::wide("Lacksan.Probe.OldScan").as_ptr(),
                    if accepted { 1 } else { 2 },
                );
            }
        }
        if accepted {
            unsafe {
                PostMessageW(frame, READY, 0, 0);
            }
        }
        let mut handles = [commands[0], commands[1], 0, 0];
        let mut count = 2;
        for watch in [&local_watch, &public_watch].into_iter().flatten() {
            handles[count] = watch.0;
            count += 1;
        }
        let signal = wait(&handles[..count], delay);
        match signal {
            0 => return,
            1 | WAIT_TIMEOUT => continue,
            // Coalesce short bursts. A folder switch always preempts the delay.
            2 | 3 => {
                if wait(&commands, 35) == 0 {
                    return;
                }
            }
            _ => {
                if wait(&commands, 2_000) == 0 {
                    return;
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initial_scan_has_one_source() {
        assert!(initial(None, true, || panic!("unexpected foreground scan")).is_none());
        for background in [true, false] {
            assert!(initial(Some(Rows::default()), background, || panic!(
                "duplicate read"
            ))
            .unwrap()
            .unwrap()
            .paths
            .is_empty());
        }
        let fallback = initial(None, false, || Ok(vec!["fallback".into()].into()));
        assert_eq!(
            fallback.unwrap().unwrap().paths,
            vec![PathBuf::from("fallback")]
        );
        assert!(
            initial(None, false, || Err(io::ErrorKind::PermissionDenied.into()))
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn first_empty_result_is_distinct_from_pending() {
        let mut s = State::default();
        s.follow(Some(Path::new("empty")));
        assert!(s.latest.is_none());
        assert!(s.publish(s.generation, Ok(Rows::default())));
        assert!(s.latest.take().unwrap().unwrap().paths.is_empty());
    }

    #[test]
    fn late_results_never_replace_new_visit() {
        let mut s = State::default();
        s.follow(Some(Path::new("A")));
        let first = s.generation;
        s.follow(Some(Path::new("B")));
        s.follow(Some(Path::new("A")));
        assert!(s.publish(s.generation, Ok(vec!["fresh".into()].into())));
        assert!(!s.publish(first, Ok(vec!["stale".into()].into())));
        assert_eq!(
            s.latest.take().unwrap().unwrap().paths,
            vec![PathBuf::from("fresh")]
        );
    }
    #[test]
    fn copy_refresh_retires_queued_and_in_flight_reads_only_for_the_current_folder() {
        let mut s = State::default();
        let path = Path::new("inbox");
        assert!(!s.refresh_current(path));
        s.follow(Some(path));
        let old = s.generation;
        assert!(s.publish(old, Ok(Rows::default())));
        assert!(!s.refresh_current(Path::new("other")));
        assert_eq!(old, s.generation);
        assert!(s.latest.is_some());
        assert!(s.refresh_current(path));
        assert_eq!(s.folder.as_deref(), Some(path));
        assert!(s.latest.is_none());
        assert!(!s.publish(old, Ok(Rows::default())));
        assert!(s.publish(s.generation, Ok(vec!["copied".into()].into())));
        assert_eq!(
            s.latest.take().unwrap().unwrap().paths,
            [PathBuf::from("copied")]
        );
    }

    #[test]
    fn switching_views_discards_pending_snapshot() {
        let mut s = State::default();
        s.follow(Some(Path::new("folder")));
        assert!(s.publish(s.generation, Ok(Rows::default())));
        s.follow(None);
        assert!(s.latest.is_none());
        assert!(!s.publish(s.generation, Ok(Rows::default())));
    }
}
