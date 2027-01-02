// Copy from an opt-in fixture grid. Never exchange shell data objects.
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub(crate) fn moved(origin: usize, point: usize, limits: [i32; 2]) -> bool {
    [0, 16].into_iter().zip(limits).any(|(shift, limit)| {
        let delta = (origin >> shift) as i16 as i32 - (point >> shift) as i16 as i32;
        delta.abs() >= limit.max(1)
    })
}

// Signed client coordinates can be outside the control while it owns capture.
// Keep a neutral middle even in a short window.
pub(crate) fn edge(point: usize, width: i32, height: i32, spacing: i32) -> Option<i32> {
    let x = point as i16 as i32;
    let y = (point >> 16) as i16 as i32;
    if !(0..width).contains(&x) || !(0..height).contains(&y) {
        return None;
    }
    let band = (spacing / 4).clamp(8, 36).min(height / 4);
    Some(if y < band {
        -1
    } else if y >= height - band {
        1
    } else {
        0
    })
}

fn target(
    row: Option<usize>,
    folder: &Path,
    paths: &[PathBuf],
    folders: &HashSet<PathBuf>,
    sources: &[usize],
) -> Option<usize> {
    let i = row?;
    let dest = paths.get(i)?;
    (dest.parent() == Some(folder) && folders.contains(dest) && !sources.contains(&i)).then_some(i)
}

#[cfg(windows)]
pub use native::Drag;
#[cfg(windows)]
mod native {
    use super::*;
    use crate::{virtual_list::View, GetCapture, SendMessageW, SetFocus, SetTimer, Shelf, H};
    use std::sync::Arc;
    #[link(name = "user32")]
    extern "system" {
        fn GetClientRect(h: H, rect: *mut i32) -> i32;
        fn KillTimer(h: H, id: usize) -> i32;
        fn SetCapture(h: H) -> H;
        fn ReleaseCapture() -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
    }

    const SCROLL: usize = 6;
    const STEP_MS: u32 = 80;

    unsafe fn icon_top(grid: H) -> Option<i32> {
        let mut rect = [1i32, 0, 0, 0]; // LVIR_ICON
        (SendMessageW(grid, 0x100e, 0, rect.as_mut_ptr() as H) != 0).then_some(rect[1])
    }

    struct Press {
        point: usize,
        direction: i32,
        ticks: u8,
        spacing: i32,
        grid: H,
        row: usize,
        start: usize,
        limits: [i32; 2],
        selection: Vec<usize>,
        dragging: bool,
        highlight: Option<usize>,
        peer_target: Option<Arc<crate::transfer::native::DropTarget>>,
    }

    impl Press {
        unsafe fn mark(&mut self, view: &View, next: Option<usize>) {
            if next == self.highlight {
                return;
            }
            if let Some(i) = self.highlight.take() {
                view.drop_highlight(self.grid, i, false);
            }
            if let Some(i) = next {
                view.drop_highlight(self.grid, i, true);
            }
            self.highlight = next;
        }
        unsafe fn steer(&mut self, frame: H, direction: i32) {
            // Remember an exhausted edge until the pointer leaves its band.
            if self.direction == direction {
                return;
            }
            if self.direction != 0 {
                KillTimer(frame, SCROLL);
            }
            self.direction = direction;
            self.ticks = 0;
            if direction != 0 && SetTimer(frame, SCROLL, STEP_MS, 0) != 0 {
                self.ticks = 3;
            }
        }

        unsafe fn tick(&mut self, frame: H) {
            if self.ticks == 0 {
                return;
            }
            if self.ticks > 1 {
                self.ticks -= 1;
                return;
            }
            // LVM_SCROLL in large-icon mode takes pixels. The native view
            // clamps at either end. Stop polling once its origin stops moving.
            if let Some(before) = icon_top(self.grid) {
                let delta = self.direction * (self.spacing / 2);
                SendMessageW(self.grid, 0x1014, 0, delta as H);
                if icon_top(self.grid).is_some_and(|after| after != before) {
                    return;
                }
            }
            KillTimer(frame, SCROLL);
            self.ticks = 0;
        }

