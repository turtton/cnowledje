//! Page comments (inline and footer, with replies) for the `page-comments`
//! command.
//!
//! The Confluence Server/Data Center `GET /content/{id}/child/comment`
//! endpoint is fetched with `depth=all` (see [`crate::client`]). This module
//! owns the response DTOs, the pure assembly of a flat, ID-linked comment
//! list from the raw responses, and the Markdown/plain/JSON renderers.
//!
//! Missing information is never invented: an unknown parent stays `null`, an
//! unknown kind stays `unknown`, and an absent resolution state stays `null`.

mod excerpt;
mod render;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ConfluenceError;
use crate::markdown;
use crate::models::{PageBody, NOTICE};
use crate::types::CommentsFormat;

pub use excerpt::MarkerIndex;
pub use render::{render_markdown, render_plain};

// ── API response DTOs ─────────────────────────────────────────────────────────

/// One batch from `GET /content/{id}/child/comment`.
#[derive(Debug, Deserialize)]
pub struct CommentListResponse {
    #[serde(default)]
    pub results: Vec<RawComment>,
    #[serde(rename = "_links", default)]
    pub links: Option<CommentListLinks>,
}

#[derive(Debug, Deserialize)]
pub struct CommentListLinks {
    pub next: Option<String>,
}

/// A comment as returned by the API (only the fields this command reads).
#[derive(Debug, Deserialize)]
pub struct RawComment {
    pub id: String,
    #[serde(default)]
    pub body: Option<PageBody>,
    #[serde(default)]
    pub history: Option<RawHistory>,
    /// `None` when the key is absent (parent unknown) — distinct from `Some`
    /// of an empty list (a top-level comment).
    #[serde(default)]
    pub ancestors: Option<Vec<RawAncestor>>,
    #[serde(default)]
    pub extensions: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawHistory {
    #[serde(default)]
    pub created_by: Option<RawUser>,
    #[serde(default)]
    pub created_date: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawUser {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawAncestor {
    pub id: String,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
}

/// Every comment fetched for a page, and how the fetch went.
#[derive(Debug)]
pub struct CommentsFetch {
    pub comments: Vec<RawComment>,
    /// HTTP status of the first request when it failed and the comments were
    /// retrieved without `extensions.resolution` instead.
    pub resolution_fallback: Option<u16>,
}

// ── Output model ──────────────────────────────────────────────────────────────

/// Whether a comment is attached to a text selection or to the page footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CommentKind {
    Inline,
    Footer,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageCommentOutput {
    pub id: String,
    /// The page ID for top-level comments, the parent comment ID for replies,
    /// `null` when the parent cannot be determined.
    pub parent_id: Option<String>,
    pub kind: CommentKind,
    pub author: Option<String>,
    pub created: Option<String>,
    /// Text the inline comment refers to, when it can be established.
    pub selection: Option<String>,
    /// `extensions.resolution.status` verbatim (e.g. `resolved`, `open`).
    pub resolution_status: Option<String>,
    pub body_markdown: String,
}

#[derive(Debug, Serialize)]
pub struct PageCommentsOutput {
    pub page_id: String,
    pub title: String,
    pub url: String,
    pub last_modified: Option<String>,
    pub notice: &'static str,
    pub comments: Vec<PageCommentOutput>,
}

impl PageCommentsOutput {
    pub fn new(
        page_id: String,
        title: String,
        url: String,
        last_modified: Option<String>,
        comments: Vec<PageCommentOutput>,
    ) -> Self {
        Self {
            page_id,
            title,
            url,
            last_modified,
            notice: NOTICE,
            comments,
        }
    }
}

// ── Assembly ──────────────────────────────────────────────────────────────────

/// Build the flat comment list, in API order, from every fetched comment.
///
/// With `with_resolution` false the resolution state is always `None`, even if
/// the response happens to contain one.
///
/// `page_storage` is the page's pre-conversion storage HTML; it is only used
/// to recover the text under an inline-comment marker when the comment itself
/// does not carry its original selection.
pub fn build_comments(
    page_id: &str,
    raw: &[RawComment],
    page_storage: &str,
    language: Option<&str>,
    with_resolution: bool,
) -> Vec<PageCommentOutput> {
    let ids: HashSet<&str> = raw.iter().map(|c| c.id.as_str()).collect();

    // Comment-typed ancestor IDs per comment (None = ancestors key absent).
    let comment_ancestors: HashMap<&str, Option<Vec<&str>>> = raw
        .iter()
        .map(|c| (c.id.as_str(), comment_ancestor_ids(c, &ids)))
        .collect();

    let parents: Vec<Option<String>> = raw
        .iter()
        .map(|c| parent_id(page_id, c, &comment_ancestors))
        .collect();

    let mut kinds: Vec<CommentKind> = raw.iter().map(own_kind).collect();
    inherit_kinds(raw, &parents, &mut kinds);

    let markers = MarkerIndex::from_storage(page_storage);

    raw.iter()
        .zip(parents)
        .zip(kinds)
        .map(|((c, parent_id), kind)| PageCommentOutput {
            id: c.id.clone(),
            parent_id,
            kind,
            author: author(c),
            created: c.history.as_ref().and_then(|h| h.created_date.clone()),
            selection: selection(c, &markers),
            resolution_status: if with_resolution {
                resolution_status(c)
            } else {
                None
            },
            body_markdown: body_markdown(c, language),
        })
        .collect()
}

/// The page a set of comments belongs to.
pub struct CommentsPage<'a> {
    pub page_id: &'a str,
    pub title: &'a str,
    pub url: &'a str,
    pub last_modified: Option<&'a str>,
    /// Pre-conversion storage HTML, used to resolve inline-comment markers.
    pub storage_html: &'a str,
}

/// What the command writes: the complete stdout text (nothing is printed until
/// every request has succeeded) and an optional single stderr warning.
#[derive(Debug)]
pub struct CommentsReport {
    pub stdout: String,
    pub warning: Option<String>,
}

/// The stderr warning for comments retrieved without resolution status.
/// `status` is the HTTP status of the failed first request; no URL, token or
/// server message is included.
pub fn resolution_warning(status: u16) -> String {
    format!(
        "warning: comment request with extensions.resolution returned HTTP {status}; comments were retrieved without resolution status."
    )
}

/// Assemble and render the whole result in the requested format.
pub fn build_report(
    page: &CommentsPage<'_>,
    fetched: &CommentsFetch,
    format: &CommentsFormat,
    language: Option<&str>,
) -> Result<CommentsReport, ConfluenceError> {
    let comments = build_comments(
        page.page_id,
        &fetched.comments,
        page.storage_html,
        language,
        fetched.resolution_fallback.is_none(),
    );
    let output = PageCommentsOutput::new(
        page.page_id.to_string(),
        page.title.to_string(),
        page.url.to_string(),
        page.last_modified.map(str::to_string),
        comments,
    );
    let stdout = match format {
        CommentsFormat::Json => format!("{}\n", serde_json::to_string_pretty(&output)?),
        CommentsFormat::Markdown => render_markdown(&output),
        CommentsFormat::Plain => render_plain(&output),
    };
    Ok(CommentsReport {
        stdout,
        warning: fetched.resolution_fallback.map(resolution_warning),
    })
}

/// IDs of this comment's comment-typed ancestors, de-duplicated in input
/// order. An ancestor without a `type` counts only if it is a fetched comment.
fn comment_ancestor_ids<'a>(c: &'a RawComment, ids: &HashSet<&str>) -> Option<Vec<&'a str>> {
    let ancestors = c.ancestors.as_ref()?;
    let mut out: Vec<&str> = Vec::new();
    for a in ancestors {
        let is_comment = match a.kind.as_deref() {
            Some(kind) => kind.eq_ignore_ascii_case("comment"),
            None => ids.contains(a.id.as_str()),
        };
        if is_comment && !out.contains(&a.id.as_str()) {
            out.push(a.id.as_str());
        }
    }
    Some(out)
}

