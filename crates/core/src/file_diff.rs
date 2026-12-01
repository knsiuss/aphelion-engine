/// Computes a compact, lossless line-level unified hunk when a previously read file is modified.
/// Returns `None` if the diff is not substantially smaller than the full file (`< 75%` bytes).
pub fn compute_compact_file_diff(path: &str, prev: &str, curr: &str) -> Option<String> {
    if curr.len() < 256 || prev == curr {
        return None;
    }
    let old_lines: Vec<&str> = prev.lines().collect();
    let new_lines: Vec<&str> = curr.lines().collect();
    if old_lines.len() < 8 || new_lines.len() < 8 {
        return None;
    }

    let min_len = old_lines.len().min(new_lines.len());
    let mut prefix = 0usize;
    while prefix < min_len && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < (min_len - prefix)
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_end = old_lines.len() - suffix;
    let new_end = new_lines.len() - suffix;
    let changed_new = new_end.saturating_sub(prefix);
    if changed_new * 2 >= new_lines.len() {
        return None;
    }

    let ctx_before = prefix.saturating_sub(2);
    let ctx_after_new = (new_end + 2).min(new_lines.len());
    let ctx_after_old = (old_end + 2).min(old_lines.len());

    let mut out = Vec::new();
    out.push(format!(
        "[File {path} modified since prior read; {} lines total]",
        new_lines.len()
    ));
    out.push(format!(
        "@@ -{},{} +{},{} @@",
        ctx_before + 1,
        ctx_after_old.saturating_sub(ctx_before),
        ctx_before + 1,
        ctx_after_new.saturating_sub(ctx_before)
    ));
    for line in &new_lines[ctx_before..prefix] {
        out.push(format!(" {line}"));
    }
    for line in &old_lines[prefix..old_end] {
        out.push(format!("-{line}"));
    }
    for line in &new_lines[prefix..new_end] {
        out.push(format!("+{line}"));
    }
    for line in &new_lines[new_end..ctx_after_new] {
        out.push(format!(" {line}"));
    }

    let diff = out.join("\n");
    (diff.len() * 4 < curr.len() * 3).then_some(diff)
}