        unsafe fn clear(&mut self, frame: H, view: &View) {
            self.steer(frame, 0);
            self.mark(view, None);
            if GetCapture() == self.grid {
                ReleaseCapture();
            }
        }
    }

    #[derive(Default)]
    pub struct Drag(Option<Press>);
    impl Drag {
        // The UI loop defers watcher publication while the grid has capture.
        // Consume only our gesture. Modified clicks and empty space stay native.
        pub unsafe fn handle(
            &mut self,
            frame: H,
            list: H,
            h: H,
            event: u32,
            w: usize,
            l: usize,
            ready: bool,
            view: &View,
            folder: &Path,
            paths: &[PathBuf],
            folders: &HashSet<PathBuf>,
            peers: &[crate::drop_window::Peer],
            shelf: &mut Shelf,
        ) -> bool {
            #[cfg(load_probe)]
            if ready && h == list && event == 0x8086 {
                // Resolve LVIR_ICON inside this process. Only a packed POINT crosses the boundary.
                #[link(name = "user32")]
                extern "system" {
                    fn SetPropW(h: H, name: *const u16, value: H) -> i32;
                }
                let mut rect = [1i32, 0, 0, 0];
                if w < paths.len()
                    && crate::SendMessageW(list, 0x100e, w, rect.as_mut_ptr() as H) != 0
                {
                    let x = (rect[0] + rect[2]) / 2;
                    let y = (rect[1] + rect[3]) / 2;
                    let point = x as u16 as usize | ((y as u16 as usize) << 16);
                    if view.icon_at(list, point) == Some(w) {
                        SetPropW(
                            frame,
                            crate::wide("Lacksan.Grid.Point").as_ptr(),
                            point as H,
                        );
                    }
                }
                return true;
            }

            if let Some(mut press) = self.0.take() {
                let escape = event == 0x100 && w == 27;
                if !ready
                    || GetCapture() != press.grid
                    || list != press.grid
                    || matches!(
                        event,
                        0x100
                            | 0x104
                            | 0x201
                            | 0x203
                            | 0x204
                            | 0x20a
                            | 0x8085
                            | crate::display::CHANGED
                            | crate::keyboard::native::CLICK
                    )
                {
                    press.clear(frame, view);
                    shelf.drag_status("Drop cancelled");
                    return escape;
                }
                let tick = h == frame && event == 0x113 && w == SCROLL;
                if tick || (h == list && (event == 0x202 || (event == 0x200 && w & 1 != 0))) {
                    if !tick {
                        press.point = l;
                        press.dragging |= moved(press.start, l, press.limits);
                    }
                    let mut client = [0i32; 4];
                    GetClientRect(list, client.as_mut_ptr());
                    let zone = edge(press.point, client[2], client[3], press.spacing);
                    if press.dragging && event != 0x202 {
                        press.steer(frame, zone.unwrap_or(0));
                        if tick {
                            press.tick(frame);
                        }
                    }
                    // Re-hit-test after each step, including a stationary cursor.
                    let remote = if zone.is_none() && press.dragging {
                        peers.iter().find_map(|p| {
                            let destination = p.hit(list, press.point)?;
                            let row = paths.iter().position(|path| *path == p.path)?;
                            Some((row, destination))
                        })
                    } else {
                        None
                    };
                    let next = target(
                        remote
                            .as_ref()
                            .map(|(row, _)| *row)
                            .or_else(|| zone.and_then(|_| view.icon_at(list, press.point))),
                        folder,
                        paths,
                        folders,
                        &press.selection,
                    );
                    if event == 0x202 {
                        // A new visit to the same path also needs a fresh hover.
                        let confirmed = match (&remote, &press.peer_target) {
                            (None, None) => true,
                            (Some((_, now)), Some(before)) => {
                                Arc::ptr_eq(now, before) && press.highlight == next
                            }
                            _ => false,
                        };
                        press.clear(frame, view);
                        if !press.dragging {
                            view.select_icon(list, press.row);
                        } else if let Some(i) = next.filter(|_| confirmed) {
                            let Ok(delivery) = crate::drop_window::Peer::route_drop(
                                peers,
                                press.peer_target,
                                press.selection.len(),
                            ) else {
                                shelf.drag_status("Drop cancelled");
                                return true;
                            };
                            shelf.drop_icons(
                                frame,
                                folder,
                                paths,
                                press.selection,
                                &paths[i],
                                delivery,
                            );
                        } else {
                            shelf.drag_status("Drop cancelled");
                        }
                        return true;
                    }
                    if press.dragging {
                        press.peer_target = remote.map(|(_, target)| target);
                        press.mark(view, next);
                        shelf.drag_status(if next.is_some() && press.peer_target.is_some() {
                            "Copy to open folder"
                        } else if next.is_some() {
                            "Release to copy"
                        } else {
                            "Choose a personal folder"
                        });
                    }
                    self.0 = Some(press);
                    return true;
                }
                self.0 = Some(press);
                return false;
            }

            if !ready || event != 0x201 || h != list || w != 1 || GetCapture() != 0 {
                return false;
            }
            let Some(row) = view.icon_at(list, l).filter(|&i| i < paths.len()) else {
                return false;
            };
            SetFocus(list);
            SetCapture(list);
            if GetCapture() != list {
                return false;
            }
            let mut selection = view.indices(list, paths.len());
            if !selection.contains(&row) {
                view.select_icon(list, row);
                selection = vec![row];
            }
            self.0 = Some(Press {
                grid: list,
                row,
                start: l,
                point: l,
                direction: 0,
                ticks: 0,
                spacing: ((SendMessageW(list, 0x1033, 0, 0) >> 16) as u16 as i32).max(16),
                limits: [GetSystemMetrics(68), GetSystemMetrics(69)],
                selection,
                dragging: false,
                highlight: None,
                peer_target: None,
            });
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_outside_the_grid_never_scrolls_or_drops() {
        for p in [0xffff, 0xffff0000, 80, 100 << 16] {
            assert_eq!(edge(p, 80, 100, 80), None);
        }
        assert_eq!(edge(0, 0, 0, 80), None);
    }
    #[test]
    fn edge_bands_scale_with_icon_pitch_and_leave_a_neutral_zone() {
        let band = |y: usize, h, spacing| edge(y << 16, 80, h, spacing);
        assert_eq!(band(19, 100, 80), Some(-1));
        assert_eq!(band(20, 100, 80), Some(0));
        assert_eq!(band(79, 100, 80), Some(0));
        assert_eq!(band(80, 100, 80), Some(1));
        assert_eq!(band(79, 100, 120), Some(1));
        assert_eq!(band(2, 8, 120), Some(0));
        assert_eq!(band(6, 8, 120), Some(1));
        assert_eq!(band(0, 1, 80), Some(0));
    }
    #[test]
    fn signed_client_points_respect_both_drag_thresholds() {
        let point = |x: i16, y: i16| x as u16 as usize | ((y as u16 as usize) << 16);
        assert!(!moved(point(1, 2), point(-2, -3), [4, 6]));
        assert!(moved(point(1, 2), point(-3, 2), [4, 6]));
        assert!(moved(point(1, 2), point(1, 8), [4, 6]));
        assert!(!moved(0, 0, [0, 0]));
    }
    #[test]
    fn only_unselected_direct_personal_folders_accept_drops() {
        let root = Path::new("Personal");
        let paths = [
            root.join("file"),
            root.join("A"),
            root.join("B"),
            PathBuf::from("Public/C"),
            root.join("B/nested"),
        ];
        let folders = paths[1..].iter().cloned().collect();
        for row in [None, Some(0), Some(1), Some(3), Some(4), Some(5)] {
            assert_eq!(target(row, root, &paths, &folders, &[0, 1]), None);
        }
        assert_eq!(target(Some(2), root, &paths, &folders, &[0, 1]), Some(2));
    }
}
