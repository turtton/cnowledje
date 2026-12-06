//! Text rendering and unified diff generation for page history.

use similar::TextDiff;

use super::{VersionDiffOutput, VersionListOutput, VersionShowOutput};

const MISSING: &str = "—";

/// Collapse line breaks so a value stays on one line, and keep it from closing
/// an HTML comment.
fn single_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("-->", "-- >")
}

fn pad(text: &str, width: usize) -> String {
    let len = text.chars().count();
    format!("{text}{}", " ".repeat(width.saturating_sub(len)))
}

/// Human-readable version table, newest first.
pub fn format_list_human(output: &VersionListOutput) -> String {
    let rows: Vec<[String; 4]> = output
        .versions
        .iter()
        .map(|entry| {
            [
                entry.number.to_string(),
                entry
                    .when
                    .as_deref()
                    .map_or_else(|| MISSING.to_string(), single_line),
                entry
                    .author
                    .as_deref()
                    .map_or_else(|| MISSING.to_string(), single_line),
                entry
                    .message
                    .as_deref()
                    .map(single_line)
                    .unwrap_or_default(),
            ]
        })
        .collect();
    let headers = ["VERSION", "UPDATED", "AUTHOR", "MESSAGE"];
    let mut widths = headers.map(|header| header.len());
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let render = |cells: [&str; 4]| {
        let mut line = format!(
            "{}  {}  {}  {}",
            pad(cells[0], widths[0]),
            pad(cells[1], widths[1]),
            pad(cells[2], widths[2]),
            cells[3]
        );
        line.truncate(line.trim_end().len());
        line
    };
    let mut text = render(headers);
    text.push('\n');
    for row in &rows {
        text.push_str(&render([&row[0], &row[1], &row[2], &row[3]]));
        text.push('\n');
    }
    if let Some(next) = output.next_version {
        text.push_str(&format!("Next: --from-version {next}\n"));
    }
    text
}

/// Markdown output of `show`: HTML-comment metadata, a blank line, the body.
pub fn format_show_markdown(output: &VersionShowOutput) -> String {
    let mut version = format!("Version: {}", output.version.number);
    if let Some(when) = &output.version.when {
        version.push_str(&format!(" | Updated: {}", single_line(when)));
    }
    if let Some(author) = &output.version.author {
        version.push_str(&format!(" | Author: {}", single_line(author)));
    }
    if let Some(message) = output.version.message.as_deref().map(single_line) {
        if !message.is_empty() {
            version.push_str(&format!(" | Message: {message}"));
        }
    }
    format!(
        "<!-- Notice: {} -->\n<!-- Title: {} | Page ID: {} -->\n<!-- URL: {} -->\n<!-- {} -->\n\n{}\n",
        output.notice,
        single_line(&output.title),
        output.page_id,
        output.url,
        version,
        output.content_markdown
    )
}

/// Text output of `diff`: exactly the patch, nothing else.
pub fn format_diff_text(output: &VersionDiffOutput) -> &str {
    &output.diff
}

