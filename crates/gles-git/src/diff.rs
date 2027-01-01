use imara_diff::{Algorithm, Diff, InternedInput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Equal,
    Delete,
    Insert,
    Replace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub old_text: String,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub rel_path: String,
    pub old_label: String,
    pub new_label: String,
    pub rows: Vec<DiffRow>,
    pub additions: usize,
    pub deletions: usize,
}

pub fn compute_diff(
    rel_path: &str,
    old_label: &str,
    new_label: &str,
    old_text: &str,
    new_text: &str,
) -> FileDiff {
    let old_norm = old_text.replace("\r\n", "\n");
    let new_norm = new_text.replace("\r\n", "\n");
    let old_lines: Vec<&str> = old_norm.lines().collect();
    let new_lines: Vec<&str> = new_norm.lines().collect();

    let input = InternedInput::new(old_norm.as_str(), new_norm.as_str());
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);

    let mut rows = Vec::new();
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    let mut additions = 0usize;
    let mut deletions = 0usize;

    for hunk in diff.hunks() {
        let before_start = hunk.before.start as usize;
        let after_start = hunk.after.start as usize;
        while old_pos < before_start && new_pos < after_start {
            rows.push(DiffRow {
                kind: DiffKind::Equal,
                old_line: Some(old_pos + 1),
                new_line: Some(new_pos + 1),
                old_text: old_lines.get(old_pos).copied().unwrap_or("").to_string(),
                new_text: new_lines.get(new_pos).copied().unwrap_or("").to_string(),
            });
            old_pos += 1;
            new_pos += 1;
        }

        let before_end = hunk.before.end as usize;
        let after_end = hunk.after.end as usize;
        let del_count = before_end.saturating_sub(before_start);
        let add_count = after_end.saturating_sub(after_start);
        deletions += del_count;
        additions += add_count;

        let paired = del_count.min(add_count);
        for i in 0..paired {
            rows.push(DiffRow {
                kind: DiffKind::Replace,
                old_line: Some(before_start + i + 1),
                new_line: Some(after_start + i + 1),
                old_text: old_lines
                    .get(before_start + i)
                    .copied()
                    .unwrap_or("")
                    .to_string(),
                new_text: new_lines
                    .get(after_start + i)
                    .copied()
                    .unwrap_or("")
                    .to_string(),
            });
        }
        for i in paired..del_count {
            rows.push(DiffRow {
                kind: DiffKind::Delete,
                old_line: Some(before_start + i + 1),
                new_line: None,
                old_text: old_lines
                    .get(before_start + i)
                    .copied()
                    .unwrap_or("")
                    .to_string(),
                new_text: String::new(),
            });
        }
        for i in paired..add_count {
            rows.push(DiffRow {
                kind: DiffKind::Insert,
                old_line: None,
                new_line: Some(after_start + i + 1),
                old_text: String::new(),
                new_text: new_lines
                    .get(after_start + i)
                    .copied()
                    .unwrap_or("")
                    .to_string(),
            });
        }
        old_pos = before_end;
        new_pos = after_end;
    }

    while old_pos < old_lines.len() || new_pos < new_lines.len() {
        rows.push(DiffRow {
            kind: DiffKind::Equal,
            old_line: (old_pos < old_lines.len()).then_some(old_pos + 1),
            new_line: (new_pos < new_lines.len()).then_some(new_pos + 1),
            old_text: old_lines.get(old_pos).copied().unwrap_or("").to_string(),
            new_text: new_lines.get(new_pos).copied().unwrap_or("").to_string(),
        });
        old_pos += 1;
        new_pos += 1;
    }

    FileDiff {
        rel_path: rel_path.to_string(),
        old_label: old_label.to_string(),
        new_label: new_label.to_string(),
        rows,
        additions,
        deletions,
    }
}
