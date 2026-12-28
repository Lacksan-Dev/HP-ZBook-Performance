// The sorted table owns the original paths. Folding names affects lookup only.
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    key: String,
    pub label: String,
    pub path: PathBuf,
}

#[derive(Default, PartialEq, Eq)]
pub struct Programs(Vec<Entry>);

impl Programs {
    pub fn build(paths: Vec<PathBuf>) -> Self {
        let mut rows: Vec<_> = paths
            .into_iter()
            .map(|path| {
                let label = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                Entry {
                    key: label.to_lowercase(),
                    label,
                    path,
                }
            })
            .collect();
        rows.sort_unstable_by(|a, b| a.key.cmp(&b.key).then(a.path.cmp(&b.path)));
        rows.dedup_by(|a, b| a.path == b.path);
        for i in 0..rows.len() {
            if (i > 0 && rows[i - 1].key == rows[i].key)
                || (i + 1 < rows.len() && rows[i + 1].key == rows[i].key)
            {
                rows[i].label = format!(
                    "{}  ({})",
                    rows[i].label,
                    rows[i]
                        .path
                        .parent()
                        .unwrap_or(std::path::Path::new(""))
                        .display()
                );
            }
        }
        Self(rows)
    }
    // Only a previously empty result set may auto-select its first arrival.
    pub fn selection_after(&self, query: &str, selected: usize, next: &Self) -> Option<usize> {
        let old = self.matches(query);
        let new = next.matches(query);
        if old.is_empty() {
            return (!new.is_empty()).then_some(0);
        }
        let target = &old.get(selected)?.path;
        new.iter().position(|row| &row.path == target)
    }
    pub fn matches(&self, query: &str) -> &[Entry] {
        let prefix = query.trim().to_lowercase();
        let start = self.0.partition_point(|row| row.key < prefix);
        let tail = &self.0[start..];
        let len = tail.partition_point(|row| row.key.starts_with(&prefix));
        &tail[..len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_path_survives_reordering_but_never_moves_to_a_different_target() {
        let old = Programs::build(vec!["A/Tool.lnk".into(), "B/Tool.lnk".into()]);
        let next = Programs::build(vec![
            "0/Tool.lnk".into(),
            "B/Tool.lnk".into(),
            "A/Tool.lnk".into(),
        ]);
        assert_eq!(old.selection_after("To", 1, &next), Some(2));
        assert_eq!(next.selection_after("To", 0, &old), None);
        assert_eq!(next.selection_after("To", usize::MAX, &old), None);
        assert_eq!(
            Programs::default().selection_after("To", usize::MAX, &old),
            Some(0)
        );
        assert_eq!(old.selection_after("Missing", 0, &next), None);
    }
    #[test]
    fn prefix_matches_linear_filter() {
        let mut paths: Vec<_> = (0..2048)
            .map(|i| PathBuf::from(format!("Suite {i:04}.lnk")))
            .collect();
        paths.extend(
            [
                "東京駅.lnk",
                "東京.lnk",
                "🍚.lnk",
                "アルバム.lnk",
                "Café.lnk",
                "中文.lnk",
            ]
            .map(PathBuf::from),
        );
        let index = Programs::build(paths);
        for q in [
            "",
            "S",
            "suite 1",
            "SUITE 007",
            " 東 ",
            "東京",
            "東京駅",
            "🍚",
            "アル",
            "CAFÉ",
            "中",
            "z",
            "Suite 9999",
        ] {
            let got: Vec<_> = index.matches(q).iter().map(|e| &e.path).collect();
            let expected: Vec<_> = index
                .0
                .iter()
                .filter(|e| e.key.starts_with(&q.trim().to_lowercase()))
                .map(|e| &e.path)
                .collect();
            assert_eq!(got, expected);
        }
    }
    #[test]
    fn duplicates_keep_distinct_targets() {
        let a = PathBuf::from("User/Tools.lnk");
        let b = PathBuf::from("Common/Tools.lnk");
        let index = Programs::build(vec![a.clone(), b.clone(), a.clone()]);
        let result = index.matches("to");
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].path, b);
        assert_eq!(result[1].path, a);
        assert_ne!(result[0].label, result[1].label);
    }
    #[test]
    fn refresh_drops_stale_target() {
        let mut catalog = Programs::build(vec!["Old.lnk".into()]);
        assert_eq!(catalog.matches("old").len(), 1);
        catalog = Programs::build(vec![]);
        assert!(catalog.matches("old").is_empty());
        assert!(catalog.matches("").is_empty());
    }
}
