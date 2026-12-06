//! Integration tests for page history. Fixtures are in-memory; there is no
//! HTTP server, socket or token.

use std::future::Future;

use cnowledje::error::ConfluenceError;
use cnowledje::page_history::{
    diff_versions, format_diff_text, format_list_human, format_show_markdown, list_versions,
    show_version, ContentVersion, VersionExpand,
};
use serde_json::{json, Value};

fn version(number: u32, previous: Option<u32>, html: &str) -> Value {
    let mut history = json!({"_expandable": {}});
    if let Some(previous) = previous {
        history["previousVersion"] = json!({"number": previous});
    }
    json!({
        "id": "5000",
        "title": "運用手順",
        "version": {"number": number, "when": "2026-01-02T10:00:00+09:00",
                    "by": {"displayName": "Sato", "username": "sato"}, "message": "手順を更新"},
        "history": history,
        "body": {"storage": {"value": html}},
        "_links": {"base": "https://conf.example/confluence", "webui": "/pages/viewpage.action?pageId=5000"}
    })
}

struct Pages {
    latest: Value,
    old: Vec<(u32, Value)>,
}

impl Pages {
    fn fetch(
        &self,
        number: Option<u32>,
        _expand: VersionExpand,
    ) -> impl Future<Output = Result<ContentVersion, ConfluenceError>> {
        let value = match number {
            None => Some(self.latest.clone()),
            Some(n) => self
                .old
                .iter()
                .find(|(v, _)| *v == n)
                .map(|(_, v)| v.clone()),
        };
        async move {
            value
                .map(|v| serde_json::from_value(v).unwrap())
                .ok_or_else(|| ConfluenceError::NotFound("fixture".into()))
        }
    }
}

fn sample() -> Pages {
    Pages {
        latest: version(7, Some(5), "<p>新手順</p>"),
        old: vec![
            (5, version(5, Some(1), "<p>旧手順</p>")),
            (1, version(1, None, "<p>初版</p>")),
        ],
    }
}

#[tokio::test]
async fn list_json_and_text_match_the_documented_shape() {
    let pages = sample();
    let output = list_versions("42", None, 1, |v, e| pages.fetch(v, e))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&output).unwrap(),
        json!({"page_id": "42", "returned": 1, "next_version": 5, "versions": [
            {"number": 7, "author": "Sato", "when": "2026-01-02T10:00:00+09:00", "message": "手順を更新"}
        ]})
    );
    assert_eq!(
        format_list_human(&output),
        "VERSION  UPDATED                    AUTHOR  MESSAGE\n\
7        2026-01-02T10:00:00+09:00  Sato    手順を更新\n\
Next: --from-version 5\n"
    );

    let last = list_versions("42", Some(5), 5, |v, e| pages.fetch(v, e))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&last).unwrap()["next_version"],
        Value::Null
    );
}

#[tokio::test]
async fn show_json_uses_input_page_id_and_version_url() {
    let pages = sample();
    let output = show_version("https://conf.example/confluence", "42", 5, None, |v, e| {
        pages.fetch(v, e)
    })
    .await
    .unwrap();
    let json = serde_json::to_value(&output).unwrap();
    assert_eq!(json["page_id"], "42");
    assert_eq!(json["title"], "運用手順");
    assert_eq!(json["version"]["number"], 5);
    assert_eq!(json["content_markdown"], "旧手順");
    assert_eq!(
        json["url"],
        "https://conf.example/confluence/pages/viewpage.action?pageId=5000"
    );
    assert!(json.get("id").is_none());
    assert!(json["notice"]
        .as_str()
        .unwrap()
        .contains("reference material"));
    let text = format_show_markdown(&output);
    assert!(text.contains("<!-- Version: 5 | Updated: 2026-01-02T10:00:00+09:00 | Author: Sato"));
    assert!(text.ends_with("\n\n旧手順\n"));
}

#[tokio::test]
async fn diff_text_equals_json_and_is_a_pure_patch() {
    let pages = sample();
    let output = diff_versions("42", Some((5, 7)), None, |v, e| pages.fetch(v, e))
        .await
        .unwrap();
    let expected = "--- page-42-v5.md\n+++ page-42-v7.md\n@@ -1 +1 @@\n-旧手順\n+新手順\n";
    assert_eq!(format_diff_text(&output), expected);
    assert_eq!(
        serde_json::to_value(&output).unwrap(),
        json!({"page_id": "42", "from_version": 5, "to_version": 7, "changed": true, "diff": expected})
    );

    let default = diff_versions("42", None, None, |v, e| pages.fetch(v, e))
        .await
        .unwrap();
    assert_eq!(default.diff, expected);
}

