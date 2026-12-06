use std::collections::HashMap;

use regex::Regex;
use scraper::{ElementRef, Html};

const MARKER_TAG: &str = "ac:inline-comment-marker";

/// Text under each real `<ac:inline-comment-marker ac:ref="…">` element of a
/// page's storage HTML, indexed once per page. Only exact `ac:ref` matches
/// that resolve to a single non-empty text are returned; nothing is guessed.
///
/// The storage is parsed as a document, so marker-looking text inside CDATA
/// (code macros), HTML comments or escaped text is never indexed.
#[derive(Debug, Default)]
pub struct MarkerIndex {
    texts: HashMap<String, Vec<String>>,
}

impl MarkerIndex {
    pub fn from_storage(storage_html: &str) -> Self {
        // An HTML parser reads `<![CDATA[…]]>` as a bogus comment that ends at
        // the first `>`, which would leak CDATA content into the markup.
        let cdata = Regex::new(r"(?s)<!\[CDATA\[.*?\]\]>").expect("static regex");
        let without_cdata = cdata.replace_all(storage_html, "");
        // Self-closing is not meaningful for unknown HTML elements and would
        // make the marker swallow the following content.
        let self_closing =
            Regex::new(r"(?i)<ac:inline-comment-marker\b([^>]*?)/>").expect("static regex");
        let normalized = self_closing.replace_all(
            &without_cdata,
            "<ac:inline-comment-marker$1></ac:inline-comment-marker>",
        );

        let document = Html::parse_fragment(&normalized);
        let mut texts: HashMap<String, Vec<String>> = HashMap::new();
        for node in document.tree.nodes() {
            let Some(element) = ElementRef::wrap(node) else {
                continue;
            };
            if element.value().name() != MARKER_TAG {
                continue;
            }
            let Some(reference) = element.value().attr("ac:ref") else {
                continue;
            };
            let text = element.text().collect::<String>().trim().to_string();
            texts.entry(reference.to_string()).or_default().push(text);
        }
        Self { texts }
    }

    /// The marker text for `marker_ref`, if exactly one marker has it and its
    /// text is non-empty.
    pub fn lookup(&self, marker_ref: &str) -> Option<&str> {
        match self.texts.get(marker_ref)?.as_slice() {
            [only] if !only.is_empty() => Some(only.as_str()),
            _ => None,
        }
    }
}
