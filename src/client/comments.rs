//! Comment retrieval: `GET {base}{api_path}/content/{id}/child/comment`.
//!
//! Every batch is requested against the configured server with credentials
//! attached by the shared client. `_links.next` supplies only the next
//! `start` offset; its host and path are never used.
//!
//! Some servers answer the request that expands `extensions.resolution` with
//! an HTTP error. Only the very first batch decides whether to fall back: a
//! server error there triggers one restart from `start=0` without that
//! expansion (see [`collect_comments`]).

use std::collections::HashSet;
use std::future::Future;

use reqwest::Request;
use url::Url;

use super::{handle_response, ConfluenceClient};
use crate::error::ConfluenceError;
use crate::page_comments::{CommentListResponse, CommentsFetch};

/// Batch size per request; the server may return fewer.
const COMMENT_BATCH_SIZE: u32 = 25;
const EXPAND_WITH_RESOLUTION: &str =
    "body.storage,history,ancestors,extensions.inlineProperties,extensions.resolution";
const EXPAND_WITHOUT_RESOLUTION: &str =
    "body.storage,history,ancestors,extensions.inlineProperties";

/// Which `expand` value a comment request carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expand {
    WithResolution,
    WithoutResolution,
}

impl Expand {
    fn value(self) -> &'static str {
        match self {
            Expand::WithResolution => EXPAND_WITH_RESOLUTION,
            Expand::WithoutResolution => EXPAND_WITHOUT_RESOLUTION,
        }
    }
}

impl ConfluenceClient {
    /// Fetch every comment and reply of a page (inline, footer and resolved),
    /// following pagination to the end. Nothing is returned if any batch
    /// fails, except that a failure of the first request is retried once
    /// without `extensions.resolution` (reported in [`CommentsFetch`]).
    pub async fn get_page_comments(&self, id: &str) -> Result<CommentsFetch, ConfluenceError> {
        let id = crate::cql::extract_page_id(id)?;
        collect_comments(|start, expand| {
            let id = id.clone();
            async move {
                let request = self.comments_request(&id, start, expand)?;
                let response = self.client.execute(request).await?;
                handle_response(response, ConfluenceError::Unauthorized).await
            }
        })
        .await
    }

    /// The unsent GET request for one batch of comments.
    fn comments_request(
        &self,
        id: &str,
        start: u32,
        expand: Expand,
    ) -> Result<Request, ConfluenceError> {
        let url = self.api_url(&format!("/content/{id}/child/comment"))?;
        let start = start.to_string();
        let limit = COMMENT_BATCH_SIZE.to_string();
        Ok(self
            .client
            .get(url)
            .query(&[
                ("depth", "all"),
                ("location", "inline"),
                ("location", "footer"),
                ("location", "resolved"),
                ("expand", expand.value()),
                ("start", start.as_str()),
                ("limit", limit.as_str()),
            ])
            .build()?)
    }
}

/// Offset of the next batch from a `_links.next` value, which may be a
/// relative path or an absolute URL. `None` when there is no next link.
/// An unreadable or non-advancing offset is an error, so that a broken server
/// can neither loop forever nor yield a silently partial result.
fn next_start(next: Option<&str>, current: u32) -> Result<Option<u32>, ConfluenceError> {
    let Some(next) = next else {
        return Ok(None);
    };
    let invalid = |reason: &str| {
        ConfluenceError::InvalidResponse(format!("comment pagination link \"{next}\": {reason}"))
    };
    let next = next.trim();
    if next.is_empty() {
        return Err(invalid("empty link"));
    }
    let placeholder = Url::parse("http://placeholder.invalid/")?;
    let url = placeholder
        .join(next)
        .map_err(|_| invalid("not a valid link"))?;
    let start = url
        .query_pairs()
        .find(|(key, _)| key == "start")
        .and_then(|(_, value)| value.parse::<u32>().ok())
        .ok_or_else(|| invalid("no numeric start offset"))?;
    if start <= current {
        return Err(invalid("offset does not advance"));
    }
    Ok(Some(start))
}

