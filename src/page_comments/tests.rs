use serde_json::{json, Value};

use super::*;

const PAGE: &str = "100";

fn raw(value: Value) -> RawComment {
    serde_json::from_value(value).unwrap()
}

fn ancestors(list: &[(&str, &str)]) -> Value {
    Value::Array(
        list.iter()
            .map(|(id, kind)| json!({"id": id, "type": kind}))
            .collect(),
    )
}

fn comment(id: &str, location: Option<&str>, chain: Option<&[(&str, &str)]>) -> Value {
    let mut v = json!({
        "id": id,
        "body": {"storage": {"value": format!("<p>body {id}</p>")}},
        "history": {"createdBy": {"displayName": "Aki"}, "createdDate": "2025-04-01T09:15:00.123+09:00"},
        "extensions": {},
    });
    if let Some(location) = location {
        v["extensions"]["location"] = json!(location);
    }
    if let Some(chain) = chain {
        v["ancestors"] = ancestors(chain);
    }
    v
}

fn build(comments: Vec<Value>) -> Vec<PageCommentOutput> {
    let raw: Vec<RawComment> = comments.into_iter().map(raw).collect();
    build_comments(PAGE, &raw, "", None, true)
}

fn cm(id: &str) -> (&str, &'static str) {
    (id, "comment")
}

fn parent_of<'a>(out: &'a [PageCommentOutput], id: &str) -> Option<&'a str> {
    out.iter()
        .find(|c| c.id == id)
        .unwrap()
        .parent_id
        .as_deref()
}

#[test]
fn inline_footer_and_replies_are_linked_by_id() {
    let page = ("100", "page");
    let out = build(vec![
        comment("41", Some("inline"), Some(&[page])),
        comment("42", Some("inline"), Some(&[page, ("41", "comment")])),
        comment("50", Some("footer"), Some(&[page])),
        comment("51", Some("footer"), Some(&[page, ("50", "comment")])),
    ]);

    assert_eq!(parent_of(&out, "41"), Some(PAGE));
    assert_eq!(parent_of(&out, "42"), Some("41"));
    assert_eq!(parent_of(&out, "50"), Some(PAGE));
    assert_eq!(parent_of(&out, "51"), Some("50"));
    assert_eq!(out[0].kind, CommentKind::Inline);
    assert_eq!(out[3].kind, CommentKind::Footer);
    assert_eq!(out[1].body_markdown, "body 42");
    assert_eq!(out[1].author.as_deref(), Some("Aki"));
    assert_eq!(
        out[1].created.as_deref(),
        Some("2025-04-01T09:15:00.123+09:00")
    );
}

#[test]
fn reply_to_reply_is_independent_of_ancestor_order() {
    let page = ("100", "page");
    let root = ("1", "comment");
    let mid = ("2", "comment");
    for chain in [[page, root, mid], [mid, root, page], [root, page, mid]] {
        let out = build(vec![
            comment("1", Some("footer"), Some(&[page])),
            comment("2", Some("footer"), Some(&[page, root])),
            comment("3", Some("footer"), Some(&chain)),
        ]);
        assert_eq!(parent_of(&out, "3"), Some("2"), "{chain:?}");
    }
}

#[test]
fn deeper_reply_chain_resolves_every_level() {
    let out = build(vec![
        comment("1", Some("inline"), Some(&[("100", "page")])),
        comment("2", Some("inline"), Some(&[cm("1"), ("100", "page")])),
        comment(
            "3",
            Some("inline"),
            Some(&[cm("2"), cm("1"), ("100", "page")]),
        ),
        comment(
            "4",
            Some("inline"),
            Some(&[("100", "page"), cm("1"), cm("3"), cm("2")]),
        ),
    ]);
    assert_eq!(parent_of(&out, "2"), Some("1"));
    assert_eq!(parent_of(&out, "3"), Some("2"));
    assert_eq!(parent_of(&out, "4"), Some("3"));
}

#[test]
fn parent_in_a_later_batch_position_is_still_found() {
    let out = build(vec![
        comment("3", Some("footer"), Some(&[cm("1"), cm("2")])),
        comment("2", Some("footer"), Some(&[cm("1")])),
        comment("1", Some("footer"), Some(&[])),
    ]);
    assert_eq!(parent_of(&out, "3"), Some("2"));
    assert_eq!(parent_of(&out, "1"), Some(PAGE));
}

