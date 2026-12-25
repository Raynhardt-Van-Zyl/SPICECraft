mod newton;

pub(crate) use newton::{is_nonlinear_source, require_slopes, silence, JumpDetector, TrialPoints};

use crate::{
    circuit::{
        elements::{BehavioralCurrentSource, BehavioralVoltageSource},
        Circuit, Element, ElementState,
    },
    expression::{
        affine::{lower, uses_circuit_references, uses_time, CircuitReference, LowerError},
        EvalContext, Expr,
    },
    stamping::{ComplexEquationSystem, EquationSystem},
};
use std::collections::{BTreeMap, HashMap};

// The real and complex systems have separate branch indices. Bind names
// against the actual system so forward references see exactly the right columns.
enum StampSystem<'a> {
    Real(&'a mut EquationSystem, Option<f64>),
    Ac(&'a mut ComplexEquationSystem),
}

/// The state that holds the trial point of every nonlinear source.
type Bias<'a> = Option<&'a ElementState>;

impl StampSystem<'_> {
    fn register_branch(&mut self, name: &str) -> usize {
        match self {
            Self::Real(eq, _) => eq.register_branch_current(name),
            Self::Ac(eq) => eq.register_branch_current(name),
        }
    }

    fn branch_index(&self, name: &str) -> Option<usize> {
        match self {
            Self::Real(eq, _) => eq.branch_current_index(name),
            Self::Ac(eq) => eq.branch_current_index(name),
        }
    }

    fn analysis(&self) -> &'static str {
        match self {
            Self::Real(_, None) => "DC",
            Self::Real(_, Some(_)) => "transient",
            Self::Ac(_) => "AC",
        }
    }
}

pub(super) fn prepare_real_stamps(
    circuit: &Circuit,
    equations: &mut EquationSystem,
    transient_time: Option<f64>,
    bias: Bias<'_>,
) -> Result<HashMap<usize, BehavioralStamp>, String> {
    prepare_stamps(circuit, StampSystem::Real(equations, transient_time), bias)
}

pub(super) fn prepare_ac_stamps(
    circuit: &Circuit,
    equations: &mut ComplexEquationSystem,
    bias: Bias<'_>,
) -> Result<HashMap<usize, BehavioralStamp>, String> {
    prepare_stamps(circuit, StampSystem::Ac(equations), bias)
}

fn prepare_stamps(
    circuit: &Circuit,
    mut system: StampSystem<'_>,
    bias: Bias<'_>,
) -> Result<HashMap<usize, BehavioralStamp>, String> {
    let sources = circuit
        .elements()
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            BehavioralSource::from_element(element.as_ref(), Some(&system))
                .map(|source| (index, source))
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
            SourceKind::Voltage { scalar } => {
                if names.element_count(source.name) > 1 {
                    return Err(source.error("the voltage source's branch name is ambiguous"));
                }
                let series_resistance = if scalar {
                    BehavioralVoltageSource::SERIES_RESISTANCE
                } else {
                    0.0
                };
                Some((system.register_branch(source.name), series_resistance))
            }
            SourceKind::Current => None,
        };
        registered.push((index, source, branch));
    }

    registered
        .into_iter()
        .map(|(index, source, branch)| {
            let bias = bias.map(|state| (index, state));
            BehavioralStamp::new(source, branch, &names, &system, bias).map(|stamp| (index, stamp))
        })
        .collect()
}

fn first_live_source(circuit: &Circuit) -> Option<BehavioralSource<'_>> {
    circuit
        .elements()
        .iter()
        .find_map(|element| BehavioralSource::from_element(element.as_ref(), None))
}

pub(crate) fn first_live_source_name(circuit: &Circuit) -> Option<&str> {
    first_live_source(circuit).map(|source| source.name)
}

fn unsupported_live_references(circuit: &Circuit, analysis: &str) -> Option<String> {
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
    Voltage { scalar: bool },
    Current,
}

struct BehavioralSource<'a> {
    name: &'a str,
    terminals: [usize; 2],
    expression: &'a Expr,
    params: &'a HashMap<String, f64>,
    kind: SourceKind,
}

impl<'a> BehavioralSource<'a> {
    fn read(element: &'a dyn Element) -> Option<Self> {
        if let Some(source) = element.as_any().downcast_ref::<BehavioralVoltageSource>() {
            return Some(Self {
                name: &source.name,
                terminals: [source.node_p, source.node_n],
                expression: &source.expression,
                params: &source.params,
                kind: SourceKind::Voltage { scalar: false },
            });
        }
        let source = element.as_any().downcast_ref::<BehavioralCurrentSource>()?;
        Some(Self {
            name: &source.name,
            terminals: [source.node_p, source.node_n],
            expression: &source.expression,
            params: &source.params,
            kind: SourceKind::Current,
        })
    }

