// Compare ordered prefix results, including duplicates. Paths stay on the PC.
use std::{hint::black_box, time::Instant};
type Catalog = Vec<String>;
const LIMIT: usize = 10;
struct Index {
    order: Vec<usize>,
    cuts: Vec<usize>,
    bits: u32,
}
fn key(s: &str, bits: u32) -> usize {
    let b = s.as_bytes();
    let v = u16::from_be_bytes([*b.first().unwrap_or(&0), *b.get(1).unwrap_or(&0)]);
    (v as usize) >> (16 - bits)
}
impl Index {
    fn build(rows: &Catalog, bits: u32) -> Self {
        let mut order: Vec<_> = (0..rows.len()).collect();
        order.sort_unstable_by(|&i, &j| rows[i].cmp(&rows[j]).then(i.cmp(&j)));
        let mut cuts = vec![0; (1 << bits) + 1];
        for &i in &order {
            cuts[key(&rows[i], bits) + 1] += 1;
        }
        for i in 1..cuts.len() {
            cuts[i] += cuts[i - 1];
        }
        Self { order, cuts, bits }
    }
    fn find(&self, rows: &Catalog, q: &str) -> Vec<usize> {
        let k = key(q, self.bits);
        let range = if q.len() * 8 < self.bits as usize {
            &self.order[..]
        } else {
            &self.order[self.cuts[k]..self.cuts[k + 1]]
        };
        let pos = range.partition_point(|&i| rows[i].as_str() < q);
        range[pos..]
            .iter()
            .copied()
            .take_while(|&i| rows[i].starts_with(q))
            .take(LIMIT)
            .collect()
    }
}
fn scan(rows: &Catalog, q: &str) -> Vec<usize> {
    let mut v: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.starts_with(q).then_some(i))
        .collect();
    v.sort_unstable_by(|&i, &j| rows[i].cmp(&rows[j]).then(i.cmp(&j)));
    v.truncate(LIMIT);
    v
}
fn fixture(n: usize) -> (Catalog, Catalog) {
    let labels = [
        "office", "edge", "photos", "code", "zoom", "東京", "notes", "music", "excel", "media",
        "alpha", "terminal", "tools", "video", "studio", "calc",
    ];
    let rows: Catalog = (0..n)
        .map(|i| format!("{} {:05}", labels[i % 16], i * 7919 % 100003))
        .collect();
    let queries = (0..96)
        .map(|i| match i % 6 {
            0 => "missing".into(),
            1 => labels[i % 16].chars().next().unwrap().to_string(),
            2 => labels[i % 16].into(),
            3 => rows[i * 127 % n].clone(),
            4 => "東京".into(),
            _ => format!("{} {}", labels[i % 16], i % 10),
        })
        .collect();
    (rows, queries)
}
fn timed<F: Fn(&str) -> Vec<usize>>(queries: &Catalog, find: F) -> u128 {
    let t = Instant::now();
    for q in queries {
        black_box(find(black_box(q)));
    }
    t.elapsed().as_nanos()
}
fn bench(n: usize, bits: u32) {
    let (rows, qs) = fixture(n);
    let idx = Index::build(&rows, bits);
    for q in &qs {
        assert_eq!(scan(&rows, q), idx.find(&rows, q));
    }
    for trial in 0..22 {
        let t = Instant::now();
        let idx = Index::build(black_box(&rows), bits);
        let build = t.elapsed().as_nanos();
        let a = || timed(&qs, |q| scan(&rows, q));
        let b = || timed(&qs, |q| idx.find(&rows, q));
        let (base, candidate) = if trial % 2 == 0 {
            (a(), b())
        } else {
            let v = b();
            (a(), v)
        };
        println!(
            "{trial},{build},{base},{candidate},{},{}",
            qs.len(),
            (idx.order.capacity() + idx.cuts.capacity()) * std::mem::size_of::<usize>()
        );
    }
}
#[cfg(windows)]
fn launch() {
    use std::{
        io::{self, Write},
        os::windows::ffi::OsStrExt,
        path::PathBuf,
    };
    fn collect(root: PathBuf, paths: &mut Vec<PathBuf>, depth: u8) {
        if depth == 0 {
            return;
        }
        if let Ok(dir) = root.read_dir() {
            for item in dir.flatten() {
                let Ok(kind) = item.file_type() else { continue };
                let p = item.path();
                if kind.is_dir() {
                    collect(p, paths, depth - 1)
                } else if kind.is_file()
                    && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                {
                    paths.push(p)
                }
            }
        }
    }
    let mut paths = vec![];
    for k in ["APPDATA", "ProgramData"] {
        if let Some(dir) = std::env::var_os(k) {
            collect(
                PathBuf::from(dir).join(r"Microsoft\Windows\Start Menu\Programs"),
                &mut paths,
                12,
            )
        }
    }
    let rows = paths
        .iter()
        .map(|p| p.file_stem().unwrap().to_string_lossy().to_lowercase())
        .collect();
    let idx = Index::build(&rows, 0);
    loop {
        print!("Shortcut prefix (empty exits)> ");
        io::stdout().flush().unwrap();
        let mut q = String::new();
        io::stdin().read_line(&mut q).unwrap();
        if q.trim().is_empty() {
            break;
        }
        let matches = idx.find(&rows, &q.trim().to_lowercase());
        for (j, &i) in matches.iter().enumerate() {
            println!("{}  {}", j + 1, paths[i].display());
        }
        if matches.is_empty() {
            continue;
        }
        print!("Number to open, Enter to skip> ");
        io::stdout().flush().unwrap();
        let mut s = String::new();
        io::stdin().read_line(&mut s).unwrap();
        if let Ok(j) = s.trim().parse::<usize>() {
            if let Some(&i) = matches.get(j.wrapping_sub(1)) {
                #[link(name = "shell32")]
                extern "system" {
                    fn ShellExecuteW(
                        hwnd: isize,
                        verb: *const u16,
                        file: *const u16,
                        args: *const u16,
                        dir: *const u16,
                        show: i32,
                    ) -> isize;
                }
                let file: Vec<u16> = paths[i].as_os_str().encode_wide().chain([0]).collect();
                let null = std::ptr::null();
                // A selected local shortcut, NUL terminated and alive through the call.
                if unsafe { ShellExecuteW(0, null, file.as_ptr(), null, null, 1) } <= 32 {
                    eprintln!("Launch failed")
                }
            }
        }
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    #[cfg(windows)]
    if args.len() == 1 {
        return launch();
    }
    assert!(
        args.len() == 4 && args[1] == "bench",
        "usage: launcher bench ROWS BITS"
    );
    let n = args[2].parse().unwrap();
    let bits = args[3].parse().unwrap();
    assert!((1..=100000).contains(&n) && bits <= 16);
    bench(n, bits)
}
#[test]
fn parity() {
    let mut rows = fixture(257).0;
    rows.extend(["", "a", "ab", "ab", "東京", "🍚", "a\0"].map(String::from));
    for bits in [0, 4, 8, 12, 16] {
        let idx = Index::build(&rows, bits);
        for q in rows
            .iter()
            .map(String::as_str)
            .chain(["", "a", "東", "🍚", "absent", "z"])
        {
            assert_eq!(scan(&rows, q), idx.find(&rows, q));
        }
    }
    let empty = vec![];
    assert!(Index::build(&empty, 8).find(&empty, "").is_empty());
}