#[test]
fn ambiguous_or_missing_parent_candidates_give_null() {
    let out = build(vec![
        comment("1", Some("footer"), Some(&[])),
        comment("2", Some("footer"), Some(&[cm("1")])),
        comment("9", Some("footer"), Some(&[cm("1"), cm("8")])),
    ]);
    assert_eq!(parent_of(&out, "9"), None);

    let out = build(vec![
        comment("1", Some("footer"), Some(&[])),
        comment("5", Some("footer"), Some(&[cm("1"), cm("7"), cm("8")])),
    ]);
    assert_eq!(parent_of(&out, "5"), None);

    let out = build(vec![
        comment("1", Some("footer"), Some(&[])),
        comment("2", Some("footer"), Some(&[cm("1")])),
        comment("3", Some("footer"), Some(&[cm("1")])),
        comment("4", Some("footer"), Some(&[cm("1"), cm("2"), cm("3")])),
    ]);
    assert_eq!(parent_of(&out, "4"), None);
}

#[test]
fn single_comment_ancestor_is_the_parent_even_if_not_fetched() {
    let out = build(vec![comment(
        "42",
        Some("footer"),
        Some(&[("100", "page"), ("41", "comment")]),
    )]);
    assert_eq!(parent_of(&out, "42"), Some("41"));
}

#[test]
fn missing_ancestors_key_is_unknown_but_empty_list_is_top_level() {
    let out = build(vec![
        comment("1", Some("footer"), None),
        comment("2", Some("footer"), Some(&[])),
    ]);
    assert_eq!(parent_of(&out, "1"), None);
    assert_eq!(parent_of(&out, "2"), Some(PAGE));
}

#[test]
fn ancestor_without_type_counts_only_when_it_is_a_fetched_comment() {
    let mut reply = comment("2", Some("footer"), None);
    reply["ancestors"] = json!([{"id": "100"}, {"id": "1"}]);
    let out = build(vec![comment("1", Some("footer"), Some(&[])), reply]);
    assert_eq!(parent_of(&out, "2"), Some("1"));
}

#[test]
fn kind_is_inherited_from_the_parent_or_stays_unknown() {
    let out = build(vec![
        comment("1", Some("inline"), Some(&[])),
        comment("2", None, Some(&[cm("1")])),
        comment("3", None, Some(&[cm("1"), cm("2")])),
        comment("7", None, Some(&[])),
        comment("8", None, None),
    ]);
    assert_eq!(out[1].kind, CommentKind::Inline);
    assert_eq!(out[2].kind, CommentKind::Inline);
    assert_eq!(out[3].kind, CommentKind::Unknown);
    assert_eq!(out[4].kind, CommentKind::Unknown);
}

#[test]
fn missing_location_with_inline_properties_is_inline() {
    let mut v = comment("1", None, Some(&[]));
    v["extensions"]["inlineProperties"] = json!({"markerRef": "abc"});
    assert_eq!(build(vec![v])[0].kind, CommentKind::Inline);
}

#[test]
fn author_falls_back_to_username_and_created_date_is_never_the_version() {
    let mut v = comment("1", Some("footer"), Some(&[]));
    v["history"] =
        json!({"createdBy": {"username": "aki"}, "createdDate": "2025-01-01T00:00:00.000Z"});
    v["version"] = json!({"by": {"displayName": "Editor"}, "when": "2026-01-01"});
    let out = build(vec![v]);
    assert_eq!(out[0].author.as_deref(), Some("aki"));
    assert_eq!(out[0].created.as_deref(), Some("2025-01-01T00:00:00.000Z"));

    let mut v = comment("2", Some("footer"), Some(&[]));
    v.as_object_mut().unwrap().remove("history");
    v["version"] = json!({"by": {"displayName": "Editor"}, "when": "2026-01-01"});
    let out = build(vec![v]);
    assert_eq!(out[0].author, None);
    assert_eq!(out[0].created, None);
}

