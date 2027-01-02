// Recompute from logical units on every pass, never from rounded child positions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxPx {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl BoxPx {
    pub fn fit(self, work: Self) -> Self {
        let w = self.w.min(work.w);
        let h = self.h.min(work.h);
        Self {
            x: self.x.clamp(work.x, work.x + work.w - w),
            y: self.y.clamp(work.y, work.y + work.h - h),
            w,
            h,
        }
    }
}

pub fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi.clamp(96, 768) as i32 + 48) / 96
}

pub struct Layout {
    pub tools: [BoxPx; 7],
    pub tasks: [BoxPx; 6],
    pub search: BoxPx,
    pub label: BoxPx,
    pub address: BoxPx,
    pub status: BoxPx,
    pub content: BoxPx,
    pub spacing: (i32, i32),
}

impl Layout {
    // Keep the destination separate from file rows, even with the drawer open.
    pub fn split_drop_strip(&mut self, dpi: u32) -> BoxPx {
        let full = self.content;
        let height = px(30, dpi).min((full.h / 2).max(1));
        let used = (height + px(6, dpi)).min((full.h - 1).max(0));
        self.content.y += used;
        self.content.h -= used;
        BoxPx { h: height, ..full }
    }

    pub fn settings_row(&mut self, dpi: u32) -> [BoxPx; 4] {
        let full = self.content;
        let gap = px(6, dpi);
        let h = px(30, dpi);
        let w = ((full.w - px(370, dpi)) / 2).clamp(px(98, dpi), px(120, dpi));
        self.content.h = (full.h - h - gap).max(1);
        let reset = BoxPx {
            x: full.x + full.w - w,
            y: full.y + full.h - h,
            w,
            h,
        };
        let save = BoxPx {
            x: reset.x - w - gap,
            ..reset
        };
        let contrast = BoxPx {
            x: full.x,
            w: px(132, dpi),
            ..reset
        };
        let start = contrast.x + contrast.w + gap;
        let status = BoxPx {
            x: start,
            w: (save.x - gap - start).max(1),
            ..reset
        };
        [contrast, status, save, reset]
    }

    // Reserve space from the current content rectangle. The same task row
    // stays available while reading alerts or interacting with the folder.
    pub fn split_notifications(&mut self, dpi: u32) -> (BoxPx, BoxPx, [BoxPx; 4]) {
        let full = self.content;
        let gap = px(6, dpi);
        let panel = (full.h / 2).clamp(px(68, dpi), px(218, dpi)).min(full.h);
        self.content.h = (full.h - panel - gap).max(1);
        let y = full.y + full.h - panel;
        let h = px(30, dpi).min((panel / 2).max(1));
        // Reserve room for the checkbox glyph and label at minimum width.
        let action = ((full.w - 4 * gap) / 7).max(1);
        let quiet = BoxPx {
            x: full.x + full.w - 5 * action - 3 * gap,
            y,
            w: 2 * action,
            h,
        };
        let label = BoxPx {
            x: full.x,
            y,
            w: (quiet.x - gap - full.x).max(1),
            h,
        };
        let buttons = std::array::from_fn(|i| {
            if i == 0 {
                quiet
            } else {
                BoxPx {
                    x: quiet.x + quiet.w + gap + (i as i32 - 1) * (action + gap),
                    y,
                    w: action,
                    h,
                }
            }
        });
        let list = BoxPx {
            y: y + h + gap,
            h: (panel - h - gap).max(1),
            ..full
        };
        (label, list, buttons)
    }

