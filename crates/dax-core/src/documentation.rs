use crate::{NodeId, ParseArena, TriviaKind as T};
use alloc::{string::String, vec::Vec};

mod doc_chars;

#[derive(Debug, Default)]
pub struct DocComment {
    pub summary: String,
    pub parameters: Vec<DocParameter>,
    pub returns: Option<String>,
    pub tags: Vec<DocTag>,
    pub raw_lines: Vec<String>,
}

#[derive(Debug)]
pub struct DocParameter {
    pub name: String,
    pub type_hint: Option<String>,
    pub description: String,
}

#[derive(Debug)]
pub struct DocTag {
    pub name: String,
    pub value: String,
}

impl ParseArena {
    /// Decode a contiguous `///` block on demand, leaving CST trivia untouched.
    pub fn doc_comment(&self, node: NodeId, source: &str) -> Option<DocComment> {
        let token = self.descendant_tokens(node, false).next()?;
        let mut doc = DocComment::default();
        let mut newline = false;
        for v in self.trivia(token).0.iter().rev() {
            match v.kind {
                T::WhitespaceTrivia | T::ByteOrderMarkTrivia => {}
                T::EndOfLineTrivia if !newline => newline = true,
                T::DocumentationCommentTrivia => {
                    newline = false;
                    let line = &v.span.text(source)[3..];
                    doc.raw_lines.push(
                        line.strip_prefix([' ', '\t'])
                            .unwrap_or(line)
                            .trim_end()
                            .into(),
                    );
                }
                _ => break,
            }
        }
        if doc.raw_lines.is_empty() {
            return None;
        }
        doc.raw_lines.reverse();
        let tagged = doc
            .raw_lines
            .iter()
            .any(|s| s.trim_start().starts_with('@'));
        if !tagged
            && doc.raw_lines.iter().any(|s| {
                let line = s.trim_start().to_ascii_lowercase();
                line.starts_with("<summary>")
                    || line.starts_with("<param ")
                    || line.starts_with("<returns>")
            })
        {
            doc.xml();
        } else {
            doc.tagged();
        }
        Some(doc)
    }
}

// The reference classifies one UTF-16 char at a time. Rust's Alphabetic
// and Numeric properties also admit combining marks and non-decimal numbers.
fn in_category(c: char, boundaries: &[u16]) -> bool {
    c.len_utf16() == 1 && boundaries.partition_point(|&b| b <= c as u16) % 2 == 1
}

fn tag(line: &str) -> Option<(&str, &str)> {
    let text = line.trim().strip_prefix('@')?;
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let name = &text[..end];
    let mut chars = name.chars();
    if !in_category(chars.next()?, doc_chars::LETTERS)
        || !chars.all(|c| {
            matches!(c, '_' | '-')
                || in_category(c, doc_chars::LETTERS)
                || in_category(c, doc_chars::DIGITS)
        })
    {
        return None;
    }
    Some((name, text[end..].trim()))
}

fn typed(value: &str) -> (Option<String>, &str) {
    if let Some((ty, rest)) = value.strip_prefix('{').and_then(|v| v.split_once('}'))
        && !ty.is_empty()
    {
        return (Some(ty.trim().into()), rest.trim_start());
    }
    (None, value)
}

impl DocComment {
    fn tagged(&mut self) {
        let mut summary = self.raw_lines.len();
        for (i, line) in self.raw_lines.iter().enumerate() {
            if let Some((name, value)) = tag(line) {
                summary = summary.min(i);
                self.tags.push(DocTag {
                    name: name.into(),
                    value: value.into(),
                });
            } else if let Some(last) = self.tags.last_mut() {
                if !last.value.is_empty() {
                    last.value.push('\n');
                }
                last.value.push_str(line);
            }
        }
        let lines = &self.raw_lines[..summary];
        if let Some(start) = lines.iter().position(|s| !s.trim().is_empty()) {
            let end = lines.iter().rposition(|s| !s.trim().is_empty()).unwrap();
            self.summary = if start == end {
                lines[start].trim().into()
            } else {
                lines[start..=end].join("\n")
            };
        }
        for t in &mut self.tags {
            t.value = t.value.trim().into();
            let (type_hint, value) = typed(&t.value);
            if t.name.eq_ignore_ascii_case("param") && !value.is_empty() {
                let split = value
                    .find(|c: char| c.is_whitespace() || matches!(c, ':' | '-'))
                    .unwrap_or(value.len());
                let rest = value[split..].trim_start();
                self.parameters.push(DocParameter {
                    name: value[..split].into(),
                    type_hint,
                    description: rest
                        .strip_prefix([':', '-'])
                        .unwrap_or(rest)
                        .trim_start()
                        .into(),
                });
            } else if t.name.eq_ignore_ascii_case("return")
                || t.name.eq_ignore_ascii_case("returns")
            {
                if let Some(prev) = &mut self.returns {
                    prev.push('\n');
                }
                let text = if type_hint.is_some() {
                    value.strip_prefix('-').unwrap_or(value).trim_start()
                } else {
                    value
                };
                self.returns.get_or_insert_with(String::new).push_str(text);
            }
        }
    }

    // Upstream uses substring extraction, not an XML parser or entity decoder.
    fn xml(&mut self) {
        let text = self.raw_lines.join("\n");
        let lower = text.to_ascii_lowercase();
        let element = |open: &str, close: &str| -> Option<String> {
            let start = lower.find(open)? + open.len();
            let end = start + lower[start..].find(close)?;
            Some(text[start..end].trim().into())
        };
        self.summary = element("<summary>", "</summary>").unwrap_or_default();
        self.returns = element("<returns>", "</returns>");
        let mut pos = 0;
        while let Some(open) = lower[pos..].find("<param ") {
            let start = pos + open + 7;
            let Some(close) = lower[start..].find('>').map(|i| i + start) else {
                break;
            };
            let Some(end) = lower[close + 1..].find("</param>").map(|i| i + close + 1) else {
                break;
            };
            pos = end + 8;
            let Some(attr) = lower[start..close].find("name") else {
                continue;
            };
            let Some((_, value)) = text[start + attr + 4..close].split_once('=') else {
                continue;
            };
            let value = value.trim_start();
            if let Some(q @ ('\'' | '"')) = value.chars().next()
                && let Some((name, _)) = value[1..].split_once(q)
                && !name.is_empty()
            {
                self.parameters.push(DocParameter {
                    name: name.into(),
                    type_hint: None,
                    description: text[close + 1..end].trim().into(),
                });
            }
        }
    }
}
