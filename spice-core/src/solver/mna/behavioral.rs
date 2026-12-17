use crate::{
    circuit::{
        elements::{BehavioralCurrentSource, BehavioralVoltageSource},
        Circuit, Element,
    },
    expression::{
        affine::{lower, uses_circuit_references, CircuitReference},
        Expr,
    },
    stamping::EquationSystem,
};
use std::collections::{BTreeMap, HashMap};

pub(super) fn prepare_dc_stamps(
    circuit: &Circuit,
    equations: &mut EquationSystem,
) -> Result<HashMap<usize, BehavioralStamp>, String> {
    let sources = circuit
        .elements()
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            LiveSource::from_element(element.as_ref()).map(|source| (index, source))
        })
        .collect::<Vec<_>>();
    if sources.is_empty() {
        return Ok(HashMap::new());
    }

    let names = CircuitNames::new(circuit);
    let mut registered = Vec::with_capacity(sources.len());

    // Register every voltage branch before resolving references. This makes both forward
    // references and feedback through a behavioral voltage source's own branch possible.
    for (index, source) in sources {
        let branch = match source.kind {
            SourceKind::Voltage => {
                if names.element_count(source.name) > 1 {
                    return Err(source.error("the voltage source's branch name is ambiguous"));
                }
                Some(equations.register_branch_current(source.name))
            }
            SourceKind::Current => None,
        };
        registered.push((index, source, branch));
    }

    registered
        .into_iter()
        .map(|(index, source, branch)| {
            BehavioralStamp::new(source, branch, &names, equations).map(|stamp| (index, stamp))
        })
        .collect()
}

fn first_live_source(circuit: &Circuit) -> Option<LiveSource<'_>> {
    circuit
        .elements()
        .iter()
        .find_map(|element| LiveSource::from_element(element.as_ref()))
}

pub(crate) fn first_live_source_name(circuit: &Circuit) -> Option<&str> {
    first_live_source(circuit).map(|source| source.name)
}

pub(super) fn unsupported_live_references(circuit: &Circuit, analysis: &str) -> Option<String> {
    first_live_source(circuit).map(|source| {
        if let Err(limit) = source.expression.check_limits() {
            return source.error(limit);
        }
        source.error(format!(
            "live voltage and current references are unsupported in {analysis} analysis"
        ))
    })
}

pub(crate) fn require_no_live_references(circuit: &Circuit, analysis: &str) -> crate::Result<()> {
    match unsupported_live_references(circuit, analysis) {
        Some(message) => Err(crate::SpicError::Analysis(message)),
        None => Ok(()),
    }
}

enum SourceKind {
    Voltage,
    Current,
}

struct LiveSource<'a> {
    name: &'a str,
    terminals: [usize; 2],
    expression: &'a Expr,
    params: &'a HashMap<String, f64>,
    kind: SourceKind,
}

impl<'a> LiveSource<'a> {
    fn from_element(element: &'a dyn Element) -> Option<Self> {
        let source =
            if let Some(source) = element.as_any().downcast_ref::<BehavioralVoltageSource>() {
                Self {
                    name: &source.name,
                    terminals: [source.node_p, source.node_n],
                    expression: &source.expression,
                    params: &source.params,
                    kind: SourceKind::Voltage,
                }
            } else {
                let source = element.as_any().downcast_ref::<BehavioralCurrentSource>()?;
                Self {
                    name: &source.name,
                    terminals: [source.node_p, source.node_n],
                    expression: &source.expression,
                    params: &source.params,
                    kind: SourceKind::Current,
                }
            };

        // An invalid programmatic expression must reach validation even if
        // it has no live references. Never descend into it to find out.
        (source.expression.check_limits().is_err() || uses_circuit_references(source.expression))
            .then_some(source)
    }

    fn error(&self, description: impl std::fmt::Display) -> String {
        format!("behavioral source '{}': {description}", self.name)
    }
}

struct CircuitNames<'a> {
    circuit: &'a Circuit,
    folded_nodes: HashMap<String, Option<usize>>,
    element_counts: HashMap<String, usize>,
}

