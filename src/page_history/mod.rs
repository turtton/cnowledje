//! Page version history: list, show and diff.
//!
//! Everything here is network-free. HTTP access is injected as a `fetch`
//! closure `(version, expand) -> Future<ContentVersion>` so the traversal and
//! validation rules can be exercised with in-memory fixtures. The binary wires
//! the closure to [`crate::client::ConfluenceClient::get_content_version`].
//!
//! Version-chain rules (see AGENTS.md "Page history"):
//! - The latest version is read without `version`/`status` query parameters.
//!   Older versions are read with `status=historical&version=N` and the
//!   response's `version.number` must equal `N`.
//! - The previous version number comes from `history.previousVersion.number`
//!   of the version being read. The chain ends only when `history` is present,
//!   has no `previousVersion` and does not list `previousVersion` under
//!   `_expandable`. Anything else without a number is `invalid_response`.
//! - The page ID in outputs is always the one supplied by the caller; the
//!   `id` of a historical response is never read.

mod render;

use std::future::Future;

use serde::{Deserialize, Serialize};

use crate::error::ConfluenceError;
use crate::format::make_page_url;
use crate::markdown::html_to_markdown;
use crate::models::NOTICE;

pub use render::{format_diff_text, format_list_human, format_show_markdown, unified_diff};

/// Extract the numeric page ID from an ID or URL. Unlike
/// [`crate::cql::extract_page_id`] this rejects an empty ID (such as the value
/// of `?pageId=`), so a request path never ends up as `/content/`.
pub fn parse_page_id(input: &str) -> Result<String, ConfluenceError> {
    let id = crate::cql::extract_page_id(input)?;
    if id.is_empty() {
        return Err(ConfluenceError::InvalidPageUrl(input.to_string()));
    }
    Ok(id)
}

/// Which fields of `/content/{id}` a request expands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionExpand {
    /// `version,history.previousVersion` (chain traversal, no body).
    History,
    /// `version,body.storage`.
    Body,
    /// `version,history.previousVersion,body.storage`.
    HistoryAndBody,
}

impl VersionExpand {
    pub fn as_query(self) -> &'static str {
        match self {
            VersionExpand::History => "version,history.previousVersion",
            VersionExpand::Body => "version,body.storage",
            VersionExpand::HistoryAndBody => "version,history.previousVersion,body.storage",
        }
    }
}

// ── API response types ────────────────────────────────────────────────────────

