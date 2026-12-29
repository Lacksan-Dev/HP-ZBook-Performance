// A work rectangle identifies a layout slot, without storing device names.
// Re-enumerate on each command so detached monitors cannot be selected.
use super::geometry::BoxPx;

// Each prior slot can be reused once. Reserve all exact matches before
// pairing resized or displaced work areas by their top-left coordinates.
pub fn assign(old: &[BoxPx], next: &[BoxPx]) -> Vec<Option<usize>> {
    let mut used = vec![false; old.len()];
    let mut result = vec![None; next.len()];
    for pass in 0..3 {
        for (area, slot) in next.iter().zip(&mut result) {
            if slot.is_some() {
                continue;
            }
            let candidate = old
                .iter()
                .enumerate()
                .filter(|(i, prior)| {
                    !used[*i]
                        && match pass {
                            0 => *prior == area,
                            1 => prior.x == area.x && prior.y == area.y,
                            _ => true,
                        }
                })
                .min_by_key(|(_, prior)| {
                    u64::from(area.x.abs_diff(prior.x)) + u64::from(area.y.abs_diff(prior.y))
                });
            if let Some((i, _)) = candidate {
                used[i] = true;
                *slot = Some(i);
            }
        }
    }
    result
}

#[derive(Default)]
pub struct Placements {
    slots: Vec<(BoxPx, Option<BoxPx>)>,
}

impl Placements {
    pub fn cycle(
        &mut self,
        frame: BoxPx,
        current: BoxPx,
        mut work: Vec<BoxPx>,
        reverse: bool,
    ) -> Option<BoxPx> {
        work.retain(|area| area.w > 0 && area.h > 0);
        work.sort_unstable_by_key(|a| (a.x, a.y, a.w, a.h));
        work.dedup();
        // The topology can change between MonitorFromRect and enumeration.
        let source = work.iter().position(|area| *area == current)?;
        if self.slots.iter().map(|s| s.0).ne(work.iter().copied()) {
            self.slots = work.into_iter().map(|area| (area, None)).collect();
        }
        self.slots[source].1 = Some(frame.fit(current));
        let n = self.slots.len();
        let dest = if reverse {
            (source + n - 1) % n
        } else {
            (source + 1) % n
        };
        let (area, saved) = self.slots[dest];
        let target = saved.unwrap_or_else(|| BoxPx {
            x: area.x + (area.w - frame.w).max(0) / 2,
            y: area.y + (area.h - frame.h).max(0) / 2,
            ..frame
        });
        Some(target.fit(area))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: BoxPx = BoxPx {
        x: -1280,
        y: -200,
        w: 1280,
        h: 960,
    };
    const MAIN: BoxPx = BoxPx {
        x: 0,
        y: 40,
        w: 1920,
        h: 1040,
    };
    const SMALL: BoxPx = BoxPx {
        x: 1920,
        y: 0,
        w: 800,
        h: 600,
    };
    const FRAME: BoxPx = BoxPx {
        x: 132,
        y: 78,
        w: 976,
        h: 712,
    };

    #[test]
    fn insertion_removal_and_reconnect_keep_surviving_slots() {
        assert_eq!(assign(&[MAIN], &[LEFT, MAIN]), [None, Some(0)]);
        assert_eq!(
            assign(&[LEFT, MAIN, SMALL], &[MAIN, SMALL]),
            [Some(1), Some(2)]
        );
        assert_eq!(
            assign(&[MAIN, SMALL], &[LEFT, MAIN, SMALL]),
            [None, Some(0), Some(1)]
        );
    }

    #[test]
    fn resize_reserves_same_origin_before_matching_displaced_frames() {
        let resized = BoxPx { w: 1600, ..MAIN };
        let shifted = BoxPx { x: -10, ..LEFT };
        assert_eq!(
            assign(&[LEFT, MAIN], &[shifted, resized]),
            [Some(0), Some(1)]
        );
        assert_eq!(
            assign(&[MAIN], &[LEFT, resized, SMALL]),
            [None, Some(0), None]
        );
        assert_eq!(assign(&[LEFT, SMALL], &[shifted]), [Some(0)]);
    }

    #[test]
    fn cycle_wraps_in_both_directions_and_remembers_resizes() {
        let mut p = Placements::default();
        let areas = vec![MAIN, SMALL, LEFT, MAIN];
        let b = p.cycle(FRAME, MAIN, areas.clone(), false).unwrap();
        assert_eq!(b, SMALL);
        let c = p.cycle(b, SMALL, areas.clone(), false).unwrap();
        assert_eq!(
            c,
            BoxPx {
                x: -1040,
                y: -20,
                w: 800,
                h: 600
            }
        );
        let resized = BoxPx {
            x: -1234,
            y: -150,
            w: 720,
            h: 460,
        };
        assert_eq!(p.cycle(resized, LEFT, areas.clone(), false), Some(FRAME));
        assert_eq!(p.cycle(FRAME, MAIN, areas.clone(), true), Some(resized));
        assert_eq!(p.cycle(resized, LEFT, areas, true), Some(SMALL));
    }

    #[test]
    fn changed_layout_discards_stale_slots_and_rejects_incomplete_snapshots() {
        let mut p = Placements::default();
        let a = p.cycle(FRAME, MAIN, vec![MAIN, LEFT], false).unwrap();
        assert_eq!(p.cycle(a, LEFT, vec![MAIN], false), None);
        assert_eq!(p.cycle(a, LEFT, vec![], true), None);
        let changed = BoxPx {
            y: 0,
            h: 860,
            ..LEFT
        };
        let new_frame = p.cycle(a, changed, vec![MAIN, changed], false).unwrap();
        assert_eq!(
            new_frame,
            BoxPx {
                x: 472,
                y: 204,
                ..FRAME
            }
        );
        assert_eq!(p.cycle(a, MAIN, vec![MAIN], false), Some(a.fit(MAIN)));
    }

    #[test]
    fn one_monitor_repairs_out_of_bounds_and_preserves_valid_placement() {
        let mut p = Placements::default();
        assert_eq!(p.cycle(FRAME, MAIN, vec![MAIN], true), Some(FRAME));
        let lost = BoxPx {
            x: -1600,
            y: -300,
            ..FRAME
        };
        let repaired = p.cycle(lost, MAIN, vec![MAIN], false).unwrap();
        assert_eq!(
            repaired,
            BoxPx {
                x: 0,
                y: 40,
                ..FRAME
            }
        );
        assert_eq!(repaired.fit(MAIN), repaired);
    }
}
