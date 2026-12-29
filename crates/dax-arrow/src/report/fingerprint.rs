use super::*;
use dax_analysis::{
    FingerprintError, Literal,
    bindings::{FINGERPRINT_VERSION, FingerprintFields},
};

pub fn select(selection: &mut FingerprintFields, field: &str) -> bool {
    match field {
        "l1" => selection.l1 = true,
        "l2" => selection.l2 = true,
        "l1_canonical" => selection.l1_canonical = true,
        "l2_canonical" => selection.l2_canonical = true,
        "literals" => selection.literals = true,
        "template" => selection.template = true,
        _ => return false,
    }
    true
}

pub fn error_name(error: FingerprintError) -> &'static str {
    match error {
        FingerprintError::NoLevels => "InvalidOptions",
        FingerprintError::LimitExceeded => "LimitExceeded",
        FingerprintError::UnsupportedSyntax => "UnsupportedSyntax",
    }
}

pub struct Fact<'a> {
    pub slot: Option<u32>,
    pub category: String,
    pub spelling: &'a str,
    pub value: &'a str,
    pub start: u32,
    pub length: u32,
    pub role: String,
    pub operator: Option<String>,
    pub side: Option<String>,
    pub call_start: Option<u32>,
    pub call_length: Option<u32>,
    pub argument: Option<u32>,
}

pub fn fact<'a>(literal: &'a Literal<'_>, span: impl Fn(TextSpan) -> (u32, u32)) -> Fact<'a> {
    let (start, length) = span(literal.span);
    let call = literal.call.map(|(s, _)| span(s));
    Fact {
        slot: literal.slot,
        category: format!("{:?}", literal.category),
        spelling: literal.spelling,
        value: &literal.value,
        start,
        length,
        role: format!("{:?}", literal.role),
        operator: literal.operator.map(|(op, _)| format!("{op:?}")),
        side: literal.operator.map(|(_, side)| format!("{side:?}")),
        call_start: call.map(|s| s.0),
        call_length: call.map(|s| s.1),
        argument: literal.call.map(|(_, arg)| arg),
    }
}

#[derive(Default)]
pub(super) struct Literals {
    offsets: Vec<i32>,
    slots: Int64Builder,
    categories: StringBuilder,
    spellings: StringBuilder,
    values: StringBuilder,
    starts: Int64Builder,
    lengths: Int64Builder,
    roles: StringBuilder,
    operators: StringBuilder,
    sides: StringBuilder,
    calls: Int64Builder,
    call_lengths: Int64Builder,
    arguments: Int64Builder,
}

impl Literals {
    pub(super) fn new() -> Self {
        Self {
            offsets: vec![0],
            ..Default::default()
        }
    }

    pub(super) fn push(
        &mut self,
        rows: &[Literal<'_>],
        span: impl Fn(TextSpan) -> (u32, u32),
    ) -> Result<(), String> {
        self.offsets.push(offset(self.slots.len() + rows.len())?);
        for literal in rows {
            let row = fact(literal, &span);
            self.slots.append_option(row.slot.map(i64::from));
            append(&mut self.categories, &row.category)?;
            append(&mut self.spellings, row.spelling)?;
            append(&mut self.values, row.value)?;
            self.starts.append_value(row.start.into());
            self.lengths.append_value(row.length.into());
            append(&mut self.roles, &row.role)?;
            for (builder, value) in [
                (&mut self.operators, row.operator),
                (&mut self.sides, row.side),
            ] {
                if let Some(value) = value {
                    append(builder, &value)?;
                } else {
                    builder.append_null();
                }
            }
            self.calls.append_option(row.call_start.map(i64::from));
            self.call_lengths
                .append_option(row.call_length.map(i64::from));
            self.arguments.append_option(row.argument.map(i64::from));
        }
        Ok(())
    }

    pub(super) fn finish(mut self, nulls: Option<NullBuffer>) -> ArrayRef {
        let items = structure(
            vec![
                ("slot", Arc::new(self.slots.finish())),
                ("category", Arc::new(self.categories.finish())),
                ("spelling", Arc::new(self.spellings.finish())),
                ("value", Arc::new(self.values.finish())),
                ("start", Arc::new(self.starts.finish())),
                ("length", Arc::new(self.lengths.finish())),
                ("role", Arc::new(self.roles.finish())),
                ("operator", Arc::new(self.operators.finish())),
                ("side", Arc::new(self.sides.finish())),
                ("call_start", Arc::new(self.calls.finish())),
                ("call_length", Arc::new(self.call_lengths.finish())),
                ("argument", Arc::new(self.arguments.finish())),
            ],
            None,
        );
        Arc::new(lists(items, self.offsets, nulls))
    }
}

pub(super) fn field(field: Field, kind: dax_core::SourceKind) -> Field {
    let level = match field.name().as_str() {
        "l1" | "l1_canonical" => "1",
        "l2" | "l2_canonical" | "literals" | "template" | "placeholders" => "2",
        _ => return field,
    };
    field.with_metadata([
        ("dax.spec", "DAXFP".into()),
        ("dax.version", FINGERPRINT_VERSION.to_string()),
        ("dax.level", level.into()),
        ("dax.source_kind", format!("{kind:?}")),
    ])
}
