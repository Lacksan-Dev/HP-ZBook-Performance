// Synthetic window switcher. Preserve most-recent-first order while
// excluding hidden windows. Compare rebuilding views with incremental updates.
use std::{hint::black_box, time::Instant};
#[derive(Clone)]
struct Window {
    stamp: usize,
    visible: bool,
}
fn snapshot(windows: &[Window]) -> Vec<usize> {
    let mut ids: Vec<_> = (0..windows.len())
        .filter(|&id| windows[id].visible)
        .collect();
    ids.sort_unstable_by_key(|&id| std::cmp::Reverse(windows[id].stamp));
    ids
}
fn update(order: &mut Vec<usize>, id: usize, visible: bool) {
    if let Some(pos) = order.iter().position(|&x| x == id) {
        order.remove(pos);
    }
    if visible {
        order.insert(0, id);
    }
}
fn replay(
    n: usize,
    events: &[(usize, bool)],
    incremental: bool,
) -> (u128, u128, usize, Vec<Vec<usize>>) {
    let mut windows: Vec<_> = (0..n)
        .map(|stamp| Window {
            stamp,
            visible: true,
        })
        .collect();
    let mut outputs = Vec::with_capacity(events.len());
    let start = Instant::now();
    let mut order = if incremental {
        snapshot(&windows)
    } else {
        Vec::new()
    };
    let build = start.elapsed().as_nanos();
    let start = Instant::now();
    for (i, &(id, visible)) in events.iter().enumerate() {
        windows[id] = Window {
            stamp: n + i,
            visible,
        };
        if incremental {
            update(&mut order, id, visible);
            outputs.push(order.clone());
        } else {
            outputs.push(snapshot(&windows));
        }
    }
    let duration = start.elapsed().as_nanos();
    (
        build,
        duration,
        order.capacity() * std::mem::size_of::<usize>(),
        black_box(outputs),
    )
}
fn main() {
    let n = std::env::args().nth(1).unwrap().parse::<usize>().unwrap();
    assert!((1..=4096).contains(&n));
    let events: Vec<_> = (0..96)
        .map(|i| ((i * 31 + i / 3) % n, i % 5 != 0))
        .collect();
    for trial in 0..22 {
        let a = || replay(n, &events, false);
        let b = || replay(n, &events, true);
        let (base, candidate) = if trial % 2 == 0 {
            (a(), b())
        } else {
            let v = b();
            (a(), v)
        };
        assert_eq!(base.3, candidate.3);
        println!(
            "{trial},{},{},{},{},{}",
            candidate.0,
            base.1,
            candidate.1,
            events.len(),
            candidate.2
        );
    }
}
#[test]
fn parity() {
    for n in [1, 3, 64] {
        let events = [(0, false), (0, false), (0, true), (n - 1, true), (0, true)];
        assert_eq!(replay(n, &events, true).3, replay(n, &events, false).3);
    }
}
