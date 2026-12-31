use super::{
    Analysis, FingerprintError, FingerprintMode, Fingerprints, K, LimitExceeded, N, NodeId,
    ParseArena, Roles, TextSpan, Token, UnsupportedSyntax,
};
use std::{borrow::Cow, fmt::Write};

/// Select inspection products independently of either fingerprint level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiteralMode {
    Inventory,
    Template,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiteralRole {
    Value,
    OutputName,
    SortDirection,
    /// Retained because the recognized call's argument layout is uncertain.
    Uncertain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    Unary,
    Left,
    Right,
}

/// One occurrence in the original revision, never a coerced or resolved value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Literal<'a> {
    /// Zero-based L2 slot for `Value` only.
    pub slot: Option<u32>,
    pub category: K,
    pub spelling: &'a str,
    /// String/date contents with doubled quotes decoded; numeric spelling otherwise.
    pub value: Cow<'a, str>,
    pub span: TextSpan,
    pub role: LiteralRole,
    /// Immediate operator and side, ignoring only redundant grouping.
    pub operator: Option<(K, Operand)>,
    /// Nearest callee's source span and zero-based argument, including omissions.
    pub call: Option<(TextSpan, u32)>,
}

/// Inspection only. Neither anonymized nor guaranteed executable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub text: String,
    /// Indexed by L2 slot. UTF-8 byte ranges in `text`, not in the source.
    pub placeholders: Vec<TextSpan>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiteralInspection<'a> {
    pub fingerprints: Fingerprints,
    pub inventory: Option<Vec<Literal<'a>>>,
    pub template: Option<Template>,
}

impl<'a> Analysis<'a> {
    /// Inspect the entire validated revision using the fingerprint v1 classifier.
    /// Use `Skip` twice to request no keys. Inventory text borrows the document.
    ///
    /// ```
    /// use dax_analysis::{Analysis, FingerprintMode::Skip, LiteralMode};
    /// use dax_core::Document;
    /// let doc = Document::parse("ROW(\"N\", @P0 + 42)".into(), Default::default())?;
    /// let out = Analysis::new(&doc).unwrap().inspect_literals(Skip, Skip, LiteralMode::Both)?;
    /// let template = out.template.unwrap();
    /// let slot = out.inventory.unwrap()[1].slot.unwrap();
    /// assert_eq!(template.placeholders[slot as usize].text(&template.text), "@p1");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn inspect_literals(
        &self,
        normalized: FingerprintMode,
        parameterized: FingerprintMode,
        mode: LiteralMode,
    ) -> Result<LiteralInspection<'a>, FingerprintError> {
        self.input()
            .inspect(normalized, parameterized, Some(mode), |_| Ok(()))
    }
}

impl<'a> super::Input<'a, '_> {
    pub(crate) fn inspect(
        &self,
        normalized: FingerprintMode,
        parameterized: FingerprintMode,
        mode: Option<LiteralMode>,
        visit_literal: impl FnMut(Token) -> Result<(), FingerprintError>,
    ) -> Result<LiteralInspection<'a>, FingerprintError> {
        let Some(mode) = mode else {
            return Ok(LiteralInspection {
                fingerprints: self.encode(normalized, parameterized, None, visit_literal)?,
                inventory: None,
                template: None,
            });
        };
        let source = self.source;
        let mut out = Inspector {
            inventory: (mode != LiteralMode::Template).then(Vec::new),
            renderer: if mode == LiteralMode::Inventory {
                None
            } else {
                Some(Renderer::new(self.tree, source)?)
            },
            slots: 0,
        };
        let fingerprints = self.encode(normalized, parameterized, Some(&mut out), visit_literal)?;
        Ok(LiteralInspection {
            fingerprints,
            inventory: out.inventory,
            template: out.renderer.map(|r| r.finish(source)).transpose()?,
        })
    }
}

pub(super) struct Inspector<'a> {
    pub(super) inventory: Option<Vec<Literal<'a>>>,
    renderer: Option<Renderer>,
    slots: u32,
}