#[test]
fn resolution_status_is_passed_through_and_absence_stays_null() {
    let mut resolved = comment("1", Some("inline"), Some(&[]));
    resolved["extensions"]["resolution"] = json!({"status": "resolved"});
    let mut odd = comment("2", Some("inline"), Some(&[]));
    odd["extensions"]["resolution"] = json!({"status": "dangling"});
    let mut weird = comment("3", Some("inline"), Some(&[]));
    weird["extensions"]["resolution"] = json!({"status": "something-new"});
    let plain = comment("4", Some("inline"), Some(&[]));

    let out = build(vec![resolved, odd, weird, plain]);
    let statuses: Vec<_> = out.iter().map(|c| c.resolution_status.as_deref()).collect();
    assert_eq!(
        statuses,
        [
            Some("resolved"),
            Some("dangling"),
            Some("something-new"),
            None
        ]
    );
}

fn inline_with(extra: Value) -> RawComment {
    let mut v = comment("1", Some("inline"), Some(&[]));
    v["extensions"]["inlineProperties"] = extra;
    raw(v)
}

#[test]
fn selection_prefers_original_selection_then_unique_marker_text() {
    let storage = r#"<p>前 <ac:inline-comment-marker ac:ref="m-1">再起動&amp;前</ac:inline-comment-marker> 後</p>"#;

    let c = inline_with(json!({"originalSelection": "元の選択", "markerRef": "m-1"}));
    assert_eq!(
        build_comments(PAGE, &[c], storage, None, true)[0]
            .selection
            .as_deref(),
        Some("元の選択")
    );

    let c = inline_with(json!({"originalSelection": "", "markerRef": "m-1"}));
    assert_eq!(
        build_comments(PAGE, &[c], storage, None, true)[0]
            .selection
            .as_deref(),
        Some("再起動&前")
    );

    let c = inline_with(json!({"markerRef": "m-1"}));
    assert_eq!(
        build_comments(PAGE, &[c], storage, None, true)[0]
            .selection
            .as_deref(),
        Some("再起動&前")
    );
}

#[test]
fn selection_is_null_without_an_exact_unique_marker() {
    let storage = r#"<ac:inline-comment-marker ac:ref="m-1">a</ac:inline-comment-marker><ac:inline-comment-marker ac:ref="dup">x</ac:inline-comment-marker><ac:inline-comment-marker ac:ref="dup">y</ac:inline-comment-marker>"#;
    for marker in ["m-10", "m", "gone", "dup"] {
        let c = inline_with(json!({ "markerRef": marker }));
        assert_eq!(
            build_comments(PAGE, &[c], storage, None, true)[0].selection,
            None,
            "{marker}"
        );
    }
    let c = inline_with(json!({"markerRef": "m-1"}));
    assert_eq!(
        build_comments(PAGE, &[c], "", None, true)[0].selection,
        None
    );
}

#[test]
fn marker_text_may_contain_markup_and_self_closing_markers_are_skipped() {
    let storage = r#"<ac:inline-comment-marker ac:ref="empty"/><ac:inline-comment-marker ac:ref="m"><strong>a</strong> b</ac:inline-comment-marker>"#;
    let index = MarkerIndex::from_storage(storage);
    assert_eq!(index.lookup("m"), Some("a b"));
    assert_eq!(index.lookup("empty"), None);
}

#[test]
fn missing_body_is_empty_text_and_language_is_applied_to_translations() {
    let mut v = comment("1", Some("footer"), Some(&[]));
    v.as_object_mut().unwrap().remove("body");
    assert_eq!(build(vec![v])[0].body_markdown, "");

    let html = r#"<ac:structured-macro ac:name="sv-translation"><ac:parameter ac:name="language">en</ac:parameter><ac:rich-text-body><p>English</p></ac:rich-text-body></ac:structured-macro><ac:structured-macro ac:name="sv-translation"><ac:parameter ac:name="language">ja</ac:parameter><ac:rich-text-body><p>日本語</p></ac:rich-text-body></ac:structured-macro>"#;
    let mut v = comment("1", Some("footer"), Some(&[]));
    v["body"]["storage"]["value"] = json!(html);
    let c = raw(v);
    let ja = build_comments(PAGE, std::slice::from_ref(&c), "", Some("ja"), true);
    assert!(ja[0].body_markdown.contains("日本語"));
    assert!(!ja[0].body_markdown.contains("English"));
}

fn sample_output(comments: Vec<PageCommentOutput>) -> PageCommentsOutput {
    PageCommentsOutput::new(
        PAGE.into(),
        "運用手順".into(),
        "https://wiki.example/pages/100".into(),
        Some("2025-04-03T11:00:00.000Z".into()),
        comments,
    )
}

