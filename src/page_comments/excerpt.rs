use std::collections::HashMap;

use regex::Regex;
use scraper::Html;

/// Text under each `<ac:inline-comment-marker ac:ref="…">` of a page's
/// storage HTML, indexed once per page. Only exact `ac:ref` matches that
/// resolve to a single non-empty text are returned; nothing is guessed.
#[derive(Debug, Default)]
pub struct MarkerIndex {
    texts: HashMap<String, Vec<String>>,
}

impl MarkerIndex {
    pub fn from_storage(storage_html: &str) -> Self {
        let marker = Regex::new(
            r"(?s)<ac:inline-comment-marker\b([^>]*?)(?:/>|>(.*?)</ac:inline-comment-marker>)",
        )
        .expect("static regex");
        let reference =
            Regex::new(r#"ac:ref\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("static regex");

        let mut texts: HashMap<String, Vec<String>> = HashMap::new();
        for caps in marker.captures_iter(storage_html) {
            let Some(attr) = reference.captures(&caps[1]) else {
                continue;
            };
            let key = attr
                .get(1)
                .or_else(|| attr.get(2))
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            let inner = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let text: String = Html::parse_fragment(inner)
                .root_element()
                .text()
                .collect::<String>()
                .trim()
                .to_string();
            texts.entry(key).or_default().push(text);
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