/// Parent of `c`, independent of the order in which `ancestors` is listed:
/// the nearest ancestor is the one that itself has exactly one fewer
/// comment-typed ancestor than `c`.
fn parent_id(
    page_id: &str,
    c: &RawComment,
    comment_ancestors: &HashMap<&str, Option<Vec<&str>>>,
) -> Option<String> {
    let own = comment_ancestors.get(c.id.as_str())?.as_ref()?;
    match own.len() {
        0 => Some(page_id.to_string()),
        1 => Some(own[0].to_string()),
        n => {
            let mut candidates = own.iter().filter(|a| {
                matches!(
                    comment_ancestors.get(**a),
                    Some(Some(theirs)) if theirs.len() == n - 1
                )
            });
            match (candidates.next(), candidates.next()) {
                (Some(only), None) => Some((*only).to_string()),
                _ => None,
            }
        }
    }
}

fn extensions_value<'a>(c: &'a RawComment, key: &str) -> Option<&'a Value> {
    c.extensions.as_ref()?.get(key)
}

fn inline_property<'a>(c: &'a RawComment, key: &str) -> Option<&'a str> {
    extensions_value(c, "inlineProperties")?
        .get(key)?
        .as_str()
        .filter(|s| !s.trim().is_empty())
}

/// Kind from the comment's own metadata; `Unknown` when it says nothing.
fn own_kind(c: &RawComment) -> CommentKind {
    match extensions_value(c, "location").and_then(Value::as_str) {
        Some(l) if l.eq_ignore_ascii_case("inline") => CommentKind::Inline,
        Some(l) if l.eq_ignore_ascii_case("footer") => CommentKind::Footer,
        _ => {
            if inline_property(c, "originalSelection").is_some()
                || inline_property(c, "markerRef").is_some()
            {
                CommentKind::Inline
            } else {
                CommentKind::Unknown
            }
        }
    }
}