impl<'a> Inspector<'a> {
    pub(super) fn literal(
        &mut self,
        tree: &ParseArena,
        id: NodeId,
        token: Token,
        source: &'a str,
        role: LiteralRole,
        roles: &Roles,
    ) -> Result<(), FingerprintError> {
        let slot = (role == LiteralRole::Value).then_some(self.slots);
        if slot.is_some() {
            self.slots = self.slots.checked_add(1).ok_or(LimitExceeded)?;
            if let Some(renderer) = &mut self.renderer {
                renderer.replace(source, token.span)?;
            }
        }
        if let Some(inventory) = &mut self.inventory {
            inventory.try_reserve(1).map_err(|_| LimitExceeded)?;
            inventory.push(Literal {
                slot,
                category: token.kind,
                spelling: token.span.text(source),
                value: token.value_text(source),
                span: token.span,
                role,
                operator: operator(tree, id)?,
                call: roles.call(),
            });
        }
        Ok(())
    }
}

fn operator(tree: &ParseArena, mut id: NodeId) -> Result<Option<(K, Operand)>, FingerprintError> {
    while let Some(parent) = tree.nodes[id.index()].parent {
        let children = tree.children(parent);
        let (index, side) = match tree.nodes[parent.index()].kind {
            N::ParenthesizedExpression => {
                id = parent;
                continue;
            }
            N::PrefixUnaryExpression => (0, Operand::Unary),
            N::BinaryExpression | N::MembershipExpression => (
                1,
                if children[0].node() == Some(id) {
                    Operand::Left
                } else {
                    Operand::Right
                },
            ),
            _ => return Ok(None),
        };
        let op = children[index].token().ok_or(UnsupportedSyntax)?;
        return Ok(Some((tree.tokens[op.index()].kind, side)));
    }
    Ok(None)
}

struct Renderer {
    output: Template,
    cursor: usize,
    reserved: Vec<u32>,
    next: u32,
}

impl Renderer {
    fn new(tree: &ParseArena, source: &str) -> Result<Self, FingerprintError> {
        // Parameters can follow a slot and can contain trivia after `@`.
        let mut reserved = Vec::new();
        for pair in tree.tokens.windows(2) {
            if pair[0].kind == K::AtToken
                && let Some(suffix) = pair[1].span.text(source).strip_prefix(['p', 'P'])
                && let Ok(n) = suffix.parse::<u32>()
            {
                reserved.try_reserve(1).map_err(|_| LimitExceeded)?;
                reserved.push(n);
            }
        }
        reserved.sort_unstable_by(|a, b| b.cmp(a));
        reserved.dedup();
        Ok(Self {
            output: Template {
                text: String::new(),
                placeholders: Vec::new(),
            },
            cursor: 0,
            reserved,
            next: 0,
        })
    }

    fn replace(&mut self, source: &str, span: TextSpan) -> Result<(), FingerprintError> {
        while self.reserved.last() == Some(&self.next) {
            self.reserved.pop();
            self.next = self.next.checked_add(1).ok_or(LimitExceeded)?;
        }
        let unchanged = &source[self.cursor..span.start as usize];
        let text = &mut self.output.text;
        // Reserve space for the full decimal u32 suffix and its prefix.
        text.try_reserve(unchanged.len().checked_add(12).ok_or(LimitExceeded)?)
            .map_err(|_| LimitExceeded)?;
        text.push_str(unchanged);
        let start = u32::try_from(text.len()).map_err(|_| LimitExceeded)?;
        write!(text, "@p{}", self.next).map_err(|_| LimitExceeded)?;
        let end = u32::try_from(text.len()).map_err(|_| LimitExceeded)?;
        self.output
            .placeholders
            .try_reserve(1)
            .map_err(|_| LimitExceeded)?;
        self.output.placeholders.push(TextSpan {
            start,
            length: end - start,
        });
        self.cursor = span.end() as usize;
        self.next = self.next.checked_add(1).ok_or(LimitExceeded)?;
        Ok(())
    }

    fn finish(mut self, source: &str) -> Result<Template, FingerprintError> {
        let tail = &source[self.cursor..];
        self.output
            .text
            .try_reserve(tail.len())
            .map_err(|_| LimitExceeded)?;
        self.output.text.push_str(tail);
        u32::try_from(self.output.text.len()).map_err(|_| LimitExceeded)?;
        Ok(self.output)
    }
}
