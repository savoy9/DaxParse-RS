//! Keep comments anchored to code, allowing a separator to change sides.
use alloc::string::String;
use dax_core::{Document, ParseArena, TokenKind as K, Trivia, TriviaKind as T};

fn gap(tree: &ParseArena, i: usize) -> &[Trivia] {
    let start = if i == 0 {
        0
    } else {
        tree.tokens[i - 1].trailing_start
    };
    &tree.trivia[start as usize..tree.tokens[i].trailing_start as usize]
}

pub(super) fn comments<'a>(
    tree: &'a ParseArena,
    source: &'a str,
) -> impl Iterator<Item = (usize, T, &'a str)> {
    let mut anchor = 0;
    tree.tokens.iter().enumerate().flat_map(move |(i, token)| {
        let before = anchor;
        anchor += usize::from(token.kind != K::CommaToken);
        gap(tree, i)
            .iter()
            .filter(|t| t.kind.is_comment_trivia())
            .map(move |t| (before, t.kind, t.span.text(source).trim_end()))
    })
}

fn layout_gap(tree: &ParseArena, i: usize, leading: bool) -> &[Trivia] {
    let original = gap(tree, i);
    let comma = if tree.tokens[i].kind == K::CommaToken {
        i
    } else if i > 0 && tree.tokens[i - 1].kind == K::CommaToken {
        i - 1
    } else {
        return original;
    };
    // Don't strand a comma with an end-of-line comment and no code.
    // Consecutive separators represent omitted arguments, not a pair of
    // independent gaps: keep them in place.
    if tree.tokens[comma - 1].kind == K::CommaToken || tree.tokens[comma + 1].kind == K::CommaToken
    {
        return original;
    }
    let from = gap(tree, comma + usize::from(leading));
    let to = gap(tree, comma + usize::from(!leading));
    if from.iter().any(|t| t.kind.is_comment_trivia())
        && from.iter().any(|t| t.kind == T::EndOfLineTrivia)
    {
        if i == comma + usize::from(leading) {
            &[]
        } else if to.iter().any(|t| t.kind.is_comment_trivia()) {
            // Trivia on the two sides is contiguous in the arena. Move the
            // separator, not the comments relative to one another.
            &tree.trivia[tree.tokens[comma - 1].trailing_start as usize
                ..tree.tokens[comma + 1].trailing_start as usize]
        } else {
            from
        }
    } else {
        original
    }
}

const BREAKS: [char; 5] = ['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}'];

fn ending(doc: &Document) -> &str {
    let source = doc.source();
    // Embedded breaks survive verbatim even if earlier whitespace disappears.
    if let Some(line) = doc
        .arena()
        .trivia
        .iter()
        .find(|t| t.kind == T::EndOfLineTrivia)
    {
        return line.span.text(source);
    }
    let Some((i, ch)) = source.match_indices(BREAKS).next() else {
        return "\n";
    };
    if source[i..].starts_with("\r\n") {
        "\r\n"
    } else {
        ch
    }
}

pub(super) fn width(text: &str) -> usize {
    if text.contains(BREAKS) {
        usize::MAX
    } else {
        text.chars().count()
    }
}

pub(super) fn gap_width(doc: &Document, i: usize, space: bool) -> usize {
    let trivia = gap(doc.arena(), i);
    if !trivia.iter().any(|t| t.kind.is_comment_trivia()) {
        return usize::from(space);
    }
    let mut total: usize = 1;
    for t in trivia {
        match t.kind {
            T::WhitespaceTrivia => {}
            T::DelimitedCommentTrivia => {
                total = total
                    .saturating_add(width(t.span.text(doc.source())))
                    .saturating_add(1);
            }
            _ => return usize::MAX,
        }
    }
    total
}

#[derive(Clone, Copy, Default)]
pub(super) enum Break {
    #[default]
    Flat,
    Line,
    Declaration,
}

pub(super) struct Writer<'a> {
    doc: &'a Document,
    ending: &'a str,
    leading: bool,
    text: String,
    pub column: usize,
}

impl<'a> Writer<'a> {
    pub fn new(doc: &'a Document, leading: bool) -> Self {
        let mut text = String::with_capacity(doc.source().len());
        if doc.source().starts_with('\u{feff}') {
            text.push('\u{feff}');
        }
        Self {
            doc,
            ending: ending(doc),
            leading,
            text,
            column: 0,
        }
    }

    pub fn push(&mut self, text: &str) {
        self.text.push_str(text);
        if let Some((_, tail)) = text.rsplit_once(BREAKS) {
            self.column = tail.chars().count();
        } else {
            self.column += text.chars().count();
        }
    }

    fn separate(&mut self, lines: usize, indent: usize, space: bool) {
        if lines > 0 {
            self.text.push_str(self.ending);
            if lines > 1 {
                self.text.push_str(self.ending);
            }
            self.column = indent * 4;
            self.text.extend(core::iter::repeat_n(' ', self.column));
        } else if space {
            self.text.push(' ');
            self.column += 1;
        }
    }

    pub fn before(&mut self, i: usize, indent: usize, br: Break, space: bool, closing: bool) {
        let mut lines = 0;
        let mut comment = false;
        let mut broke = false;
        for t in layout_gap(self.doc.arena(), i, self.leading) {
            if t.kind == T::EndOfLineTrivia {
                lines += 1;
            } else if t.kind.is_comment_trivia() {
                if i != 0 || comment {
                    self.separate(lines, indent + usize::from(closing), true);
                }
                broke |= lines > 0;
                self.push(t.span.text(self.doc.source()).trim_end());
                comment = true;
                lines = 0;
            }
        }
        if i + 1 == self.doc.arena().tokens.len() {
            return;
        }
        // An end-of-line comment stays with the preceding token. A block
        // starting the next line can instead share that line with its code.
        let lines = if comment && (lines > 0 || broke) {
            lines
        } else {
            match br {
                Break::Flat => 0,
                Break::Line => 1,
                Break::Declaration => lines.max(1),
            }
        };
        self.separate(lines, indent, comment || (i > 0 && space));
    }

    pub fn finish(mut self) -> String {
        if self.doc.source().ends_with(BREAKS) {
            self.text.push_str(self.ending);
        }
        self.text
    }
}
