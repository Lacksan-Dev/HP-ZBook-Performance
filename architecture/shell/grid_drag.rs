// Copy within a single opt-in fixture grid. Never exchange shell data objects.
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

fn moved(origin: usize, point: usize, limits: [i32; 2]) -> bool {
    [0, 16].into_iter().zip(limits).any(|(shift, limit)| {
        let delta = (origin >> shift) as i16 as i32 - (point >> shift) as i16 as i32;
        delta.abs() >= limit.max(1)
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
    use crate::{virtual_list::View, GetCapture, SetFocus, Shelf, H};
    #[link(name = "user32")]
    extern "system" {
        fn SetCapture(h: H) -> H;
        fn ReleaseCapture() -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
    }

    struct Press {
        grid: H,
        row: usize,
        start: usize,
        limits: [i32; 2],
        selection: Vec<usize>,
        dragging: bool,
        highlight: Option<usize>,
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
        unsafe fn clear(&mut self, view: &View) {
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
                    press.clear(view);
                    shelf.drag_status("Drop cancelled");
                    return escape;
                }
                if h == list && (event == 0x202 || (event == 0x200 && w & 1 != 0)) {
                    press.dragging |= moved(press.start, l, press.limits);
                    let next = target(
                        view.icon_at(list, l),
                        folder,
                        paths,
                        folders,
                        &press.selection,
                    );
                    if event == 0x202 {
                        press.clear(view);
                        if !press.dragging {
                            view.select_icon(list, press.row);
                        } else if let Some(i) = next {
                            shelf.drop_icons(frame, folder, paths, press.selection, &paths[i]);
                        } else {
                            shelf.drag_status("Drop cancelled");
                        }
                        return true;
                    }
                    if press.dragging {
                        press.mark(view, next);
                        shelf.drag_status(if next.is_some() {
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
                limits: [GetSystemMetrics(68), GetSystemMetrics(69)],
                selection,
                dragging: false,
                highlight: None,
            });
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
