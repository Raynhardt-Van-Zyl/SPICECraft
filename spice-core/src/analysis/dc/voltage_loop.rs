use super::{Circuit, VoltageSource};
use std::{any::Any, fmt::Write};

#[derive(Clone, Copy)]
struct Edge<'a> {
    id: usize,
    source: &'a VoltageSource,
    from: usize,
    to: usize,
}

/// Describe one closed path through built-in independent voltage sources.
///
/// Call after [`crate::SpicError::SingularMatrix`] to locate dependent voltage
/// constraints. A `+` traverses a source from its positive terminal to its
/// negative terminal. A `-` traverses it in reverse. This topology check does
/// not compare source values or attempt to diagnose other singularities.
pub fn voltage_source_loop(circuit: &Circuit) -> Option<String> {
    let mut edges = vec![Vec::new(); circuit.node_count()];
    // Consume edges in assembly order with pop(). A custom element can
    // expose an inner VoltageSource via as_any() but supply a different stamp.
    for (id, element) in circuit.elements().iter().enumerate().rev() {
        let actual = element.as_ref() as &dyn Any;
        let Some(source) = actual.downcast_ref::<VoltageSource>() else {
            continue;
        };
        let (p, n) = (source.node_p, source.node_n);
        for (from, to) in [(p, n), (n, p)] {
            edges.get_mut(from)?.push(Edge {
                id,
                source,
                from,
                to,
            });
        }
    }

    // Iterative depth-first search. Track the start of each node's active
    // path so a loop report excludes any leads outside the cycle.
    let mut depth = vec![None; edges.len()];
    let mut path = Vec::<Edge>::new();
    for root in 0..edges.len() {
        let mut node = root;
        loop {
            depth[node] = Some(path.len());
            let Some(edge) = edges[node].pop() else {
                depth[node] = None;
                let Some(previous) = path.pop() else {
                    break;
                };
                node = previous.from;
                continue;
            };
            // Skip only the incoming edge. A second source to the same
            // node forms a cycle even if its voltage and polarity match.
            if path.last().is_some_and(|previous| previous.id == edge.id) {
                continue;
            }
            path.push(edge);
            node = edge.to;
            if let Some(start) = depth[node] {
                return describe(circuit, &path[start..]);
            }
        }
    }
    None
}

fn describe(circuit: &Circuit, path: &[Edge<'_>]) -> Option<String> {
    let mut text = circuit.node_name(path.first()?.from)?.to_owned();
    for edge in path {
        let sign = if edge.from == edge.source.node_p {
            '+'
        } else {
            '-'
        };
        let to = circuit.node_name(edge.to)?;
        write!(text, " --[{sign}{}]--> {to}", edge.source.name).ok()?;
    }
    Some(text)
}