    pub fn new(width: i32, height: i32, dpi: u32, input: bool) -> Self {
        let scale = |n| px(n, dpi);
        let x = scale(12);
        let w = (width - 2 * x).max(1);
        let gap = scale(6);
        let row = |i: usize, count: i32, y| {
            let edge = |k| (w + gap) * k / count;
            let n = i as i32;
            BoxPx {
                x: x + edge(n),
                y,
                w: (edge(n + 1) - edge(n) - gap).max(1),
                h: scale(38),
            }
        };
        let tasks_y = height - scale(50);
        let field = BoxPx {
            x,
            y: scale(58),
            w,
            h: scale(30),
        };
        let status_width = scale(184).min(w / 2);
        let status = if input {
            BoxPx {
                x: x + w - status_width,
                w: status_width,
                ..field
            }
        } else {
            field
        };
        let search = BoxPx {
            w: (w - status_width - gap).max(1),
            ..field
        };
        let label = BoxPx {
            w: scale(88),
            ..search
        };
        let address = BoxPx {
            x: x + label.w,
            w: (search.w - label.w).max(1),
            ..search
        };
        let top = scale(96);
        let content = BoxPx {
            x,
            y: top,
            w,
            h: (tasks_y - scale(8) - top).max(1),
        };
        // Reserve the scrollbar before dividing the remaining horizontal slack.
        let usable = (w - scale(24)).max(1);
        let columns = (usable / scale(112)).max(1);
        Self {
            tools: std::array::from_fn(|i| row(i, 7, scale(10))),
            tasks: std::array::from_fn(|i| row(i, 6, tasks_y)),
            search,
            label,
            address,
            status,
            content,
            spacing: (usable / columns, scale(84)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scaled_edges_and_gaps_stay_inside_client() {
        for dpi in [96, 120, 144, 168, 192, 240, 288, 384] {
            for width in [592, 844, 1291, 1920] {
                for input in [true, false] {
                    let w = px(width, dpi);
                    let h = px(310, dpi);
                    let l = Layout::new(w, h, dpi, input);
                    for row in [&l.tools[..], &l.tasks[..]] {
                        assert_eq!(row[0].x, px(12, dpi));
                        assert!(row
                            .windows(2)
                            .all(|a| a[0].x + a[0].w + px(6, dpi) == a[1].x));
                        let last = row.last().unwrap();
                        assert_eq!(last.x + last.w, w - px(12, dpi));
                    }
                    assert!(l.tools[0].y + l.tools[0].h <= l.search.y);
                    assert_eq!(l.label.x + l.label.w, l.address.x);
                    assert_eq!(l.status.x + l.status.w, w - px(12, dpi));
                    assert!(l.status.y + l.status.h < l.content.y);
                    if input {
                        assert!(l.address.w >= px(280, dpi));
                        assert_eq!(l.address.x + l.address.w + px(6, dpi), l.status.x);
                        assert_eq!(l.search.x + l.search.w + px(6, dpi), l.status.x);
                    } else {
                        assert_eq!(l.status.w, l.content.w);
                    }
                    assert!(
                        l.content.y
                            >= if input {
                                l.search.y + l.search.h
                            } else {
                                l.search.y
                            }
                    );
                    assert!(l.content.y + l.content.h < l.tasks[0].y);
                    assert!(l.tasks[0].y + l.tasks[0].h < h);
                    assert!(l.spacing.0 >= px(112, dpi) && l.spacing.1 == px(84, dpi));
                }
            }
        }
    }
    #[test]
    fn drop_strip_leaves_room_for_files_at_minimum_size() {
        for dpi in [96, 120, 144, 192, 288, 384] {
            for drawer in [false, true] {
                let mut l = Layout::new(px(592, dpi), px(310, dpi), dpi, true);
                if drawer {
                    l.settings_row(dpi);
                    l.split_notifications(dpi);
                }
                let before = l.content;
                let strip = l.split_drop_strip(dpi);
                assert!(strip.y > l.address.y + l.address.h);
                assert!(strip.y + strip.h <= l.content.y);
                assert_eq!(before.y + before.h, l.content.y + l.content.h);
                assert!(l.content.h >= px(16, dpi));
            }
        }
    }

    #[test]
    fn drawer_avoids_content_and_taskbar_at_each_scale() {
        for dpi in [96, 120, 144, 192, 288, 384] {
            for input in [true, false] {
                for (w, h) in [(592, 310), (844, 540), (1920, 1080)] {
                    let mut layout = Layout::new(px(w, dpi), px(h, dpi), dpi, input);
                    let (title, list, buttons) = layout.split_notifications(dpi);
                    assert!(layout.content.y + layout.content.h < title.y);
                    assert!(title.x + title.w < buttons[0].x);
                    assert!(buttons.windows(2).all(|b| b[0].x + b[0].w < b[1].x));
                    assert!(buttons[0].w >= px(148, dpi));
                    assert_eq!(buttons[3].x + buttons[3].w, list.x + list.w);
                    assert!(title.y + title.h < list.y && list.h >= px(32, dpi));
                    assert!(list.y + list.h < layout.tasks[0].y);
                }
            }
        }
    }

    #[test]
    fn settings_fit_with_alerts_at_minimum_size() {
        for dpi in [96, 120, 144, 168, 192, 288, 384] {
            let mut layout = Layout::new(px(592, dpi), px(310, dpi), dpi, true);
            let row = layout.settings_row(dpi);
            let (heading, list, _) = layout.split_notifications(dpi);
            assert!(layout.content.h >= px(44, dpi));
            assert!(layout.content.y + layout.content.h < heading.y);
            assert!(list.h >= px(31, dpi) && list.y + list.h < row[0].y);
            assert!(row[0].w >= px(132, dpi));
            assert!(row[1].w >= px(216, dpi));
            assert!(row[2].w >= px(98, dpi));
            assert!(row.windows(2).all(|a| a[0].x + a[0].w < a[1].x));
            assert_eq!(row[3].x + row[3].w, list.x + list.w);
            assert!(row[3].y + row[3].h < layout.tasks[0].y);
        }
    }

    #[test]
    fn negative_monitor_and_oversized_suggestion() {
        let work = BoxPx {
            x: -1280,
            y: -50,
            w: 1280,
            h: 760,
        };
        let proposed = BoxPx {
            x: -450,
            y: -80,
            w: 860,
            h: 1210,
        };
        let fitted = proposed.fit(work);
        assert_eq!(
            fitted,
            BoxPx {
                x: -860,
                y: -50,
                w: 860,
                h: 760
            }
        );
        assert_eq!(fitted.fit(work), fitted);
    }
}