#[tokio::test]
async fn diff_uses_markdown_macros_and_language_selection() {
    let sv = |ja: &str| {
        format!(
            "<ac:structured-macro ac:name=\"sv-translation\"><ac:parameter ac:name=\"language\">ja</ac:parameter><ac:rich-text-body><p>{ja}</p></ac:rich-text-body></ac:structured-macro>\
<ac:structured-macro ac:name=\"sv-translation\"><ac:parameter ac:name=\"language\">en</ac:parameter><ac:rich-text-body><p>english</p></ac:rich-text-body></ac:structured-macro>"
        )
    };
    let pages = Pages {
        latest: version(2, Some(1), &sv("新")),
        old: vec![(1, version(1, None, &sv("旧")))],
    };
    let ja = diff_versions("1", Some((1, 2)), Some("ja"), |v, e| pages.fetch(v, e))
        .await
        .unwrap();
    assert!(ja.changed);
    assert!(ja.diff.contains("-旧\n+新\n"));
    // the English translation is identical in both versions
    let en = diff_versions("1", Some((1, 2)), Some("en"), |v, e| pages.fetch(v, e))
        .await
        .unwrap();
    assert!(!en.changed);
    assert_eq!(en.diff, "");
}

#[tokio::test]
async fn diff_difference_after_many_lines_is_not_truncated() {
    let body = |last: &str| {
        let mut html: String = (1..=80).map(|n| format!("<p>line {n}</p>")).collect();
        html.push_str(&format!("<p>{last}</p>"));
        html
    };
    let pages = Pages {
        latest: version(2, Some(1), &body("final B")),
        old: vec![(1, version(1, None, &body("final A")))],
    };
    let output = diff_versions("1", None, None, |v, e| pages.fetch(v, e))
        .await
        .unwrap();
    assert!(output.changed);
    assert!(output.diff.contains("-final A\n+final B\n"));
}

#[tokio::test]
async fn failures_have_stable_kinds() {
    let pages = sample();
    let err = show_version("https://conf.example", "42", 99, None, |v, e| {
        pages.fetch(v, e)
    })
    .await
    .unwrap_err();
    assert_eq!(err.kind(), "not_found");

    let mut broken = sample();
    broken.latest["history"] = json!({"_expandable": {"previousVersion": ""}});
    let err = list_versions("42", None, 5, |v, e| broken.fetch(v, e))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), "invalid_response");

    let single = Pages {
        latest: version(1, None, "<p>x</p>"),
        old: vec![],
    };
    let err = diff_versions("42", None, None, |v, e| single.fetch(v, e))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), "invalid_arguments");
}

fn large_body(last: &str) -> String {
    let mut html: String = (1..=4000)
        .map(|n| format!("<p>paragraph number {n} with some padding text</p>"))
        .collect();
    html.push_str(&format!("<p>{last}</p>"));
    html
}

#[tokio::test]
async fn show_outputs_bodies_over_fifty_thousand_chars_in_full() {
    let pages = Pages {
        latest: version(2, Some(1), &large_body("LAST LINE")),
        old: vec![(1, version(1, None, &large_body("OLD LAST LINE")))],
    };
    for number in [1, 2] {
        let output = show_version("https://conf.example", "1", number, None, |v, e| {
            pages.fetch(v, e)
        })
        .await
        .unwrap();
        assert!(output.content_markdown.chars().count() > 50_000);
        let json = serde_json::to_value(&output).unwrap();
        let markdown = json["content_markdown"].as_str().unwrap();
        let last = if number == 1 {
            "OLD LAST LINE"
        } else {
            "LAST LINE"
        };
        assert!(markdown.trim_end().ends_with(last));
        assert!(!markdown.contains("truncated"));
        assert!(format_show_markdown(&output).trim_end().ends_with(last));
    }
}

#[tokio::test]
async fn diff_detects_a_difference_after_fifty_thousand_chars() {
    let pages = Pages {
        latest: version(2, Some(1), &large_body("final B")),
        old: vec![(1, version(1, None, &large_body("final A")))],
    };
    let output = diff_versions("1", None, None, |v, e| pages.fetch(v, e))
        .await
        .unwrap();
    assert!(output.changed);
    assert!(output.diff.contains("-final A\n+final B\n"));
    assert_eq!(output.diff.matches("@@").count(), 2);
}
