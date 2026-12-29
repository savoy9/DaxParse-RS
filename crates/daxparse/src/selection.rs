use crate::args::Command;
use dax_analysis::bindings::{DEPENDENCY_FIELDS, FingerprintFields, metric_fields, select};
use std::io::{self, Write};

const DEFAULT: &str = "diagnostics,refs,metrics";
const INDIVIDUAL: &[&str] = &[
    "diagnostics",
    "refs",
    "l1_canonical",
    "l2_canonical",
    "literals",
    "template",
];

fn groups() -> [(&'static str, Vec<&'static str>); 3] {
    [
        (
            "metrics",
            metric_fields(Default::default())
                .map(|(name, _)| name)
                .to_vec(),
        ),
        ("dependencies", DEPENDENCY_FIELDS.to_vec()),
        ("fingerprint", vec!["l1", "l2"]),
    ]
}

pub fn help(out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "Analyze selectors (default: {DEFAULT}):")?;
    for (group, fields) in groups() {
        writeln!(out, "  {group}: {}", fields.join(", "))?;
    }
    writeln!(out, "  Other fields: {}", INDIVIDUAL.join(", "))
}

#[derive(Default)]
pub struct Selection {
    pub diagnostics: bool,
    pub refs: bool,
    pub metrics: Vec<usize>,
    pub dependencies: Vec<&'static str>,
    pub fingerprints: Option<FingerprintFields>,
    ordered: Vec<String>,
}

impl Selection {
    pub fn new(
        command: Command,
        selectors: &[String],
        level: Option<&str>,
        canonical: bool,
    ) -> Result<Self, String> {
        if command != Command::Analyze && !selectors.is_empty() {
            return Err("--select requires analyze".into());
        }
        if command != Command::Fingerprint && (level.is_some() || canonical) {
            return Err("--level and --canonical require fingerprint".into());
        }
        let mut plan = Self {
            diagnostics: command != Command::Analyze,
            refs: command == Command::Refs,
            ..Self::default()
        };
        match command {
            Command::Analyze => {
                let groups = groups();
                let mut fields = Vec::new();
                let default = selectors.is_empty().then_some(DEFAULT);
                let lists = selectors.iter().map(String::as_str).chain(default);
                for name in lists.flat_map(|s| s.split(',')).map(str::trim) {
                    if let Some((_, members)) = groups.iter().find(|(group, _)| *group == name) {
                        fields.extend_from_slice(members);
                    } else if INDIVIDUAL.contains(&name)
                        || groups.iter().any(|(_, members)| members.contains(&name))
                    {
                        fields.push(name);
                    } else {
                        return Err(format!("unknown analysis selector: {name:?}"));
                    }
                }

                plan.diagnostics = fields.contains(&"diagnostics");
                plan.refs = fields.contains(&"refs");
                for (i, (name, _)) in metric_fields(Default::default()).iter().enumerate() {
                    if fields.contains(name) {
                        plan.metrics.push(i);
                    }
                }
                for &name in DEPENDENCY_FIELDS {
                    if fields.contains(&name) {
                        plan.dependencies.push(name);
                    }
                }
                let mut keys = FingerprintFields::default();
                for field in fields {
                    if !matches!(field, "diagnostics" | "refs")
                        && !plan.ordered.iter().any(|f| f == field)
                    {
                        plan.ordered.push(field.to_owned());
                    }
                    if select(&mut keys, field) {
                        plan.fingerprints = Some(keys);
                    }
                }
            }
            Command::Fingerprint => {
                let (l1, l2) = match level.unwrap_or("both").to_ascii_lowercase().as_str() {
                    "l1" | "1" => (true, false),
                    "l2" | "2" => (false, true),
                    "both" => (true, true),
                    _ => return Err("expected --level l1, l2 or both".into()),
                };
                plan.fingerprints = Some(FingerprintFields {
                    l1,
                    l2,
                    l1_canonical: l1 && canonical,
                    l2_canonical: l2 && canonical,
                    ..Default::default()
                });
            }
            Command::Literals | Command::Template => {
                plan.fingerprints = Some(FingerprintFields {
                    literals: command == Command::Literals,
                    template: command == Command::Template,
                    ..Default::default()
                });
            }
            _ => {}
        }
        Ok(plan)
    }

    pub fn strict(&self) -> bool {
        !self.metrics.is_empty() || !self.dependencies.is_empty() || self.fingerprints.is_some()
    }

    pub fn fields(&self) -> Vec<String> {
        if !self.ordered.is_empty() {
            return self.ordered.clone();
        }
        let mut fields = Vec::new();
        if let Some(f) = self.fingerprints {
            for (key, enabled) in [
                ("l1", f.l1),
                ("l2", f.l2),
                ("l1_canonical", f.l1_canonical),
                ("l2_canonical", f.l2_canonical),
                ("literals", f.literals),
                ("template", f.template),
            ] {
                if enabled {
                    fields.push(key.into());
                }
            }
        }
        fields
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_skips_unselected_work_before_rendering() {
        let plan =
            |fields: &str| Selection::new(Command::Analyze, &[fields.into()], None, false).unwrap();
        assert!(!plan("refs").strict());
        let calls = plan("calls");
        assert!(!calls.refs && !calls.diagnostics);
        assert!(calls.dependencies.is_empty() && calls.fingerprints.is_none());
        let keys = plan("fingerprint");
        assert!(keys.dependencies.is_empty() && keys.metrics.is_empty());
        let keys = keys.fingerprints.unwrap();
        assert!(keys.l1 && keys.l2 && !keys.l1_canonical && !keys.l2_canonical);
        assert!(!keys.literals && !keys.template);
    }
}