fn out(id: &str, parent: Option<&str>, kind: CommentKind, body: &str) -> PageCommentOutput {
    PageCommentOutput {
        id: id.into(),
        parent_id: parent.map(str::to_string),
        kind,
        author: Some("Aki".into()),
        created: Some("2025-04-01T09:15:00.123+09:00".into()),
        selection: None,
        resolution_status: None,
        body_markdown: body.into(),
    }
}

#[test]
fn markdown_and_plain_distinguish_root_reply_unknown_parent_and_unknown_kind() {
    let mut inline = out("41", Some(PAGE), CommentKind::Inline, "監視を止めますか？");
    inline.selection = Some("再起動前".into());
    inline.resolution_status = Some("resolved".into());
    let comments = vec![
        inline,
        out("42", Some("41"), CommentKind::Inline, "はい。"),
        out("50", Some(PAGE), CommentKind::Footer, "全体確認"),
        out("60", None, CommentKind::Footer, "親不明"),
        out("70", Some(PAGE), CommentKind::Unknown, "種別不明"),
    ];
    let output = sample_output(comments);

    let md = render_markdown(&output);
    assert!(md.contains("## Comments — 運用手順"));
    assert!(md.contains("### Inline #41 · Aki · 2025-04-01T09:15:00.123+09:00 · resolved"));
    assert!(md.contains("> Selection: 再起動前"));
    assert!(md.contains("### Reply #42 → #41 · inline · Aki · 2025-04-01T09:15:00.123+09:00"));
    assert!(md.contains("### Footer #50 · Aki · 2025-04-01T09:15:00.123+09:00\n"));
    assert!(md.contains("### Comment #60 (parent unknown) · footer · Aki"));
    assert!(md.contains("### Comment #70 (kind unknown) · Aki"));
    assert!(!md.contains("truncated"));

    let plain = render_plain(&output);
    assert!(plain.contains(
        "Inline #41 | Aki | 2025-04-01T09:15:00.123+09:00 | resolved\nSelection: 再起動前\n監視を止めますか？"
    ));
    assert!(
        plain.contains("Reply #42 to #41 | inline | Aki | 2025-04-01T09:15:00.123+09:00\nはい。")
    );
    assert!(plain.contains("Comment #60 (parent unknown) | footer | Aki"));
    assert!(plain.contains("Comment #70 (kind unknown) | Aki"));
    assert!(!plain.contains("<!--") && !plain.contains("##"));
}

#[test]
fn zero_comments_render_explicitly_in_every_format() {
    let output = sample_output(vec![]);
    assert!(render_markdown(&output).contains("(no comments)"));
    assert_eq!(render_plain(&output), "(no comments)\n");
    let json: Value = serde_json::to_value(&output).unwrap();
    assert_eq!(json["comments"], json!([]));
}

#[test]
fn json_output_has_the_flat_documented_shape() {
    let mut c = out("41", Some(PAGE), CommentKind::Inline, "本文");
    c.selection = Some("再起動前".into());
    let mut unknown = out("42", None, CommentKind::Unknown, "");
    unknown.author = None;
    unknown.created = None;
    let json: Value = serde_json::to_value(sample_output(vec![c, unknown])).unwrap();

    assert_eq!(json["page_id"], "100");
    assert_eq!(json["title"], "運用手順");
    assert_eq!(json["last_modified"], "2025-04-03T11:00:00.000Z");
    assert_eq!(json["notice"], NOTICE);
    assert!(json.get("omitted_comments").is_none());
    assert_eq!(
        json["comments"][0],
        json!({
            "id": "41", "parent_id": "100", "kind": "inline", "author": "Aki",
            "created": "2025-04-01T09:15:00.123+09:00", "selection": "再起動前",
            "resolution_status": null, "body_markdown": "本文"
        })
    );
    assert_eq!(
        json["comments"][1],
        json!({
            "id": "42", "parent_id": null, "kind": "unknown", "author": null,
            "created": null, "selection": null,
            "resolution_status": null, "body_markdown": ""
        })
    );
}

#[test]
fn comment_list_response_decodes_next_link_and_tolerates_sparse_comments() {
    let response: CommentListResponse = serde_json::from_str(
        r#"{"results":[{"id":"1"}],"_links":{"next":"/rest/api/x?start=5","base":"http://h/confluence"}}"#,
    )
    .unwrap();
    assert_eq!(
        response.links.unwrap().next.as_deref(),
        Some("/rest/api/x?start=5")
    );
    assert!(response.results[0].ancestors.is_none());
}

