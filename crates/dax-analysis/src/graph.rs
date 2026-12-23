use super::{Cache, Occurrence, key};
use dax_core::{NodeId, ParseArena};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Parents,
    Children,
    Above,
    Below,
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub owner: u32,
    pub target: u32,
    /// Zero-based indexes into the document's occurrence list.
    pub sites: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graph {
    pub edges: Vec<Edge>,
    pub cycles: Vec<u32>,
    pub reachable: Vec<u32>,
    pub max_chain: Option<u32>,
}

fn edges(uses: &[Occurrence]) -> Vec<Edge> {
    let mut pairs = BTreeMap::new();
    for (i, u) in uses.iter().enumerate() {
        if let Some(target) = u.target {
            pairs
                .entry((u.owner, target))
                .or_insert_with(Vec::new)
                .push(i as u32);
        }
    }
    pairs
        .into_iter()
        .map(|((owner, target), sites)| Edge {
            owner,
            target,
            sites,
        })
        .collect()
}

// Iterative walks: even a shallow DEFINE section can have a very long chain.
fn visit(links: &[Vec<usize>], starts: &[usize], direct: bool) -> Vec<bool> {
    let mut seen = vec![false; links.len()];
    let mut stack = starts.to_vec();
    while let Some(i) = stack.pop() {
        if !std::mem::replace(&mut seen[i], true) {
            for &next in &links[i] {
                if direct {
                    seen[next] = true;
                } else {
                    stack.push(next);
                }
            }
        }
    }
    seen
}

struct Links {
    ids: Vec<u32>,
    parents: Vec<Vec<usize>>,
    children: Vec<Vec<usize>>,
    declarations: usize,
}

impl Links {
    fn new(ids: Vec<u32>, declarations: usize, edges: &[Edge]) -> Self {
        let positions: BTreeMap<_, _> = ids
            .iter()
            .copied()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        let mut parents = vec![Vec::new(); ids.len()];
        let mut children = vec![Vec::new(); ids.len()];
        for e in edges {
            let (i, j) = (positions[&e.owner], positions[&e.target]);
            parents[i].push(j);
            children[j].push(i);
        }
        Self {
            ids,
            parents,
            children,
            declarations,
        }
    }

    fn select(&self, roots: &[usize], direction: Direction) -> Vec<bool> {
        use Direction::*;
        match direction {
            Parents | Above => visit(&self.parents, roots, direction == Parents),
            Children | Below => visit(&self.children, roots, direction == Children),
            Full => {
                let mut selected = visit(&self.parents, roots, false);
                for (a, b) in selected.iter_mut().zip(visit(&self.children, roots, false)) {
                    *a |= b;
                }
                selected
            }
        }
    }

    fn measure(&self, selected: &[bool], document: bool) -> (Vec<u32>, Option<u32>) {
        // Finish dependencies before dependents. A reverse walk in decreasing
        // finish order identifies exactly the cycle members, not their callers.
        let mut seen = vec![false; self.ids.len()];
        let mut order = Vec::new();
        let mut stack = Vec::new();
        for i in 0..self.declarations {
            if seen[i] || (!document && !selected[i]) {
                continue;
            }
            stack.push((i, false));
            while let Some((j, exiting)) = stack.pop() {
                if exiting {
                    order.push(j);
                } else if !std::mem::replace(&mut seen[j], true) {
                    stack.push((j, true));
                    for &k in &self.parents[j] {
                        if document || selected[k] {
                            stack.push((k, false));
                        }
                    }
                }
            }
        }
        let mut cycles = Vec::new();
        let mut component = Vec::new();
        for &i in order.iter().rev() {
            if !seen[i] {
                continue;
            }
            component.clear();
            component.push(i);
            seen[i] = false;
            let mut pos = 0;
            while pos < component.len() {
                for &j in &self.children[component[pos]] {
                    if std::mem::take(&mut seen[j]) {
                        component.push(j);
                    }
                }
                pos += 1;
            }
            if component.len() > 1 || self.parents[i].contains(&i) {
                cycles.extend_from_slice(&component);
            }
        }
        cycles.sort_unstable();
        let chain = if cycles.iter().any(|&i| selected[i]) {
            None
        } else {
            let mut depth = vec![0; self.declarations];
            let mut max = 0;
            for i in order {
                if selected[i] {
                    depth[i] = self.parents[i]
                        .iter()
                        .filter(|&&p| selected[p])
                        .map(|&p| depth[p] + 1)
                        .max()
                        .unwrap_or(0);
                    max = max.max(depth[i]);
                }
            }
            Some(max)
        };
        (cycles.into_iter().map(|i| self.ids[i]).collect(), chain)
    }