/// Replies without their own kind take it from their (known) parent comment.
fn inherit_kinds(raw: &[RawComment], parents: &[Option<String>], kinds: &mut [CommentKind]) {
    let index: HashMap<&str, usize> = raw
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), i))
        .collect();
    // Each pass resolves at least one more depth level; stop when stable.
    loop {
        let mut changed = false;
        for i in 0..raw.len() {
            if kinds[i] != CommentKind::Unknown {
                continue;
            }
            let Some(&p) = parents[i].as_deref().and_then(|p| index.get(p)) else {
                continue;
            };
            if kinds[p] != CommentKind::Unknown {
                kinds[i] = kinds[p];
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn author(c: &RawComment) -> Option<String> {
    let user = c.history.as_ref()?.created_by.as_ref()?;
    [user.display_name.as_deref(), user.username.as_deref()]
        .into_iter()
        .flatten()
        .find(|s| !s.trim().is_empty())
        .map(str::to_string)
}

fn resolution_status(c: &RawComment) -> Option<String> {
    extensions_value(c, "resolution")?
        .get("status")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `originalSelection` first; otherwise the text under the page's marker
/// whose `ac:ref` equals `markerRef` exactly (and only if unambiguous).
fn selection(c: &RawComment, markers: &MarkerIndex) -> Option<String> {
    if let Some(sel) = inline_property(c, "originalSelection") {
        return Some(sel.to_string());
    }
    markers
        .lookup(inline_property(c, "markerRef")?)
        .map(str::to_string)
}

fn body_markdown(c: &RawComment, language: Option<&str>) -> String {
    c.body
        .as_ref()
        .and_then(|b| b.storage.as_ref())
        .map(|s| markdown::html_to_markdown(&s.value, language))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