#[test]
fn location_other_than_inline_or_footer_does_not_decide_the_kind() {
    let mut resolved = comment("1", Some("resolved"), Some(&[]));
    resolved["extensions"]["inlineProperties"] = json!({"markerRef": "m"});
    let bare = comment("2", Some("resolved"), Some(&[]));
    let out = build(vec![resolved, bare]);
    assert_eq!(out[0].kind, CommentKind::Inline);
    assert_eq!(out[1].kind, CommentKind::Unknown);
}

#[test]
fn unexpected_extension_shapes_behave_like_absent_fields() {
    let mut v = comment("1", None, Some(&[]));
    v["extensions"] = json!({
        "location": ["inline"],
        "resolution": "resolved",
        "inlineProperties": "oops"
    });
    let mut w = comment("2", Some("footer"), Some(&[]));
    w["extensions"]["resolution"] = json!({"status": 7});
    w["extensions"]["inlineProperties"] = json!({"originalSelection": 1, "markerRef": null});
    let mut x = comment("3", Some("footer"), Some(&[]));
    x["extensions"] = json!("not an object");

    let out = build(vec![v, w, x]);
    assert_eq!(out[0].kind, CommentKind::Unknown);
    for c in &out {
        assert_eq!(c.resolution_status, None);
        assert_eq!(c.selection, None);
    }
    assert_eq!(out[1].kind, CommentKind::Footer);
}

#[test]
fn reply_with_empty_selection_properties_and_footer_without_properties() {
    let mut reply = comment(
        "2",
        Some("inline"),
        Some(&[("1", "comment"), ("100", "page")]),
    );
    reply["extensions"]["inlineProperties"] = json!({"originalSelection": "", "markerRef": ""});
    let footer = comment("3", Some("footer"), Some(&[("100", "page")]));
    let out = build(vec![comment("1", Some("inline"), Some(&[])), reply, footer]);
    assert_eq!(out[1].kind, CommentKind::Inline);
    assert_eq!(out[1].selection, None);
    assert_eq!(parent_of(&out, "2"), Some("1"));
    assert_eq!(parent_of(&out, "3"), Some(PAGE));
}

#[test]
fn thread_spanning_batches_links_regardless_of_arrival_position() {
    // Reply-to-reply (batch 1) arrives before its parent and root (batch 2).
    let out = build(vec![
        comment(
            "30",
            Some("footer"),
            Some(&[("20", "comment"), ("10", "comment"), ("100", "page")]),
        ),
        comment(
            "20",
            Some("footer"),
            Some(&[("10", "comment"), ("100", "page")]),
        ),
        comment("10", Some("footer"), Some(&[("100", "page")])),
    ]);
    assert_eq!(parent_of(&out, "30"), Some("20"));
    assert_eq!(parent_of(&out, "20"), Some("10"));
    assert_eq!(parent_of(&out, "10"), Some(PAGE));
}

fn long_text(tail: &str) -> String {
    format!("{}{}", "日本語😀".repeat(15_000), tail)
}

#[test]
fn long_bodies_selections_and_late_replies_are_never_truncated() {
    let body = long_text("END-BODY");
    let selection = long_text("END-SELECTION");
    let mut root = comment("1", Some("inline"), Some(&[]));
    root["body"]["storage"]["value"] = json!(format!("<p>{body}</p>"));
    root["extensions"]["inlineProperties"] = json!({ "originalSelection": selection });
    let late = comment(
        "2",
        Some("inline"),
        Some(&[("1", "comment"), ("100", "page")]),
    );
    let raw: Vec<RawComment> = vec![raw(root), raw(late)];
    let fetched = CommentsFetch {
        comments: raw,
        resolution_fallback: None,
    };
    let page = CommentsPage {
        page_id: PAGE,
        title: "T",
        url: "https://wiki.example/pages/100",
        last_modified: Some("2025-04-03T11:00:00.000Z"),
        storage_html: "",
    };

    for format in [
        CommentsFormat::Markdown,
        CommentsFormat::Plain,
        CommentsFormat::Json,
    ] {
        let report = build_report(&page, &fetched, &format, None).unwrap();
        assert!(report.stdout.contains("END-BODY"), "{format:?}");
        assert!(report.stdout.contains("END-SELECTION"), "{format:?}");
        assert!(report.stdout.contains("body 2"), "{format:?}");
        assert!(!report.stdout.contains("truncated"), "{format:?}");
        assert!(!report.stdout.contains("omitted"), "{format:?}");
        assert_eq!(report.warning, None);
    }
}

