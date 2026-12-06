use super::{CommentKind, PageCommentOutput, PageCommentsOutput};

const NO_COMMENTS: &str = "(no comments)";

/// How a comment relates to the page, for headings and labels.
enum Placement<'a> {
    TopLevel,
    ReplyTo(&'a str),
    ParentUnknown,
}

fn placement<'a>(page_id: &str, comment: &'a PageCommentOutput) -> Placement<'a> {
    match comment.parent_id.as_deref() {
        Some(parent) if parent == page_id => Placement::TopLevel,
        Some(parent) => Placement::ReplyTo(parent),
        None => Placement::ParentUnknown,
    }
}

fn kind_word(kind: CommentKind) -> &'static str {
    match kind {
        CommentKind::Inline => "inline",
        CommentKind::Footer => "footer",
        CommentKind::Unknown => "kind unknown",
    }
}

/// Short label such as `Inline #41`, `Reply #42 → #41` or
/// `Comment #43 (parent unknown)`; `arrow` separates a reply from its parent.
fn label(page_id: &str, c: &PageCommentOutput, arrow: &str) -> String {
    match placement(page_id, c) {
        Placement::TopLevel => match c.kind {
            CommentKind::Inline => format!("Inline #{}", c.id),
            CommentKind::Footer => format!("Footer #{}", c.id),
            CommentKind::Unknown => format!("Comment #{} (kind unknown)", c.id),
        },
        Placement::ReplyTo(parent) => format!("Reply #{} {} #{}", c.id, arrow, parent),
        Placement::ParentUnknown => format!("Comment #{} (parent unknown)", c.id),
    }
}

/// Metadata parts after the label. Replies and parent-unknown comments also
/// state their kind, since the label does not.
fn meta(page_id: &str, c: &PageCommentOutput) -> Vec<String> {
    let mut parts = Vec::new();
    if !matches!(placement(page_id, c), Placement::TopLevel) {
        parts.push(kind_word(c.kind).to_string());
    }
    parts.push(
        c.author
            .clone()
            .unwrap_or_else(|| "(unknown author)".into()),
    );
    parts.push(c.created.clone().unwrap_or_else(|| "(unknown date)".into()));
    if let Some(status) = &c.resolution_status {
        parts.push(status.clone());
    }
    parts
}

pub fn render_markdown(output: &PageCommentsOutput) -> String {
    let mut out = String::new();
    out.push_str(&format!("<!-- Notice: {} -->\n", output.notice));
    out.push_str(&format!("<!-- Page ID: {} -->\n", output.page_id));
    out.push_str(&format!("<!-- URL: {} -->\n", output.url));
    if let Some(ts) = &output.last_modified {
        out.push_str(&format!("<!-- Last modified: {} -->\n", ts));
    }
    out.push_str(&format!("\n## Comments — {}\n", output.title));

    if output.comments.is_empty() {
        out.push_str(&format!("\n{}\n", NO_COMMENTS));
    }
    for c in &output.comments {
        let mut heading = label(&output.page_id, c, "→");
        for part in meta(&output.page_id, c) {
            heading.push_str(" · ");
            heading.push_str(&part);
        }
        out.push_str(&format!("\n### {}\n", heading));
        if let Some(selection) = &c.selection {
            out.push('\n');
            for (i, line) in selection.lines().enumerate() {
                let prefix = if i == 0 { "> Selection: " } else { "> " };
                out.push_str(&format!("{}{}\n", prefix, line));
            }
        }
        if !c.body_markdown.is_empty() {
            out.push_str(&format!("\n{}\n", c.body_markdown));
        }
    }
    out
}

pub fn render_plain(output: &PageCommentsOutput) -> String {
    if output.comments.is_empty() {
        return format!("{}\n", NO_COMMENTS);
    }
    let blocks: Vec<String> = output
        .comments
        .iter()
        .map(|c| {
            let mut lines = vec![format!(
                "{} | {}",
                label(&output.page_id, c, "to"),
                meta(&output.page_id, c).join(" | ")
            )];
            if let Some(selection) = &c.selection {
                lines.push(format!("Selection: {}", selection));
            }
            if !c.body_markdown.is_empty() {
                lines.push(c.body_markdown.clone());
            }
            lines.join("\n")
        })
        .collect();
    format!("{}\n", blocks.join("\n\n"))
}