fn normalize(markdown: &str) -> String {
    let mut text = markdown.replace("\r\n", "\n");
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Unified diff (LF lines, 3 lines of context) between two Markdown bodies.
/// Identical bodies produce an empty string. Only the numeric page ID and the
/// version numbers appear in the headers.
pub fn unified_diff(page_id: &str, from: u32, to: u32, old: &str, new: &str) -> String {
    let old = normalize(old);
    let new = normalize(new);
    if old == new {
        return String::new();
    }
    TextDiff::from_lines(&old, &new)
        .unified_diff()
        .context_radius(3)
        .header(
            &format!("page-{page_id}-v{from}.md"),
            &format!("page-{page_id}-v{to}.md"),
        )
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NOTICE;
    use crate::page_history::VersionEntry;

    fn entry(
        number: u32,
        author: Option<&str>,
        when: Option<&str>,
        message: Option<&str>,
    ) -> VersionEntry {
        VersionEntry {
            number,
            author: author.map(str::to_owned),
            when: when.map(str::to_owned),
            message: message.map(str::to_owned),
        }
    }

    #[test]
    fn unified_diff_matches_fixed_expectation() {
        let diff = unified_diff("42", 5, 7, "旧手順", "新手順");
        assert_eq!(
            diff,
            "--- page-42-v5.md\n+++ page-42-v7.md\n@@ -1 +1 @@\n-旧手順\n+新手順\n"
        );
    }

    #[test]
    fn unified_diff_has_three_lines_of_context_and_multiple_hunks() {
        let old: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let new = old
            .replace("line 3\n", "line three\n")
            .replace("line 25\n", "line 25 changed\n");
        let diff = unified_diff("1", 1, 2, &old, &new);
        let expected = "--- page-1-v1.md\n+++ page-1-v2.md\n\
@@ -1,6 +1,6 @@\n line 1\n line 2\n-line 3\n+line three\n line 4\n line 5\n line 6\n\
@@ -22,7 +22,7 @@\n line 22\n line 23\n line 24\n-line 25\n+line 25 changed\n line 26\n line 27\n line 28\n";
        assert_eq!(diff, expected);
    }

    #[test]
    fn unified_diff_handles_additions_deletions_and_missing_final_newline() {
        let diff = unified_diff("9", 1, 2, "", "a");
        assert_eq!(
            diff,
            "--- page-9-v1.md\n+++ page-9-v2.md\n@@ -0,0 +1 @@\n+a\n"
        );
        let diff = unified_diff("9", 2, 1, "a\nb", "a");
        assert_eq!(
            diff,
            "--- page-9-v2.md\n+++ page-9-v1.md\n@@ -1,2 +1 @@\n a\n-b\n"
        );
        assert_eq!(unified_diff("9", 1, 2, "a\r\nb", "a\nb\n"), "");
        assert_eq!(unified_diff("9", 1, 2, "", ""), "");
    }

    #[test]
    fn list_table_aligns_columns_and_shows_next() {
        let output = VersionListOutput {
            page_id: "42".into(),
            returned: 2,
            next_version: Some(5),
            versions: vec![
                entry(
                    7,
                    Some("Sato"),
                    Some("2026-01-02T10:00:00+09:00"),
                    Some("手順を更新"),
                ),
                entry(12, None, None, None),
            ],
        };
        assert_eq!(
            format_list_human(&output),
            "VERSION  UPDATED                    AUTHOR  MESSAGE\n\
7        2026-01-02T10:00:00+09:00  Sato    手順を更新\n\
12       —                          —\n\
Next: --from-version 5\n"
        );
    }

    #[test]
    fn list_table_without_next_and_multiline_message() {
        let output = VersionListOutput {
            page_id: "42".into(),
            returned: 1,
            next_version: None,
            versions: vec![entry(1, Some("A"), Some("t"), Some("a\nb"))],
        };
        let text = format_list_human(&output);
        assert!(text.ends_with("1        t        A       a b\n"));
        assert!(!text.contains("Next:"));
    }

    #[test]
    fn show_markdown_has_metadata_then_body() {
        let output = VersionShowOutput {
            page_id: "42".into(),
            title: "運用手順".into(),
            url: "https://conf.example/p".into(),
            version: entry(
                5,
                Some("Sato"),
                Some("2026-01-01T10:00:00+09:00"),
                Some("msg"),
            ),
            content_markdown: "旧手順".into(),
            notice: NOTICE,
        };
        assert_eq!(
            format_show_markdown(&output),
            format!(
                "<!-- Notice: {NOTICE} -->\n<!-- Title: 運用手順 | Page ID: 42 -->\n<!-- URL: https://conf.example/p -->\n<!-- Version: 5 | Updated: 2026-01-01T10:00:00+09:00 | Author: Sato | Message: msg -->\n\n旧手順\n"
            )
        );
    }
}