fn fixture_with_resolution() -> Vec<RawComment> {
    let mut resolved = comment("41", Some("inline"), Some(&[]));
    resolved["extensions"]["resolution"] = json!({"status": "resolved"});
    resolved["extensions"]["inlineProperties"] = json!({"originalSelection": "再起動前"});
    let reply = comment(
        "42",
        Some("inline"),
        Some(&[("41", "comment"), ("100", "page")]),
    );
    vec![raw(resolved), raw(reply)]
}

fn report(fetched: &CommentsFetch, format: &CommentsFormat) -> CommentsReport {
    let page = CommentsPage {
        page_id: PAGE,
        title: "運用手順",
        url: "https://wiki.example/pages/100",
        last_modified: None,
        storage_html: "",
    };
    build_report(&page, fetched, format, None).unwrap()
}

#[test]
fn fallback_retrieval_reports_every_resolution_status_as_null_and_warns_once() {
    let fetched = CommentsFetch {
        comments: fixture_with_resolution(),
        resolution_fallback: Some(500),
    };
    let expected = "warning: comment request with extensions.resolution returned HTTP 500; comments were retrieved without resolution status.";

    let json_report = report(&fetched, &CommentsFormat::Json);
    assert_eq!(json_report.warning.as_deref(), Some(expected));
    let parsed: Value = serde_json::from_str(&json_report.stdout).unwrap();
    for c in parsed["comments"].as_array().unwrap() {
        assert_eq!(c["resolution_status"], Value::Null);
    }
    assert_eq!(parsed["comments"][0]["selection"], "再起動前");
    assert_eq!(parsed["comments"][1]["parent_id"], "41");
    assert!(parsed.get("warning").is_none() && parsed.get("mode").is_none());

    for format in [CommentsFormat::Markdown, CommentsFormat::Plain] {
        let r = report(&fetched, &format);
        assert_eq!(r.warning.as_deref(), Some(expected));
        assert!(!r.stdout.contains("resolved") && !r.stdout.contains("warning"));
        assert!(r.stdout.contains("#41") && r.stdout.contains("再起動前"));
    }
}

#[test]
fn normal_retrieval_keeps_resolution_and_emits_no_warning() {
    let fetched = CommentsFetch {
        comments: fixture_with_resolution(),
        resolution_fallback: None,
    };
    let r = report(&fetched, &CommentsFormat::Json);
    assert_eq!(r.warning, None);
    let parsed: Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(parsed["comments"][0]["resolution_status"], "resolved");
    assert_eq!(parsed["comments"][1]["resolution_status"], Value::Null);
}

#[test]
fn created_timestamps_are_preserved_verbatim_in_every_format() {
    let fetched = CommentsFetch {
        comments: fixture_with_resolution(),
        resolution_fallback: None,
    };
    for format in [
        CommentsFormat::Markdown,
        CommentsFormat::Plain,
        CommentsFormat::Json,
    ] {
        let r = report(&fetched, &format);
        assert!(
            r.stdout.contains("2025-04-01T09:15:00.123+09:00"),
            "{format:?}"
        );
    }
}

