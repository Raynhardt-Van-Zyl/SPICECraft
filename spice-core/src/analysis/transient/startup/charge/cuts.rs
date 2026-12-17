//! Fundamental cut sets of the storage graph, after collapsing hard
//! voltage constraints. Removing one tree edge splits its component into
//! two parts. Only charges crossing that cut enter its balance equation.
use super::super::voltage_paths::Forest;
use crate::Result;

pub(super) struct Cut {
    pub tree_edge: usize,
    pub crossings: Vec<(usize, f64)>,
}

#[derive(Clone, Copy)]
struct Step {
    node: usize,
    cut: usize,
    sign: f64,
}

/// The caller supplies edges in decreasing order of initial capacitance.
/// Each extra edge is then no larger than the tree edges on its path.
/// This avoids recovering a small charge by subtracting large, unrelated
/// terms at a shared node, even in a floating circuit.
pub(super) fn build(nodes: usize, edges: &[(usize, usize)]) -> Result<Vec<Cut>> {
    let mut forest = Forest::new(nodes);
    let mut tree = vec![Vec::new(); nodes];
    let mut cuts = Vec::new();
    let mut chords = Vec::new();
    for (edge, &(p, n)) in edges.iter().enumerate() {
        if forest.join(p, n)? {
            let cut = cuts.len();
            cuts.push(Cut {
                tree_edge: edge,
                crossings: Vec::new(),
            });
            // Sign is positive when ascending from p to n.
            tree[n].push(Step {
                node: p,
                cut,
                sign: 1.0,
            });
            tree[p].push(Step {
                node: n,
                cut,
                sign: -1.0,
            });
        } else {
            chords.push((edge, p, n));
        }
    }
    if chords.is_empty() {
        return Ok(cuts);
    }

    // Root each tree once so a chord only visits the edges on its path.
    let mut parent = vec![None; nodes];
    let mut depth = vec![0; nodes];
    let mut pending = Vec::new();
    for start in 0..nodes {
        if parent[start].is_some() || tree[start].is_empty() {
            continue;
        }
        pending.push(start);
        while let Some(node) = pending.pop() {
            for &step in &tree[node] {
                if parent[node].is_some_and(|up: Step| up.node == step.node) {
                    continue;
                }
                parent[step.node] = Some(Step { node, ..step });
                depth[step.node] = depth[node] + 1;
                pending.push(step.node);
            }
        }
    }
    for (edge, mut p, mut n) in chords {
        while p != n {
            let (end, sign) = if depth[p] >= depth[n] {
                (&mut p, 1.0)
            } else {
                (&mut n, -1.0)
            };
            let step = parent[*end].expect("deeper endpoint has a parent in the same tree");
            cuts[step.cut].crossings.push((edge, sign * step.sign));
            *end = step.node;
        }
    }
    Ok(cuts)
}