impl<'a> CircuitNames<'a> {
    fn new(circuit: &'a Circuit) -> Self {
        let mut folded_nodes = HashMap::new();
        for index in 0..circuit.node_count() {
            if let Some(name) = circuit.node_name(index) {
                folded_nodes
                    .entry(name.to_ascii_lowercase())
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(index));
            }
        }

        let mut element_counts = HashMap::new();
        for element in circuit.elements() {
            *element_counts
                .entry(element.get_name().to_ascii_lowercase())
                .or_default() += 1;
        }

        Self {
            circuit,
            folded_nodes,
            element_counts,
        }
    }

    fn node_column(&self, name: &str) -> Result<Option<usize>, String> {
        let node = if let Some(index) = self.circuit.get_node_index(name) {
            index
        } else {
            match self.folded_nodes.get(&name.to_ascii_lowercase()) {
                Some(Some(index)) => *index,
                Some(None) => return Err(format!("voltage reference V({name}) is ambiguous")),
                None => return Err(format!("voltage reference V({name}) names an unknown node")),
            }
        };
        Ok(node.checked_sub(1))
    }

    fn branch_column(&self, name: &str, equations: &EquationSystem) -> Result<usize, String> {
        match self.element_count(name) {
            0 => Err(format!("current reference I({name}) names an unknown device")),
            1 => equations.branch_current_index(name).ok_or_else(|| {
                format!("current reference I({name}) requires a device with a supported DC branch current")
            }),
            _ => Err(format!("current reference I({name}) is ambiguous")),
        }
    }

    fn element_count(&self, name: &str) -> usize {
        self.element_counts
            .get(&name.to_ascii_lowercase())
            .copied()
            .unwrap_or_default()
    }
}

pub(super) struct BehavioralStamp {
    terminals: [Option<usize>; 2],
    branch: Option<usize>,
    constant: f64,
    coefficients: BTreeMap<usize, f64>,
}

impl BehavioralStamp {
    fn new(
        source: LiveSource<'_>,
        branch: Option<usize>,
        names: &CircuitNames<'_>,
        equations: &EquationSystem,
    ) -> Result<Self, String> {
        if source
            .terminals
            .iter()
            .any(|&node| node > equations.node_unknowns)
        {
            return Err(source.error("a terminal refers to a node outside the circuit"));
        }

        let affine =
            lower(source.expression, source.params).map_err(|error| source.error(error))?;
        let mut coefficients = BTreeMap::new();
        for reference in affine.references {
            let column = match reference {
                CircuitReference::Voltage(name) => names.node_column(name),
                CircuitReference::Current(name) => names.branch_column(name, equations).map(Some),
            }
            .map_err(|error| source.error(error))?;
            if let (Some(column), Some(&value)) = (column, affine.coefficients.get(&reference)) {
                let coefficient = coefficients.entry(column).or_insert(0.0_f64);
                *coefficient += value;
                if !coefficient.is_finite() {
                    return Err(source.error("circuit reference coefficients overflow"));
                }
            }
        }

        Ok(Self {
            terminals: source.terminals.map(|node| node.checked_sub(1)),
            branch,
            constant: affine.constant,
            coefficients,
        })
    }

    pub(super) fn stamp(&self, equations: &mut EquationSystem) {
        let terminals = self.terminals.into_iter().zip([1.0, -1.0]);

        if let Some(branch) = self.branch {
            // The branch equation is V(+) - V(-) - sum(a_k * x_k) = constant.
            for (node, sign) in terminals {
                if let Some(row) = node {
                    equations.add_matrix(row, branch, sign);
                    equations.add_matrix(branch, row, sign);
                }
            }
            equations.add_rhs(branch, self.constant);
            for (&column, &coefficient) in &self.coefficients {
                equations.add_matrix(branch, column, -coefficient);
            }
        } else {
            // Positive source current leaves the positive node. Dependent terms stay on
            // the left of KCL, and the constant is a signed injection on its right.
            for (node, sign) in terminals {
                if let Some(row) = node {
                    equations.add_rhs(row, -sign * self.constant);
                    for (&column, &coefficient) in &self.coefficients {
                        equations.add_matrix(row, column, sign * coefficient);
                    }
                }
            }
        }
    }
}