#[test]
fn a_batch_without_results_is_rejected_instead_of_read_as_empty() {
    assert!(serde_json::from_str::<CommentListResponse>("{}").is_err());
    assert!(serde_json::from_str::<CommentListResponse>(r#"{"_links":{}}"#).is_err());
}

#[test]
fn markers_inside_cdata_comments_or_escaped_text_are_not_indexed() {
    let fake = r#"<ac:inline-comment-marker ac:ref="m">サンプル</ac:inline-comment-marker>"#;
    let storage = format!(
        r#"<ac:structured-macro ac:name="code"><ac:plain-text-body><![CDATA[x > y; {fake}]]></ac:plain-text-body></ac:structured-macro><!-- {fake} --><p>&lt;ac:inline-comment-marker ac:ref="m"&gt;エスケープ&lt;/ac:inline-comment-marker&gt;</p>"#
    );
    assert_eq!(MarkerIndex::from_storage(&storage).lookup("m"), None);

    let c = inline_with(json!({"markerRef": "m"}));
    assert_eq!(
        build_comments(PAGE, &[c], &storage, None, true)[0].selection,
        None
    );
}

#[test]
fn only_the_real_marker_counts_when_cdata_contains_a_lookalike() {
    let storage = r#"<ac:structured-macro ac:name="code"><ac:plain-text-body><![CDATA[<ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker>]]></ac:plain-text-body></ac:structured-macro><p>前<ac:inline-comment-marker ac:ref="m">本物</ac:inline-comment-marker>後</p>"#;
    let index = MarkerIndex::from_storage(storage);
    assert_eq!(index.lookup("m"), Some("本物"));
}

#[test]
fn self_closing_marker_does_not_swallow_following_text() {
    let storage = r#"<p><ac:inline-comment-marker ac:ref="e"/>後続の文</p><p><ac:inline-comment-marker ac:ref="m">対象</ac:inline-comment-marker></p>"#;
    let index = MarkerIndex::from_storage(storage);
    assert_eq!(index.lookup("e"), None);
    assert_eq!(index.lookup("m"), Some("対象"));
}

const REAL: &str =
    r#"<p>前<ac:inline-comment-marker ac:ref="m">実</ac:inline-comment-marker>後</p>"#;

fn lookup(storage: &str, marker_ref: &str) -> Option<String> {
    MarkerIndex::from_storage(storage)
        .lookup(marker_ref)
        .map(str::to_string)
}

#[test]
fn comment_with_cdata_lookalike_does_not_create_a_marker() {
    let comment = r#"<!-- -<![CDATA[x]]>-> <ac:inline-comment-marker ac:ref="m">fake</ac:inline-comment-marker> -->"#;
    assert_eq!(lookup(comment, "m"), None);
    assert_eq!(
        lookup(&format!("{comment}{REAL}"), "m").as_deref(),
        Some("実")
    );
}

#[test]
fn cdata_opener_inside_a_comment_does_not_swallow_the_real_marker() {
    let storage = format!(
        r#"<!-- <![CDATA[ -->{REAL}<ac:structured-macro ac:name="code"><ac:plain-text-body><![CDATA[code]]></ac:plain-text-body></ac:structured-macro>"#
    );
    assert_eq!(lookup(&storage, "m").as_deref(), Some("実"));
}

#[test]
fn opaque_regions_around_a_real_marker_do_not_change_the_result() {
    let fake = r#"<ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker>"#;
    let storage = format!(
        r#"<ac:structured-macro ac:name="code"><ac:plain-text-body><![CDATA[a > b <!-- {fake} ]]></ac:plain-text-body></ac:structured-macro><!-- {fake} -->{REAL}<p title="{fake_attr}">&lt;ac:inline-comment-marker ac:ref="m"&gt;逸&lt;/ac:inline-comment-marker&gt;</p>"#,
        fake_attr = r#"&lt;ac:inline-comment-marker ac:ref=&quot;m&quot;&gt;"#
    );
    assert_eq!(lookup(&storage, "m").as_deref(), Some("実"));
}

#[test]
fn tag_and_attribute_boundaries_are_exact() {
    let tricky = r#"<ac:inline-comment-marker
        title="x/>y"   ac:ref='m'
    >実</ac:inline-comment-marker>"#;
    assert_eq!(lookup(tricky, "m").as_deref(), Some("実"));

    let reordered =
        r#"<ac:inline-comment-marker ac:ref="m" title='a>b'>実</ac:inline-comment-marker>"#;
    assert_eq!(lookup(reordered, "m").as_deref(), Some("実"));

    let near_misses = r#"<ac:inline-comment-marker data-ac:ref="m">a</ac:inline-comment-marker><ac:inline-comment-marker-extra ac:ref="m">b</ac:inline-comment-marker-extra><span ac:ref="m">c</span>"#;
    assert_eq!(lookup(near_misses, "m"), None);

    let storage = r#"<ac:inline-comment-marker ac:ref="m">実</ac:inline-comment-marker>"#;
    assert_eq!(lookup(storage, "M"), None);
    assert_eq!(lookup(storage, "m "), None);
    assert_eq!(lookup(storage, "m").as_deref(), Some("実"));
}

#[test]
fn references_and_text_decode_character_references_exactly_once() {
    let storage = r#"<ac:inline-comment-marker ac:ref="a&amp;b">x</ac:inline-comment-marker><ac:inline-comment-marker ac:ref="t"><strong>A</strong>&amp;&#x42;&amp;lt;</ac:inline-comment-marker>"#;
    assert_eq!(lookup(storage, "a&b").as_deref(), Some("x"));
    assert_eq!(lookup(storage, "a&amp;b"), None);
    assert_eq!(lookup(storage, "t").as_deref(), Some("A&B&lt;"));
}

#[test]
fn nested_markers_keep_their_own_text() {
    let storage = r#"<p><ac:inline-comment-marker ac:ref="o">前<ac:inline-comment-marker ac:ref="i">中</ac:inline-comment-marker>後</ac:inline-comment-marker>外</p>"#;
    assert_eq!(lookup(storage, "o").as_deref(), Some("前中後"));
    assert_eq!(lookup(storage, "i").as_deref(), Some("中"));
}

#[test]
fn a_reference_is_usable_only_for_exactly_one_non_empty_marker() {
    let m = |text: &str| {
        format!(r#"<ac:inline-comment-marker ac:ref="m">{text}</ac:inline-comment-marker>"#)
    };
    assert_eq!(lookup(&m(""), "m"), None);
    assert_eq!(lookup(&m(" \n "), "m"), None);
    assert_eq!(
        lookup(r#"<ac:inline-comment-marker ac:ref="m"/>"#, "m"),
        None
    );
    assert_eq!(lookup(&format!("{}{}", m("同"), m("同")), "m"), None);
    assert_eq!(
        lookup(
            &format!(r#"{}<ac:inline-comment-marker ac:ref="m"/>"#, m("実")),
            "m"
        ),
        None
    );
    let after_self_closing = format!(r#"<ac:inline-comment-marker ac:ref="e"/>後続{}"#, m("実"));
    assert_eq!(lookup(&after_self_closing, "m").as_deref(), Some("実"));
    assert_eq!(lookup(&after_self_closing, "e"), None);
}

#[test]
fn malformed_storage_never_yields_a_guessed_marker() {
    let broken = [
        r#"<!-- <ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker>"#,
        r#"<![CDATA[ <ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker>"#,
        r#"<p title="x><ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker></p>"#,
        r#"<ac:inline-comment-marker ac:ref="m">偽"#,
        r#"<ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker"#,
        r#"<div><ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker></p>"#,
        r#"<div><ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker>"#,
        r#"<ac:inline-comment-marker ac:ref="a" ac:ref="m">偽</ac:inline-comment-marker>"#,
        r#"<ac:inline-comment-marker ac:ref="m">偽</ac:inline-comment-marker></p>"#,
    ];
    for storage in broken {
        assert_eq!(lookup(storage, "m"), None, "{storage}");
    }
    // A valid marker before the break cannot be proven unique, so it is not used either.
    assert_eq!(lookup(&format!("{REAL}<p title=\"x"), "m"), None);
}

#[test]
fn selection_contract_with_broken_or_missing_storage() {
    let broken = "<p><ac:inline-comment-marker ac:ref=\"m\">実";
    let own = inline_with(json!({"originalSelection": "自前", "markerRef": "m"}));
    assert_eq!(
        build_comments(PAGE, &[own], broken, None, true)[0]
            .selection
            .as_deref(),
        Some("自前")
    );

    for props in [
        json!({"markerRef": "m"}),
        json!({"markerRef": ""}),
        json!({"markerRef": "other"}),
        json!({}),
    ] {
        let c = inline_with(props);
        assert_eq!(
            build_comments(PAGE, &[c], broken, None, true)[0].selection,
            None
        );
    }

    let c = inline_with(json!({"markerRef": "m"}));
    assert_eq!(
        build_comments(PAGE, &[c], REAL, None, true)[0]
            .selection
            .as_deref(),
        Some("実")
    );
}

#[test]
fn a_reply_inherits_the_kind_but_not_the_parents_selection() {
    let mut root = comment("1", Some("inline"), Some(&[]));
    root["extensions"]["inlineProperties"] = json!({"originalSelection": "親の対象"});
    let reply = comment("2", None, Some(&[("1", "comment"), ("100", "page")]));
    let out = build(vec![root, reply]);
    assert_eq!(out[1].kind, CommentKind::Inline);
    assert_eq!(out[1].selection, None);
}