    fn from_element(element: &'a dyn Element, system: Option<&StampSystem<'_>>) -> Option<Self> {
        let mut source = Self::read(element)?;

        // An invalid programmatic expression must reach validation even if
        // it has no live references. Never descend into it to find out.
        if source.expression.check_limits().is_err() || uses_circuit_references(source.expression) {
            return Some(source);
        }
        // A query for live references must still ignore all scalar sources.
        // Transient trials lower every scalar at the trial time. In DC and
        // AC, allocate a named branch for the built-in voltage model only.
        // Its Thevenin form preserves the original Norton series resistance.
        // Leave time-only AC drives on their existing passive stamp.
        match system? {
            StampSystem::Real(_, Some(_)) => {}
            _ if !matches!(source.kind, SourceKind::Voltage { .. })
                || !(element as &dyn std::any::Any).is::<BehavioralVoltageSource>() =>
            {
                return None
            }
            StampSystem::Ac(_) if uses_time(source.expression) => return None,
            _ => {}
        }
        if let SourceKind::Voltage { scalar } = &mut source.kind {
            *scalar = true;
        }
        Some(source)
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

    fn branch_column(&self, name: &str, system: &StampSystem<'_>) -> Result<usize, String> {
        match self.element_count(name) {
            0 => Err(format!("current reference I({name}) names an unknown device")),
            1 => system.branch_index(name).ok_or_else(|| {
                let analysis = system.analysis();
                format!("current reference I({name}) requires a device with a supported {analysis} branch current")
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
    branch: Option<(usize, f64)>,
    constant: f64,
    coefficients: BTreeMap<usize, f64>,
}

impl BehavioralStamp {
    fn new(
        source: BehavioralSource<'_>,
        branch: Option<(usize, f64)>,
        names: &CircuitNames<'_>,
        system: &StampSystem<'_>,
        bias: Option<(usize, &ElementState)>,
    ) -> Result<Self, String> {
        if source
            .terminals
            .iter()
            .any(|&node| node >= names.circuit.node_count())
        {
            return Err(source.error("a terminal refers to a node outside the circuit"));
        }

        let terminals = source.terminals.map(|node| node.checked_sub(1));
        if matches!(source.kind, SourceKind::Voltage { scalar: true })
            && !matches!(system, StampSystem::Real(_, Some(_)))
        {
            // Preserve scalar evaluation at DC, including IF with an invalid
            // unselected operand. Affine lowering checks every intermediate.
            // AC suppresses the offset and keeps only the series resistance.
            let constant = if matches!(system, StampSystem::Ac(_)) {
                0.0
            } else {
                let mut context = EvalContext::new();
                for (key, value) in source.params {
                    context = context.with_param(key, *value);
                }
                source
                    .expression
                    .evaluate(&context)
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| source.error("invalid or non-finite scalar DC voltage"))?
            };
            return Ok(Self {
                terminals,
                branch,
                constant,
                coefficients: BTreeMap::new(),
            });
        }

        let time = match system {
            StampSystem::Real(_, time) => time.unwrap_or(0.0),
            StampSystem::Ac(_) => {
                // A time-varying coefficient cannot be represented by a single
                // frequency-domain gain. Reject it before evaluating at t=0.
                source
                    .expression
                    .check_limits()
                    .map_err(|e| source.error(e))?;
                if uses_time(source.expression) {
                    return Err(source
                        .error("TIME-dependent live expressions are unsupported in AC analysis"));
                }
                0.0
            }
        };
        let affine = match lower(source.expression, source.params, time) {
            Err(LowerError::NonAffine(_)) => {
                let Some((id, state)) = bias else {
                    return Err(source.error("a nonlinear expression needs a DC operating point"));
                };
                let is_trial = matches!(system, StampSystem::Real(..));
                newton::tangent_line(&source, time, names, (id, state), is_trial)
                    .map_err(|error| source.error(error))?
            }
            affine => affine.map_err(|error| source.error(error))?,
        };
        let mut coefficients = BTreeMap::new();
        for reference in affine.references {
            let column = match reference {
                CircuitReference::Voltage(name) => names.node_column(name),
                CircuitReference::Current(name) => names.branch_column(name, system).map(Some),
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
            terminals,
            branch,
            constant: affine.constant,
            coefficients,
        })
    }

    pub(super) fn stamp(&self, equations: &mut EquationSystem) {
        self.stamp_coefficients(|row, col, value| equations.add_matrix(row, col, value));
        if let Some((branch, _)) = self.branch {
            equations.add_rhs(branch, self.constant);
        } else {
            for (node, sign) in self.terminals.into_iter().zip([1.0, -1.0]) {
                if let Some(row) = node {
                    equations.add_rhs(row, -sign * self.constant);
                }
            }
        }
    }

    pub(super) fn stamp_ac(&self, equations: &mut ComplexEquationSystem) {
        // The coefficients are the small-signal derivative at the bias. Offsets
        // affect the DC bias and supply no phasor excitation.
        self.stamp_coefficients(|row, col, value| equations.add_matrix(row, col, value.into()));
    }

    fn stamp_coefficients(&self, mut add: impl FnMut(usize, usize, f64)) {
        let terminals = self.terminals.into_iter().zip([1.0, -1.0]);

        if let Some((branch, series_resistance)) = self.branch {
            // The branch equation is V(+) - V(-) - R*I - sum(a_k * x_k) = constant.
            for (node, sign) in terminals {
                if let Some(row) = node {
                    add(row, branch, sign);
                    add(branch, row, sign);
                }
            }
            if series_resistance != 0.0 {
                add(branch, branch, -series_resistance);
            }
            for (&column, &coefficient) in &self.coefficients {
                add(branch, column, -coefficient);
            }
        } else {
            // Positive source current leaves the positive node.
            for (node, sign) in terminals {
                if let Some(row) = node {
                    for (&column, &coefficient) in &self.coefficients {
                        add(row, column, sign * coefficient);
                    }
                }
            }
        }
    }
}