    fn report(
        &self,
        edges: &[Edge],
        roots: &[usize],
        direction: Direction,
        document: bool,
    ) -> Graph {
        let selected = self.select(roots, direction);
        let reachable: Vec<_> = self
            .ids
            .iter()
            .enumerate()
            .filter_map(|(i, &id)| selected[i].then_some(id))
            .collect();
        let keep: std::collections::BTreeSet<_> = reachable.iter().copied().collect();
        let edges = edges
            .iter()
            .filter(|e| match direction {
                Direction::Parents => roots.iter().any(|&i| self.ids[i] == e.owner),
                Direction::Children => roots.iter().any(|&i| self.ids[i] == e.target),
                _ => keep.contains(&e.owner) && keep.contains(&e.target),
            })
            .cloned()
            .collect::<Vec<_>>();
        let (cycles, max_chain) = if matches!(direction, Direction::Parents | Direction::Children) {
            Links::new(self.ids.clone(), self.declarations, &edges).measure(&selected, document)
        } else {
            self.measure(&selected, document)
        };
        Graph {
            edges,
            cycles,
            reachable,
            max_chain,
        }
    }
}

pub(super) struct Index {
    links: Links,
    graph: Graph,
}

impl Cache {
    fn graph_index(&self, tree: &ParseArena, source: &str) -> &Index {
        self.graph.get_or_init(|| {
            let declarations = self.declarations(tree, source);
            let outputs = self.outputs(tree);
            let ids: Vec<_> = declarations
                .iter()
                .map(|d| d.id)
                .chain(outputs.iter().map(|o| o.id))
                .collect();
            let roots: Vec<_> = (declarations.len()..ids.len()).collect();
            let edges = edges(self.occurrences(tree, source));
            let links = Links::new(ids, declarations.len(), &edges);
            let selected = links.select(&roots, Direction::Above);
            let reachable = links
                .ids
                .iter()
                .enumerate()
                .filter_map(|(i, &id)| selected[i].then_some(id))
                .collect();
            let (cycles, max_chain) = links.measure(&selected, true);
            let graph = Graph {
                edges,
                cycles,
                reachable,
                max_chain,
            };
            Index { links, graph }
        })
    }

    pub fn graph(&self, tree: &ParseArena, source: &str) -> &Graph {
        &self.graph_index(tree, source).graph
    }

    pub fn traverse(
        &self,
        tree: &ParseArena,
        source: &str,
        node: NodeId,
        direction: Direction,
    ) -> Graph {
        let Index { links, graph } = self.graph_index(tree, source);
        let root = key(node);
        if let Some(i) = links.ids.iter().position(|&id| id == root) {
            return links.report(&graph.edges, &[i], direction, false);
        }
        if Some(node) == tree.root() {
            let roots: Vec<_> = (links.declarations..links.ids.len()).collect();
            return links.report(&graph.edges, &roots, direction, false);
        }
        // An expression is a temporary output. Include only direct uses
        // in this selection, not the initializers of nested declarations.
        let owner = tree
            .ancestors(node)
            .find(|&id| {
                tree.declaration(id).is_some() || self.outputs(tree).iter().any(|o| o.id == key(id))
            })
            .map(key);
        let span = tree.nodes[node.index()].full_span;
        let uses = self.occurrences(tree, source);
        let mut edges = graph.edges.clone();
        for e in &graph.edges {
            if Some(e.owner) == owner {
                let sites: Vec<_> = e
                    .sites
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let s = uses[i as usize].span;
                        span.start <= s.start && s.end() <= span.end()
                    })
                    .collect();
                if !sites.is_empty() {
                    edges.push(Edge {
                        owner: root,
                        target: e.target,
                        sites,
                    });
                }
            }
        }
        let mut ids = links.ids.clone();
        let i = ids.len();
        ids.push(root);
        Links::new(ids, links.declarations, &edges).report(&edges, &[i], direction, false)
    }
}
