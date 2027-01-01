use super::{Cache, Occurrence};
use dax_core::{NodeKind, ParseArena, ReferenceKind, SourceKind, TextSpan};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Default)]
enum Hit {
    #[default]
    Missing,
    Single(usize),
    Conflict,
}

impl Hit {
    fn add(&mut self, index: usize) {
        *self = match self {
            Self::Missing => Self::Single(index),
            _ => Self::Conflict,
        };
    }
}

#[derive(Default)]
struct Members {
    qualified: HashMap<String, Hit>,
    measures: Hit,
    has_column: bool,
}

struct Field {
    table: String,
    measure: bool,
}

pub struct Catalog {
    names: HashMap<String, Members>,
    fields: Vec<Field>,
    home: Option<String>,
}

pub struct CatalogRow<'a> {
    catalog: &'a Catalog,
    tables: HashSet<String>,
    measures: HashSet<String>,
    visual: Vec<TextSpan>,
}

impl Catalog {
    pub fn new(fields: Vec<(String, String, String)>, home: Option<&str>) -> Result<Self, String> {
        if home == Some("") {
            return Err("home_table cannot be empty".into());
        }
        let mut names = HashMap::<String, Members>::new();
        let mut identities = Vec::with_capacity(fields.len());
        for (i, (table, name, kind)) in fields.into_iter().enumerate() {
            if table.is_empty() || name.is_empty() || !matches!(kind.as_str(), "Column" | "Measure")
            {
                return Err(format!("invalid catalog entry at index {i}"));
            }
            let members = names.entry(name.to_lowercase()).or_default();
            let measure = kind == "Measure";
            let table = table.to_lowercase();
            members.qualified.entry(table.clone()).or_default().add(i);
            identities.push(Field { table, measure });
            if measure {
                members.measures.add(i);
            } else {
                members.has_column = true;
            }
        }
        Ok(Self {
            names,
            fields: identities,
            home: home.map(str::to_lowercase),
        })
    }

    pub fn for_row(
        &self,
        cache: &Cache,
        tree: &ParseArena,
        source: &str,
        kind: SourceKind,
    ) -> CatalogRow<'_> {
        let mut row = CatalogRow {
            catalog: self,
            tables: HashSet::new(),
            measures: HashSet::new(),
            visual: Vec::new(),
        };
        if kind == SourceKind::VisualCalculation {
            row.visual
                .push(tree.nodes[tree.root().unwrap().index()].full_span);
        }
        if kind == SourceKind::Query {
            // A shape can stand alone, belong to a TABLE or qualify just one EVALUATE.
            for id in tree.descendant_nodes(tree.root().unwrap(), false) {
                let node = tree.nodes[id.index()];
                if node.kind == NodeKind::VisualShapeClause {
                    let parent = tree.nodes[node.parent.unwrap().index()];
                    row.visual
                        .push(if parent.kind == NodeKind::EvaluateStatement {
                            parent.full_span
                        } else {
                            node.full_span
                        });
                }
            }
            for d in cache.declarations(tree, source) {
                match d.kind {
                    NodeKind::TableDefinition => {
                        row.tables.insert(d.name.to_lowercase());
                    }
                    NodeKind::MeasureDefinition => {
                        row.measures.insert(d.name.to_lowercase());
                    }
                    _ => {}
                }
            }
        }
        row
    }
}

impl CatalogRow<'_> {
    pub fn candidate(&self, usage: &Occurrence) -> (Option<&'static str>, Option<i64>) {
        if !matches!(usage.kind, ReferenceKind::Column | ReferenceKind::Measure) {
            return (None, None);
        }
        let table = usage.qualifier.as_deref().map(str::to_lowercase);
        let next = self.visual.partition_point(|s| s.end() <= usage.span.start);
        if usage.target.is_some()
            || usage.ambiguous
            || self
                .visual
                .get(next)
                .is_some_and(|s| s.start <= usage.span.start)
            || table.as_ref().is_some_and(|t| self.tables.contains(t))
        {
            return (Some("blocked"), None);
        }
        let name = usage.name.to_lowercase();
        let Some(members) = self.catalog.names.get(&name) else {
            return (Some("no_candidate"), None);
        };
        let hit = if let Some(table) = table {
            members.qualified.get(&table).copied().unwrap_or_default()
        } else if matches!(members.measures, Hit::Missing) {
            self.catalog
                .home
                .as_ref()
                .and_then(|t| members.qualified.get(t))
                .copied()
                .unwrap_or_default()
        } else if members.has_column {
            Hit::Conflict
        } else {
            members.measures
        };
        match hit {
            Hit::Single(index) => {
                let field = &self.catalog.fields[index];
                if self.tables.contains(&field.table)
                    || (field.measure && self.measures.contains(&name))
                {
                    return (Some("blocked"), None);
                }
                let status = if usage.qualifier.is_some() {
                    "qualified_candidate"
                } else {
                    "bare_candidate"
                };
                (Some(status), Some(index as i64))
            }
            Hit::Conflict => (Some("conflict"), None),
            Hit::Missing => (Some("no_candidate"), None),
        }
    }
}