/// The HTTP status of a server-side failure of the first request that
/// justifies retrying without `extensions.resolution`: any 4xx/5xx other than
/// 401, 403 and 404 (which `handle_response` reports as their own variants and
/// which are never retried, as are transport, decoding and URL errors).
fn fallback_status(error: &ConfluenceError) -> Option<u16> {
    match error {
        ConfluenceError::HttpError { status, .. }
            if (400..=599).contains(status) && ![401, 403, 404].contains(status) =>
        {
            Some(*status)
        }
        _ => None,
    }
}

/// Drive `fetch` (one call per offset and expansion, starting at 0) until the
/// server stops returning a next link. Comment IDs are de-duplicated across
/// batches, keeping the first occurrence.
///
/// The first call asks for `extensions.resolution`. If only that call fails
/// with a [`fallback_status`] error, pagination restarts once from `start=0`
/// without the expansion and continues that way; the status is reported in
/// [`CommentsFetch::resolution_fallback`]. Any later failure — including the
/// restarted request — is returned as is, without partial results or retries.
async fn collect_comments<F, Fut>(mut fetch: F) -> Result<CommentsFetch, ConfluenceError>
where
    F: FnMut(u32, Expand) -> Fut,
    Fut: Future<Output = Result<CommentListResponse, ConfluenceError>>,
{
    let mut expand = Expand::WithResolution;
    let mut resolution_fallback = None;
    let mut batch = match fetch(0, expand).await {
        Ok(batch) => batch,
        Err(error) => {
            let Some(status) = fallback_status(&error) else {
                return Err(error);
            };
            expand = Expand::WithoutResolution;
            resolution_fallback = Some(status);
            fetch(0, expand).await?
        }
    };

    let mut seen = HashSet::new();
    let mut comments = Vec::new();
    let mut start = 0;
    loop {
        for comment in batch.results {
            if seen.insert(comment.id.clone()) {
                comments.push(comment);
            }
        }
        let next = batch.links.as_ref().and_then(|links| links.next.as_deref());
        match next_start(next, start)? {
            Some(next_offset) => start = next_offset,
            None => {
                return Ok(CommentsFetch {
                    comments,
                    resolution_fallback,
                })
            }
        }
        batch = fetch(start, expand).await?;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    fn batch(json: &str) -> CommentListResponse {
        serde_json::from_str(json).unwrap()
    }

    fn http_error(status: u16) -> ConfluenceError {
        ConfluenceError::HttpError {
            status,
            message: "secret server body".into(),
        }
    }

    fn query(request: &Request) -> Vec<(String, String)> {
        request
            .url()
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    /// Run `collect_comments` over scripted responses; also returns every
    /// requested `(start, expand)`.
    async fn run(
        script: Vec<Result<CommentListResponse, ConfluenceError>>,
    ) -> (Result<CommentsFetch, ConfluenceError>, Vec<(u32, Expand)>) {
        let mut script: VecDeque<_> = script.into();
        let mut requests = Vec::new();
        let result = collect_comments(|start, expand| {
            requests.push((start, expand));
            let next = script.pop_front().expect("unexpected extra request");
            async move { next }
        })
        .await;
        assert!(script.is_empty(), "scripted responses left unused");
        (result, requests)
    }

    const WITH: Expand = Expand::WithResolution;
    const WITHOUT: Expand = Expand::WithoutResolution;

    #[test]
    fn request_is_a_get_with_all_comment_parameters() {
        let client =
            ConfluenceClient::new("https://wiki.example/confluence", "/rest/api", "t").unwrap();
        let request = client.comments_request("123", 50, WITH).unwrap();

        assert_eq!(request.method(), reqwest::Method::GET);
        assert_eq!(request.url().scheme(), "https");
        assert_eq!(request.url().host_str(), Some("wiki.example"));
        assert_eq!(
            request.url().path(),
            "/confluence/rest/api/content/123/child/comment"
        );
        let pairs = query(&request);
        let get = |key: &str| -> Vec<&str> {
            pairs
                .iter()
                .filter(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
                .collect()
        };
        assert_eq!(get("depth"), ["all"]);
        assert_eq!(get("location"), ["inline", "footer", "resolved"]);
        assert_eq!(
            get("expand"),
            ["body.storage,history,ancestors,extensions.inlineProperties,extensions.resolution"]
        );
        assert_eq!(get("start"), ["50"]);
        assert_eq!(get("limit"), ["25"]);
    }

    #[test]
    fn fallback_request_differs_only_in_dropping_resolution_from_expand() {
        let client =
            ConfluenceClient::new("https://wiki.example/confluence", "/rest/api", "t").unwrap();
        let with = query(&client.comments_request("123", 25, WITH).unwrap());
        let without = query(&client.comments_request("123", 25, WITHOUT).unwrap());

        let expand = |pairs: &[(String, String)]| {
            pairs.iter().find(|(k, _)| k == "expand").unwrap().1.clone()
        };
        assert_eq!(
            expand(&without),
            "body.storage,history,ancestors,extensions.inlineProperties"
        );
        let rest = |pairs: Vec<(String, String)>| {
            pairs
                .into_iter()
                .filter(|(k, _)| k != "expand")
                .collect::<Vec<_>>()
        };
        assert_eq!(rest(with), rest(without));
    }

    #[test]
    fn relative_next_with_context_path_yields_only_the_offset() {
        let response = batch(
            r#"{"results":[],"_links":{"next":"/rest/api/space/ds/content/page?limit=5&start=5","base":"http://localhost:8080/confluence","context":"/confluence"}}"#,
        );
        let next = response.links.as_ref().and_then(|l| l.next.as_deref());
        assert_eq!(next_start(next, 0).unwrap(), Some(5));
    }

    #[test]
    fn absolute_foreign_next_yields_only_the_offset() {
        let next = Some("https://evil.example/steal?limit=25&start=25");
        assert_eq!(next_start(next, 0).unwrap(), Some(25));

        let client =
            ConfluenceClient::new("https://wiki.example/confluence", "/rest/api", "t").unwrap();
        let request = client.comments_request("123", 25, WITH).unwrap();
        assert_eq!(request.url().host_str(), Some("wiki.example"));
        assert!(!request.url().as_str().contains("evil.example"));
    }

    #[test]
    fn only_a_missing_next_ends_pagination_and_blank_ones_are_errors() {
        assert_eq!(next_start(None, 0).unwrap(), None);
        assert!(next_start(Some("  "), 0).is_err());
        assert!(matches!(
            next_start(Some(""), 0),
            Err(ConfluenceError::InvalidResponse(_))
        ));
    }

    #[test]
    fn unreadable_or_non_advancing_next_is_an_error() {
        for (next, current) in [
            ("/rest/api/content/1/child/comment?limit=25", 0),
            ("/x?start=abc", 0),
            ("/x?start=-1", 0),
            ("/x?start=25", 25),
            ("/x?start=10", 25),
        ] {
            let err = next_start(Some(next), current).unwrap_err();
            assert!(
                matches!(err, ConfluenceError::InvalidResponse(_)),
                "{next}: {err}"
            );
        }
    }

    #[tokio::test]
    async fn normal_success_uses_the_resolution_expansion_throughout() {
        let (result, requests) = run(vec![
            Ok(batch(
                r#"{"results":[{"id":"1"},{"id":"2"}],"_links":{"next":"/rest/api/content/9/child/comment?start=2&limit=25"}}"#,
            )),
            Ok(batch(
                r#"{"results":[],"_links":{"next":"/rest/api/content/9/child/comment?start=7"}}"#,
            )),
            Ok(batch(r#"{"results":[{"id":"2"},{"id":"3"}]}"#)),
        ])
        .await;

        let fetched = result.unwrap();
        assert_eq!(requests, [(0, WITH), (2, WITH), (7, WITH)]);
        assert_eq!(fetched.resolution_fallback, None);
        let ids: Vec<&str> = fetched.comments.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["1", "2", "3"]);
    }

    #[tokio::test]
    async fn first_request_server_error_restarts_without_resolution() {
        for status in [400, 405, 500, 502, 599] {
            let (result, requests) = run(vec![
                Err(http_error(status)),
                Ok(batch(
                    r#"{"results":[{"id":"1"}],"_links":{"next":"/x?start=25"}}"#,
                )),
                Ok(batch(r#"{"results":[{"id":"2"}]}"#)),
            ])
            .await;

            let fetched = result.unwrap();
            assert_eq!(
                requests,
                [(0, WITH), (0, WITHOUT), (25, WITHOUT)],
                "status {status}"
            );
            assert_eq!(fetched.resolution_fallback, Some(status));
            assert_eq!(fetched.comments.len(), 2);
        }
    }

    #[tokio::test]
    async fn auth_not_found_and_other_first_request_failures_do_not_fall_back() {
        let failures = [
            ConfluenceError::Unauthorized,
            ConfluenceError::Forbidden,
            ConfluenceError::NotFound("x".into()),
            http_error(401),
            http_error(403),
            http_error(404),
            http_error(302),
            http_error(200),
            ConfluenceError::InvalidResponse("decode".into()),
            reqwest::Client::new()
                .get("not a url")
                .build()
                .map(|_| ())
                .map_err(ConfluenceError::RequestError)
                .unwrap_err(),
            ConfluenceError::JsonError(serde_json::from_str::<u8>("x").unwrap_err()),
        ];
        for failure in failures {
            let shown = failure.to_string();
            let (result, requests) = run(vec![Err(failure)]).await;
            assert!(result.is_err(), "{shown}");
            assert_eq!(requests, [(0, WITH)], "{shown}");
        }
    }

    #[tokio::test]
    async fn failure_after_the_first_batch_is_fatal_in_either_mode() {
        let first = r#"{"results":[{"id":"1"}],"_links":{"next":"/x?start=25"}}"#;

        let (result, requests) = run(vec![Ok(batch(first)), Err(http_error(500))]).await;
        assert!(matches!(
            result,
            Err(ConfluenceError::HttpError { status: 500, .. })
        ));
        assert_eq!(requests, [(0, WITH), (25, WITH)]);

        let (result, requests) = run(vec![
            Err(http_error(500)),
            Ok(batch(first)),
            Err(http_error(500)),
        ])
        .await;
        assert!(matches!(
            result,
            Err(ConfluenceError::HttpError { status: 500, .. })
        ));
        assert_eq!(requests, [(0, WITH), (0, WITHOUT), (25, WITHOUT)]);
    }

    #[tokio::test]
    async fn failed_restart_is_returned_without_another_retry() {
        let (result, requests) = run(vec![Err(http_error(500)), Err(http_error(503))]).await;
        assert!(matches!(
            result,
            Err(ConfluenceError::HttpError { status: 503, .. })
        ));
        assert_eq!(requests, [(0, WITH), (0, WITHOUT)]);
    }

    #[tokio::test]
    async fn repeating_offset_fails_instead_of_looping() {
        let (result, requests) = run(vec![
            Ok(batch(
                r#"{"results":[{"id":"1"}],"_links":{"next":"/x?start=25"}}"#,
            )),
            Ok(batch(
                r#"{"results":[{"id":"1"}],"_links":{"next":"/x?start=25"}}"#,
            )),
        ])
        .await;
        assert!(matches!(result, Err(ConfluenceError::InvalidResponse(_))));
        assert_eq!(requests.len(), 2);
    }

    #[tokio::test]
    async fn zero_comments_is_an_empty_success_without_fallback() {
        let (result, requests) = run(vec![Ok(batch(r#"{"results":[]}"#))]).await;
        let fetched = result.unwrap();
        assert!(fetched.comments.is_empty());
        assert_eq!(fetched.resolution_fallback, None);
        assert_eq!(requests, [(0, WITH)]);
    }
}