/// `GET /content/{id}` (current or historical) with the fields this feature
/// needs. The response `id` is deliberately not modelled: a historical version
/// may carry its own content ID, and outputs use the caller's page ID.
#[derive(Debug, Clone, Deserialize)]
pub struct ContentVersion {
    pub title: Option<String>,
    pub version: Option<VersionInfo>,
    pub history: Option<HistoryInfo>,
    pub body: Option<ContentBody>,
    #[serde(rename = "_links", default)]
    pub links: ContentLinks,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ContentBody {
    pub storage: Option<StorageValue>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StorageValue {
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ContentLinks {
    pub base: Option<String>,
    pub webui: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionInfo {
    pub number: Option<u32>,
    pub by: Option<UserRef>,
    pub when: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UserRef {
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    pub username: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HistoryInfo {
    #[serde(rename = "previousVersion")]
    pub previous_version: Option<PreviousVersionRef>,
    #[serde(rename = "_expandable")]
    pub expandable: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreviousVersionRef {
    pub number: Option<u32>,
}

// ── Output types ──────────────────────────────────────────────────────────────

/// One row of the version list (and the version block of `show`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VersionEntry {
    pub number: u32,
    pub author: Option<String>,
    pub when: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct VersionListOutput {
    pub page_id: String,
    pub returned: u32,
    pub next_version: Option<u32>,
    pub versions: Vec<VersionEntry>,
}

#[derive(Debug, Serialize)]
pub struct VersionShowOutput {
    pub page_id: String,
    pub title: String,
    pub url: String,
    pub version: VersionEntry,
    pub content_markdown: String,
    pub notice: &'static str,
}

#[derive(Debug, Serialize)]
pub struct VersionDiffOutput {
    pub page_id: String,
    pub from_version: u32,
    pub to_version: u32,
    pub changed: bool,
    pub diff: String,
}

// ── Response validation ───────────────────────────────────────────────────────

fn invalid(message: impl Into<String>) -> ConfluenceError {
    ConfluenceError::InvalidResponse(message.into())
}

fn non_blank(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

impl ContentVersion {
    /// The version described by this response (`version.number` is required).
    pub fn entry(&self) -> Result<VersionEntry, ConfluenceError> {
        let info = self
            .version
            .as_ref()
            .ok_or_else(|| invalid("response has no `version` object"))?;
        let number = info
            .number
            .ok_or_else(|| invalid("response `version` has no number"))?;
        let author = info
            .by
            .as_ref()
            .and_then(|user| non_blank(&user.display_name).or_else(|| non_blank(&user.username)));
        Ok(VersionEntry {
            number,
            author,
            when: info.when.clone(),
            message: info.message.clone(),
        })
    }

    /// The previous version's number, or `None` at the end of the chain.
    ///
    /// The chain ends only when `history` exists, has no `previousVersion`, and
    /// does not list `previousVersion` as an unexpanded field. A missing
    /// `history`, an unexpanded reference, a reference without a number, or a
    /// number that is not smaller than `current` is `invalid_response`.
    pub fn previous_version(&self, current: u32) -> Result<Option<u32>, ConfluenceError> {
        let history = self.history.as_ref().ok_or_else(|| {
            invalid("response has no `history` object; cannot find the previous version")
        })?;
        match &history.previous_version {
            Some(reference) => {
                let number = reference
                    .number
                    .ok_or_else(|| invalid("`history.previousVersion` has no number"))?;
                if number >= current {
                    return Err(invalid(format!(
                        "previous version {number} is not older than version {current}"
                    )));
                }
                Ok(Some(number))
            }
            None => {
                let unexpanded = history
                    .expandable
                    .as_ref()
                    .is_some_and(|fields| fields.contains_key("previousVersion"));
                if unexpanded {
                    Err(invalid(
                        "`history.previousVersion` was not expanded by the server",
                    ))
                } else {
                    Ok(None)
                }
            }
        }
    }

    /// Storage-format body. `body.storage` must be present; `""` is a valid
    /// empty body.
    pub fn body_storage(&self) -> Result<&str, ConfluenceError> {
        self.body
            .as_ref()
            .and_then(|body| body.storage.as_ref())
            .map(|storage| storage.value.as_str())
            .ok_or_else(|| invalid("response has no `body.storage`"))
    }

    fn markdown(&self, language: Option<&str>) -> Result<String, ConfluenceError> {
        Ok(html_to_markdown(self.body_storage()?, language))
    }
}

fn require_number(
    response: &ContentVersion,
    expected: u32,
) -> Result<VersionEntry, ConfluenceError> {
    let entry = response.entry()?;
    if entry.number != expected {
        return Err(invalid(format!(
            "requested version {expected} but the server returned version {}",
            entry.number
        )));
    }
    Ok(entry)
}

/// Resolve version `wanted`, reusing `latest` when it is that version and
/// reading an older one as `status=historical`. A version newer than the
/// latest one is `not_found`.
async fn version_at<F, Fut>(
    page_id: &str,
    latest: &ContentVersion,
    latest_number: u32,
    wanted: u32,
    expand: VersionExpand,
    fetch: &mut F,
) -> Result<ContentVersion, ConfluenceError>
where
    F: FnMut(Option<u32>, VersionExpand) -> Fut,
    Fut: Future<Output = Result<ContentVersion, ConfluenceError>>,
{
    if wanted > latest_number {
        return Err(ConfluenceError::NotFound(format!(
            "page {page_id} has no version {wanted} (latest version is {latest_number})"
        )));
    }
    if wanted == latest_number {
        return Ok(latest.clone());
    }
    let response = fetch(Some(wanted), expand).await?;
    require_number(&response, wanted)?;
    Ok(response)
}

// ── Operations ────────────────────────────────────────────────────────────────

/// List versions newest first, starting at `from` (inclusive) or the latest
/// version, returning at most `limit` entries. `next_version` is the version to
/// pass as `from` to continue, or `None` at the first version.
pub async fn list_versions<F, Fut>(
    page_id: &str,
    from: Option<u32>,
    limit: u32,
    mut fetch: F,
) -> Result<VersionListOutput, ConfluenceError>
where
    F: FnMut(Option<u32>, VersionExpand) -> Fut,
    Fut: Future<Output = Result<ContentVersion, ConfluenceError>>,
{
    if limit == 0 {
        return Err(ConfluenceError::InvalidArguments(
            "limit must be greater than zero".into(),
        ));
    }
    let latest = fetch(None, VersionExpand::History).await?;
    let latest_number = latest.entry()?.number;
    let start = from.unwrap_or(latest_number);
    let mut current = version_at(
        page_id,
        &latest,
        latest_number,
        start,
        VersionExpand::History,
        &mut fetch,
    )
    .await?;

    let mut versions: Vec<VersionEntry> = Vec::new();
    let next_version = loop {
        let entry = current.entry()?;
        let previous = current.previous_version(entry.number)?;
        versions.push(entry);
        if versions.len() as u64 >= u64::from(limit) {
            break previous;
        }
        match previous {
            None => break None,
            Some(number) => {
                let response = fetch(Some(number), VersionExpand::History).await?;
                require_number(&response, number)?;
                current = response;
            }
        }
    };

    Ok(VersionListOutput {
        page_id: page_id.to_string(),
        returned: versions.len() as u32,
        next_version,
        versions,
    })
}

/// Read the body of version `version` as Markdown.
pub async fn show_version<F, Fut>(
    base_url: &str,
    page_id: &str,
    version: u32,
    language: Option<&str>,
    mut fetch: F,
) -> Result<VersionShowOutput, ConfluenceError>
where
    F: FnMut(Option<u32>, VersionExpand) -> Fut,
    Fut: Future<Output = Result<ContentVersion, ConfluenceError>>,
{
    let latest = fetch(None, VersionExpand::Body).await?;
    let latest_number = latest.entry()?.number;
    let response = version_at(
        page_id,
        &latest,
        latest_number,
        version,
        VersionExpand::Body,
        &mut fetch,
    )
    .await?;
    let entry = response.entry()?;
    let title = response
        .title
        .clone()
        .ok_or_else(|| invalid("response has no `title`"))?;
    let url = make_page_url(
        base_url,
        response.links.base.as_deref(),
        response.links.webui.as_deref(),
    );
    Ok(VersionShowOutput {
        page_id: page_id.to_string(),
        title,
        url,
        version: entry,
        content_markdown: response.markdown(language)?,
        notice: NOTICE,
    })
}

/// Diff the Markdown bodies of two versions (`range = Some((from, to))`), or of
/// the version before the latest and the latest version (`None`).
pub async fn diff_versions<F, Fut>(
    page_id: &str,
    range: Option<(u32, u32)>,
    language: Option<&str>,
    mut fetch: F,
) -> Result<VersionDiffOutput, ConfluenceError>
where
    F: FnMut(Option<u32>, VersionExpand) -> Fut,
    Fut: Future<Output = Result<ContentVersion, ConfluenceError>>,
{
    let (from_number, old, to_number, new) = match range {
        Some((from, to)) => {
            let latest = fetch(None, VersionExpand::Body).await?;
            let latest_number = latest.entry()?.number;
            let old = version_at(
                page_id,
                &latest,
                latest_number,
                from,
                VersionExpand::Body,
                &mut fetch,
            )
            .await?;
            let new = if to == from {
                old.clone()
            } else {
                version_at(
                    page_id,
                    &latest,
                    latest_number,
                    to,
                    VersionExpand::Body,
                    &mut fetch,
                )
                .await?
            };
            (from, old, to, new)
        }
        None => {
            let latest = fetch(None, VersionExpand::HistoryAndBody).await?;
            let latest_number = latest.entry()?.number;
            let previous = latest.previous_version(latest_number)?.ok_or_else(|| {
                ConfluenceError::InvalidArguments(format!(
                    "page {page_id} has only one version; there is nothing to compare"
                ))
            })?;
            let response = fetch(Some(previous), VersionExpand::Body).await?;
            require_number(&response, previous)?;
            (previous, response, latest_number, latest)
        }
    };

    let old_markdown = old.markdown(language)?;
    let new_markdown = new.markdown(language)?;
    let diff = unified_diff(
        page_id,
        from_number,
        to_number,
        &old_markdown,
        &new_markdown,
    );
    Ok(VersionDiffOutput {
        page_id: page_id.to_string(),
        from_version: from_number,
        to_version: to_number,
        changed: !diff.is_empty(),
        diff,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// In-memory page: fixtures keyed by version number, plus the requests made.
    struct Fake {
        latest: serde_json::Value,
        historical: HashMap<u32, serde_json::Value>,
        calls: RefCell<Vec<(Option<u32>, VersionExpand)>>,
    }

    impl Fake {
        fn fetch(
            &self,
            version: Option<u32>,
            expand: VersionExpand,
        ) -> impl Future<Output = Result<ContentVersion, ConfluenceError>> {
            self.calls.borrow_mut().push((version, expand));
            let value = match version {
                None => Some(self.latest.clone()),
                Some(n) => self.historical.get(&n).cloned(),
            };
            async move {
                match value {
                    Some(value) => Ok(serde_json::from_value(value).unwrap()),
                    None => Err(ConfluenceError::NotFound("fixture".into())),
                }
            }
        }
    }

    fn version(number: u32, previous: Option<u32>) -> serde_json::Value {
        let mut history = json!({"_expandable": {}});
        if let Some(prev) = previous {
            history["previousVersion"] = json!({"number": prev});
        }
        json!({
            "id": "999",
            "title": format!("T{number}"),
            "version": {"number": number, "when": format!("2026-01-0{number}T10:00:00+09:00"),
                        "by": {"displayName": "Sato"}, "message": format!("m{number}")},
            "history": history,
            "body": {"storage": {"value": format!("<p>body {number}</p>")}},
            "_links": {"base": "https://conf.example/c", "webui": format!("/pages/viewpage.action?pageId=999&v={number}")}
        })
    }

    /// Versions 7 -> 5 -> 1 (versions 6 and 2..4 are gone).
    fn chain() -> Fake {
        let mut historical = HashMap::new();
        historical.insert(5, version(5, Some(1)));
        historical.insert(1, version(1, None));
        Fake {
            latest: version(7, Some(5)),
            historical,
            calls: RefCell::new(vec![]),
        }
    }

    fn numbers(output: &VersionListOutput) -> Vec<u32> {
        output.versions.iter().map(|v| v.number).collect()
    }

    #[test]
    fn parse_page_id_rejects_empty_ids() {
        assert_eq!(parse_page_id(" 42 ").unwrap(), "42");
        assert_eq!(
            parse_page_id("https://c.example/pages/viewpage.action?pageId=7").unwrap(),
            "7"
        );
        for bad in [
            "",
            "   ",
            "https://c.example/pages/viewpage.action?pageId=",
            "https://c.example/display/SPACE/Title",
        ] {
            assert_eq!(
                parse_page_id(bad).unwrap_err().kind(),
                "invalid_page_url",
                "{bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn list_follows_previous_version_links() {
        let fake = chain();
        let out = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(numbers(&out), vec![7, 5, 1]);
        assert_eq!(out.next_version, None);
        assert_eq!(out.returned, 3);
        assert_eq!(out.page_id, "42");
        assert_eq!(out.versions[0].author.as_deref(), Some("Sato"));
        assert_eq!(out.versions[0].message.as_deref(), Some("m7"));
    }

    #[tokio::test]
    async fn list_limit_boundaries_and_resume() {
        let fake = chain();
        let out = list_versions("42", None, 1, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(numbers(&out), vec![7]);
        assert_eq!(out.next_version, Some(5));
        // one GET only: the latest version
        assert_eq!(fake.calls.borrow().len(), 1);

        let out = list_versions("42", Some(5), 1, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(numbers(&out), vec![5]);
        assert_eq!(out.next_version, Some(1));

        let out = list_versions("42", Some(5), 2, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(numbers(&out), vec![5, 1]);
        assert_eq!(out.next_version, None);

        // limit equal to the remaining count ends exactly at the first version
        let out = list_versions("42", Some(1), 1, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(numbers(&out), vec![1]);
        assert_eq!(out.next_version, None);
    }

    #[tokio::test]
    async fn list_rejects_zero_limit_and_future_start() {
        let fake = chain();
        let err = list_versions("42", None, 0, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "invalid_arguments");
        let err = list_versions("42", Some(8), 5, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "not_found");
        assert!(err.to_string().contains("42") && err.to_string().contains('8'));
    }

    #[tokio::test]
    async fn list_single_version_page_ends_the_chain() {
        let fake = Fake {
            latest: version(1, None),
            historical: HashMap::new(),
            calls: RefCell::new(vec![]),
        };
        let out = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(numbers(&out), vec![1]);
        assert_eq!(out.next_version, None);
    }

    #[tokio::test]
    async fn missing_author_and_empty_message_are_distinguished() {
        let mut latest = version(2, None);
        latest["version"]["by"] = json!(null);
        latest["version"]["message"] = json!("");
        let fake = Fake {
            latest,
            historical: HashMap::new(),
            calls: RefCell::new(vec![]),
        };
        let out = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(out.versions[0].author, None);
        assert_eq!(out.versions[0].message.as_deref(), Some(""));

        let mut latest = version(2, None);
        latest["version"]["by"] = json!({"username": "sato"});
        latest["version"]["message"] = json!(null);
        let fake = Fake {
            latest,
            historical: HashMap::new(),
            calls: RefCell::new(vec![]),
        };
        let out = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(out.versions[0].author.as_deref(), Some("sato"));
        assert_eq!(out.versions[0].message, None);
    }

    fn with_history(history: serde_json::Value) -> Fake {
        let mut latest = version(3, None);
        match history {
            serde_json::Value::Null => {
                latest.as_object_mut().unwrap().remove("history");
            }
            other => latest["history"] = other,
        }
        Fake {
            latest,
            historical: HashMap::new(),
            calls: RefCell::new(vec![]),
        }
    }

    #[tokio::test]
    async fn terminal_and_unexpanded_history_are_distinguished() {
        // terminal: history present, no previousVersion, nothing unexpanded
        let fake = with_history(json!({"_expandable": {}}));
        let out = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!(out.next_version, None);
        let err = diff_versions("42", None, None, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "invalid_arguments");
        assert!(err.to_string().contains("only one version"));

        // unexpanded previousVersion is never treated as the first version
        let fake = with_history(json!({"_expandable": {"previousVersion": ""}}));
        let err = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "invalid_response");
        let err = diff_versions("42", None, None, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "invalid_response");

        // missing history object
        let fake = with_history(serde_json::Value::Null);
        for err in [
            list_versions("42", None, 10, |v, e| fake.fetch(v, e))
                .await
                .unwrap_err(),
            diff_versions("42", None, None, |v, e| fake.fetch(v, e))
                .await
                .unwrap_err(),
        ] {
            assert_eq!(err.kind(), "invalid_response");
        }

        // previousVersion without a number
        let fake = with_history(json!({"previousVersion": {}, "_expandable": {}}));
        let err = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "invalid_response");
    }

    #[tokio::test]
    async fn list_rejects_wrong_or_non_descending_versions() {
        // server returns another version than requested
        let mut fake = chain();
        fake.historical.insert(5, version(4, Some(1)));
        let err = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "invalid_response");

        // previous version is not older
        let mut fake = chain();
        fake.latest = version(7, Some(7));
        let err = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "invalid_response");
        fake.latest = version(7, Some(9));
        let err = list_versions("42", None, 10, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "invalid_response");
    }

    #[tokio::test]
    async fn show_latest_reuses_first_response() {
        let fake = chain();
        let out = show_version("https://conf.example", "42", 7, None, |v, e| {
            fake.fetch(v, e)
        })
        .await
        .unwrap();
        assert_eq!(
            fake.calls.borrow().as_slice(),
            &[(None, VersionExpand::Body)]
        );
        assert_eq!(out.version.number, 7);
        assert_eq!(out.content_markdown.trim(), "body 7");
        assert_eq!(out.title, "T7");
    }

    #[tokio::test]
    async fn show_older_version_uses_historical_fetch_and_input_page_id() {
        let fake = chain();
        let out = show_version("https://conf.example", "42", 5, None, |v, e| {
            fake.fetch(v, e)
        })
        .await
        .unwrap();
        assert_eq!(
            fake.calls.borrow().as_slice(),
            &[(None, VersionExpand::Body), (Some(5), VersionExpand::Body)]
        );
        // the fixture's response id is "999": it must not leak into the output
        assert_eq!(out.page_id, "42");
        assert_eq!(
            out.url,
            "https://conf.example/c/pages/viewpage.action?pageId=999&v=5"
        );
        let json = serde_json::to_string(&out).unwrap();
        assert!(!json.contains("\"id\""));
        assert_eq!(out.version.number, 5);
        assert_eq!(out.notice, NOTICE);
    }

    #[tokio::test]
    async fn show_errors() {
        let fake = chain();
        let err = show_version("https://conf.example", "42", 8, None, |v, e| {
            fake.fetch(v, e)
        })
        .await
        .unwrap_err();
        assert_eq!(err.kind(), "not_found");

        // wrong version returned
        let mut fake = chain();
        fake.historical.insert(5, version(6, Some(1)));
        let err = show_version("https://conf.example", "42", 5, None, |v, e| {
            fake.fetch(v, e)
        })
        .await
        .unwrap_err();
        assert_eq!(err.kind(), "invalid_response");

        // missing body.storage is an error; an empty value is not
        let mut fake = chain();
        fake.latest["body"] = json!({});
        let err = show_version("https://conf.example", "42", 7, None, |v, e| {
            fake.fetch(v, e)
        })
        .await
        .unwrap_err();
        assert_eq!(err.kind(), "invalid_response");
        fake.latest["body"] = json!({"storage": {"value": ""}});
        let out = show_version("https://conf.example", "42", 7, None, |v, e| {
            fake.fetch(v, e)
        })
        .await
        .unwrap();
        assert_eq!(out.content_markdown, "");
    }

    #[tokio::test]
    async fn diff_explicit_versions_in_both_directions() {
        let fake = chain();
        let out = diff_versions("42", Some((5, 7)), None, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!((out.from_version, out.to_version), (5, 7));
        assert!(out.changed);
        assert!(out
            .diff
            .starts_with("--- page-42-v5.md\n+++ page-42-v7.md\n"));
        assert!(out.diff.contains("-body 5\n+body 7\n"));
        // the first (latest) response is shared by both sides
        assert_eq!(
            fake.calls.borrow().as_slice(),
            &[(None, VersionExpand::Body), (Some(5), VersionExpand::Body)]
        );

        let reversed = diff_versions("42", Some((7, 5)), None, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert!(reversed.diff.contains("-body 7\n+body 5\n"));
        assert!(reversed
            .diff
            .starts_with("--- page-42-v7.md\n+++ page-42-v5.md\n"));
    }

    #[tokio::test]
    async fn diff_same_version_is_empty_but_must_exist() {
        let fake = chain();
        let out = diff_versions("42", Some((5, 5)), None, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert!(!out.changed);
        assert_eq!(out.diff, "");
        let err = diff_versions("42", Some((9, 9)), None, |v, e| fake.fetch(v, e))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "not_found");
    }

    #[tokio::test]
    async fn diff_default_uses_the_previous_link_not_latest_minus_one() {
        let fake = chain();
        let out = diff_versions("42", None, None, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert_eq!((out.from_version, out.to_version), (5, 7));
        assert_eq!(
            fake.calls.borrow().as_slice(),
            &[
                (None, VersionExpand::HistoryAndBody),
                (Some(5), VersionExpand::Body)
            ]
        );
    }

    #[tokio::test]
    async fn diff_with_identical_markdown_is_unchanged() {
        let mut fake = chain();
        // different HTML, same Markdown
        fake.latest["body"] = json!({"storage": {"value": "<p><span>body 5</span></p>"}});
        fake.historical.insert(5, {
            let mut v = version(5, Some(1));
            v["body"] = json!({"storage": {"value": "<p>body 5</p>"}});
            v
        });
        let out = diff_versions("42", Some((5, 7)), None, |v, e| fake.fetch(v, e))
            .await
            .unwrap();
        assert!(!out.changed);
        assert_eq!(out.diff, "");
    }
}
