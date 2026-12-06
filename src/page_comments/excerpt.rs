use std::collections::HashMap;

const MARKER_TAG: &str = "ac:inline-comment-marker";
const MARKER_REF: &str = "ac:ref";
const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr", "param",
];

/// Text under each real `<ac:inline-comment-marker ac:ref="…">` element of a
/// page's storage markup, indexed once per page.
///
/// The storage is read left to right by a small tokenizer that distinguishes
/// comments (`<!-- … -->`, ended only by `-->`), CDATA sections (`<![CDATA[ …
/// ]]>`, ended only by `]]>`), start/end/self-closing tags with quoted
/// attribute values, and character data. Only a real start tag can register a
/// marker, so marker-looking text inside comments, CDATA, attribute values or
/// escaped text is never indexed, and nothing is removed or rewritten before
/// matching.
///
/// A lookup succeeds only for an exact `ac:ref` that belongs to exactly one
/// marker element with non-empty text. If the markup is malformed in a way
/// that makes this unprovable (unterminated comment/CDATA/quote/tag, a
/// mismatched end tag, unclosed elements, a repeated `ac:ref` attribute) the
/// whole index stays empty rather than guessing.
#[derive(Debug, Default)]
pub struct MarkerIndex {
    texts: HashMap<String, Vec<String>>,
}

impl MarkerIndex {
    pub fn from_storage(storage_html: &str) -> Self {
        let texts = Tokenizer::new(storage_html).index().unwrap_or_default();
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

struct OpenMarker {
    reference: Option<String>,
    text: String,
}

struct Tokenizer<'a> {
    src: &'a str,
    pos: usize,
}

struct StartTag<'a> {
    name: &'a str,
    reference: Option<String>,
    self_closing: bool,
}

impl<'a> Tokenizer<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    /// Index every marker; `None` when the markup is malformed.
    fn index(mut self) -> Option<HashMap<String, Vec<String>>> {
        let mut texts: HashMap<String, Vec<String>> = HashMap::new();
        let mut elements: Vec<&str> = Vec::new();
        let mut markers: Vec<OpenMarker> = Vec::new();

        while self.pos < self.src.len() {
            let rest = self.rest();
            if let Some(after) = rest.strip_prefix("<!--") {
                let end = after.find("-->")?;
                self.pos += 4 + end + 3;
            } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
                let end = after.find("]]>")?;
                self.pos += 9 + end + 3;
            } else if rest.starts_with("<?") {
                self.pos += rest.find("?>")? + 2;
            } else if rest.starts_with("<!") {
                self.pos += rest.find('>')? + 1;
            } else if let Some(after) = rest.strip_prefix("</") {
                if !after.starts_with(is_name_start) {
                    self.text_char(&mut markers, '<');
                    self.pos += 1;
                    continue;
                }
                let end = after.find('>')?;
                let name = after[..end].split_whitespace().next()?;
                self.pos += 2 + end + 1;
                if VOID_ELEMENTS.contains(&name.to_ascii_lowercase().as_str()) {
                    continue;
                }
                if elements.pop()? != name {
                    return None;
                }
                if name == MARKER_TAG {
                    let marker = markers.pop()?;
                    if let Some(reference) = marker.reference {
                        texts
                            .entry(reference)
                            .or_default()
                            .push(marker.text.trim().to_string());
                    }
                }
            } else if rest.starts_with('<') && rest[1..].starts_with(is_name_start) {
                let tag = self.start_tag()?;
                if tag.name == MARKER_TAG {
                    if tag.self_closing {
                        if let Some(reference) = tag.reference {
                            texts.entry(reference).or_default().push(String::new());
                        }
                    } else {
                        markers.push(OpenMarker {
                            reference: tag.reference,
                            text: String::new(),
                        });
                        elements.push(tag.name);
                    }
                } else if !tag.self_closing
                    && !VOID_ELEMENTS.contains(&tag.name.to_ascii_lowercase().as_str())
                {
                    elements.push(tag.name);
                }
            } else if rest.starts_with('<') {
                self.text_char(&mut markers, '<');
                self.pos += 1;
            } else {
                let end = rest.find('<').unwrap_or(rest.len());
                let decoded = decode_entities(&rest[..end]);
                for marker in &mut markers {
                    marker.text.push_str(&decoded);
                }
                self.pos += end;
            }
        }

        if elements.is_empty() && markers.is_empty() {
            Some(texts)
        } else {
            None
        }
    }

    fn text_char(&self, markers: &mut [OpenMarker], c: char) {
        for marker in markers {
            marker.text.push(c);
        }
    }

    /// Parse a start tag at the cursor (`<` followed by a name start).
    /// Attribute values may be quoted and may contain `>` and `/`.
    fn start_tag(&mut self) -> Option<StartTag<'a>> {
        let src = self.src;
        let bytes = src.as_bytes();
        let mut i = self.pos + 1;
        let name_start = i;
        while i < bytes.len() && !is_tag_space(bytes[i]) && bytes[i] != b'>' && bytes[i] != b'/' {
            i += 1;
        }
        let name = &src[name_start..i];
        let mut reference: Option<String> = None;
        let mut seen_reference = false;

        loop {
            while i < bytes.len() && is_tag_space(bytes[i]) {
                i += 1;
            }
            match *bytes.get(i)? {
                b'>' => {
                    self.pos = i + 1;
                    return Some(StartTag {
                        name,
                        reference,
                        self_closing: false,
                    });
                }
                b'/' => {
                    if bytes.get(i + 1) == Some(&b'>') {
                        self.pos = i + 2;
                        return Some(StartTag {
                            name,
                            reference,
                            self_closing: true,
                        });
                    }
                    i += 1;
                }
                _ => {
                    let attr_start = i;
                    while i < bytes.len()
                        && !is_tag_space(bytes[i])
                        && !matches!(bytes[i], b'=' | b'>' | b'/')
                    {
                        i += 1;
                    }
                    let attr = &src[attr_start..i];
                    while i < bytes.len() && is_tag_space(bytes[i]) {
                        i += 1;
                    }
                    let mut value: Option<String> = None;
                    if bytes.get(i) == Some(&b'=') {
                        i += 1;
                        while i < bytes.len() && is_tag_space(bytes[i]) {
                            i += 1;
                        }
                        match *bytes.get(i)? {
                            quote @ (b'"' | b'\'') => {
                                let value_start = i + 1;
                                let len = src[value_start..].find(quote as char)?;
                                value = Some(decode_entities(&src[value_start..value_start + len]));
                                i = value_start + len + 1;
                            }
                            _ => {
                                let value_start = i;
                                while i < bytes.len() && !is_tag_space(bytes[i]) && bytes[i] != b'>'
                                {
                                    i += 1;
                                }
                                value = Some(decode_entities(&src[value_start..i]));
                            }
                        }
                    }
                    if name == MARKER_TAG && attr == MARKER_REF {
                        if seen_reference {
                            return None;
                        }
                        seen_reference = true;
                        reference = value;
                    }
                }
            }
        }
    }
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic()
}

fn is_tag_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// Decode character references once; unknown references stay as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let decoded = rest.find(';').filter(|&end| end <= 12).and_then(|end| {
            let body = &rest[1..end];
            let c = match body {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                _ => {
                    let digits = body.strip_prefix('#')?;
                    let code = match digits.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => digits.parse::<u32>().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, end + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
