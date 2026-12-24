mod charge;
pub(super) mod coupled;
mod voltage_paths;

use super::{
    junction_capacitors, Capacitor, Circuit, CurrentSource, DCAnalysis, DVector, Diode,
    ElementState, Inductor, MNAMatrix, Result, SourceWaveform, SpicError, VoltageSource,
};
use crate::analysis::dc::Port;
use crate::circuit::elements::Resistor;
use crate::circuit::Latches;
use crate::stamping::EquationSystem;

/// How to obtain the time-zero sample and the initial charge and flux histories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransientStartup {
    /// Legacy programmatic behavior. All nodes and storage elements start at zero.
    Zero,
    /// Solve the initial bias with capacitors open and inductors shorted.
    OperatingPoint,
    /// Apply capacitor voltages and inductor currents from IC=, defaulting to zero.
    UseInitialConditions,
}

impl TransientStartup {
    pub(super) fn initialize(
        self,
        circuit: &Circuit,
        nonlinear: bool,
    ) -> Result<(DVector<f64>, ElementState)> {
        if self == Self::Zero {
            let voltages = DVector::zeros(circuit.node_count().saturating_sub(1));
            let mut state = ElementState::new();
            if nonlinear {
                DCAnalysis::update_device_state(circuit, &voltages, &mut state);
            }
            // Classify zero controls once. No solve can feed back here.
            let latches = Latches::of(circuit);
            let selected = latches.next(&state);
            latches.set(&mut state, &selected);
            return Ok((voltages, state));
        }

        let uic = self == Self::UseInitialConditions;
        let mut constraints = None;
        let mut dc = DCAnalysis::new();
        dc.newton.vntol = 1e-9;
        let stamp = |bias: &ElementState, previous: Option<&DVector<f64>>, drive: f64| {
            let mut matrix = MNAMatrix::stamp_real(circuit, Some(0.0), |id, element, eq| {
                let device = element.as_any();
                if let Some(v) = device.downcast_ref::<VoltageSource>() {
                    v.stamp_value(eq, drive * initial_drive(v.waveform.as_ref(), v.value));
                    return;
                }
                if let Some(i) = device.downcast_ref::<CurrentSource>() {
                    i.stamp_value(eq, drive * initial_drive(i.waveform.as_ref(), i.value));
                    return;
                }
                if uic {
                    if let Some(l) = device.downcast_ref::<Inductor>() {
                        stamp_current(eq, l);
                        return;
                    }
                    if let Some(d) = device.downcast_ref::<Diode>() {
                        if d.has_storage() && d.rs > 0.0 {
                            // A specified junction voltage is behind Rs.
                            // The terminal current is (Vterminal − Vj) / Rs.
                            let vj = circuit.initial_difference(d.node_p, d.node_n);
                            eq.stamp_capacitor(d.node_p, d.node_n, d.rs.recip(), vj / d.rs);
                            return;
                        }
                    }
                }
                element.stamp_operating_point(eq, bias, id);
            });
            // Select the constraints from the first time-zero linearization
            // and keep the same unknowns throughout the Newton iteration.
            let active = match &mut constraints {
                Some(active) => active,
                None => constraints.insert(independent_constraints(circuit, uic, &matrix)?),
            };
            for &(p, n, voltage) in &active.voltages {
                stamp_voltage(&mut matrix.eq, p, n, voltage);
            }
            active.charge.stamp(&mut matrix.eq, bias, previous)?;
            Ok(matrix)
        };
        let (voltages, state) = dc.solve_or_continue(circuit, &ElementState::new(), stamp)?;
        if let Some(active) = constraints {
            active.validate(&voltages, uic)?;
        }
        Ok((voltages, state))
    }
}

/// A single storage element driven by a resistive Thévenin equivalent
/// has one exponential mode. Only estimate it when the port is neither
/// floating nor constrained by an ideal voltage source. A failed probe
/// must leave the ordinary adaptive controller in charge.
pub(super) fn passive_decay(circuit: &Circuit, state: &ElementState, reltol: f64) -> Option<f64> {
    let mut fixed = voltage_paths::Forest::new(circuit.node_count());
    let mut grounded = fixed.clone();
    let mut storage = None;
    for element in circuit.elements() {
        // A custom element can expose a built-in model via as_any()
        // while providing different DC and transient equations.
        let device = element.as_ref() as &dyn std::any::Any;
        if let Some(v) = device.downcast_ref::<VoltageSource>() {
            if v.waveform.is_some() {
                return None;
            }
            fixed.join(v.node_p, v.node_n).ok()?;
            grounded.join(v.node_p, v.node_n).ok()?;
        } else if let Some(i) = device.downcast_ref::<CurrentSource>() {
            if i.waveform.is_some() {
                return None;
            }
        } else if let Some(r) = device.downcast_ref::<Resistor>() {
            if !r.valid_temperature_model() {
                return None;
            }
            grounded.join(r.node_p, r.node_n).ok()?;
        } else if storage.is_some() {
            return None;
        } else if let Some(c) = device.downcast_ref::<Capacitor>() {
            storage = Some((c.node_p, c.node_n, c.value, Port::Nodes(c.node_p, c.node_n)));
        } else {
            let l = device.downcast_ref::<Inductor>()?;
            storage = Some((l.node_p, l.node_n, l.value, Port::Branch(&l.name)));
        }
    }
    let (p, n, value, port) = storage?;
    // join returns true when the terminals were previously disconnected.
    if value <= 0.0
        || !value.is_finite()
        || !fixed.join(p, n).ok()?
        || grounded.join(p, 0).ok()?
        || grounded.join(n, 0).ok()?
    {
        return None;
    }

    let mut matrix = MNAMatrix::stamp_dc(circuit);
    let sources = matrix.eq.rhs.clone();
    let response = port.drive(&mut matrix).ok()?;
    let measured = port.measure(&matrix, &response).ok()?;
    // A 1 A test measures R at an open capacitor. At a shorted inductor
    // the current into the positive terminal of a 1 V test is −1/R.
    let (initial, tau, max_v, max_i) = match port {
        Port::Nodes(..) => (
            state.node_voltages.get(&p)? - state.node_voltages.get(&n)?,
            value * measured,
            measured,
            1.0,
        ),
        Port::Branch(name) => (
            *state.branch_currents.get(&name.to_ascii_lowercase())?,
            -value * measured,
            1.0,
            -measured,
        ),
    };
    // A passive network cannot amplify a single test drive. Discard active
    // networks that do, and numerically suspect probes even when the solver
    // residual was small.
    let (voltages, currents) = response.as_slice().split_at(matrix.eq.node_unknowns);
    if tau <= 0.0
        || !tau.is_normal()
        || voltages.iter().any(|v| v.abs() > max_v * (1.0 + 1e-8))
        || currents.iter().any(|i| i.abs() > max_i * (1.0 + 1e-8))
    {
        return None;
    }

    // Symmetry gives the final storage state qᵀ A⁻¹ b = (A⁻¹ q)ᵀ b
    // directly from the probe. Skip settled states, including tiny drives
    // on their own relative scale, and avoid overflowing companion stamps.
    let target = response.dot(&sources);
    let scale = initial.abs().max(target.abs());
    let excursion = (initial - target).abs();
    let slope = 2.0 * (value / (reltol * tau));
    (excursion.is_finite()
        && excursion > reltol * reltol * scale
        && slope.is_finite()
        && (slope * scale).is_finite())
    .then_some(tau)
}

// A pulse switching at zero starts with its pre-edge bias. A PWL source
// already uses its left limit at repeated knots. Sine phase applies at zero.
fn initial_drive(waveform: Option<&SourceWaveform>, dc: f64) -> f64 {
    match waveform {
        Some(SourceWaveform::Pulse {
            initial,
            delay: 0.0,
            ..
        }) => *initial,
        Some(waveform) => waveform.value_at(0.0),
        None => dc,
    }
}

/// Whether a source has a value just after time zero that differs from its
/// value in the initial sample.
pub(super) fn jumps_at_zero(circuit: &Circuit) -> bool {
    let waveform = |device: &dyn std::any::Any| {
        let voltage = device.downcast_ref::<VoltageSource>();
        let current = device.downcast_ref::<CurrentSource>();
        match voltage.map_or_else(|| current?.waveform.as_ref(), |v| v.waveform.as_ref())? {
            SourceWaveform::Pulse {
                initial,
                pulsed,
                delay: 0.0,
                rise: 0.0,
                ..
            } => Some(initial != pulsed),
            SourceWaveform::Pwl { points } => {
                let mut knots = points.iter().filter(|knot| knot.0 == 0.0);
                Some(knots.next()?.1 != knots.next_back()?.1)
            }
            _ => None,
        }
    };
    let mut elements = circuit.elements().iter();
    elements.any(|element| waveform(element.as_any()) == Some(true))
}

#[derive(Default)]
struct Constraints<'a> {
    charge: charge::ChargeBalance<'a>,
    voltages: Vec<(usize, usize, f64)>,
    redundant: Vec<(&'a str, usize, usize, f64)>,
}

impl Constraints<'_> {
    // A loop of voltage constraints leaves a circulating current
    // undetermined. Verify the skipped equations against the solution.
    fn validate(&self, voltages: &DVector<f64>, uic: bool) -> Result<()> {
        let directive = if uic { ".TRAN UIC" } else { ".IC" };
        for &(name, p, n, expected) in &self.redundant {
            let p = super::TransientAnalysis::node_voltage(voltages, p);
            let n = super::TransientAnalysis::node_voltage(voltages, n);
            let scale = p.abs().max(n.abs()).max(expected.abs());
            if ((p - n) - expected).abs() > 1e-12 + 1e-12 * scale {
                return Err(SpicError::Analysis(format!(
                    "inconsistent {directive} voltage for '{name}': expected {expected} V, got {} V",
                    p - n
                )));
            }
        }
        Ok(())
    }
}

// Keep a spanning forest of independent ideal voltage constraints, giving
// named voltage sources priority so their branch currents remain available.
fn independent_constraints<'a>(
    circuit: &'a Circuit,
    uic: bool,
    matrix: &MNAMatrix,
) -> Result<Constraints<'a>> {
    let mut constraints = Constraints::default();
    if !uic && circuit.initial_voltages().is_empty() {
        return Ok(constraints);
    }
    let mut paths = voltage_paths::VoltagePaths::new(circuit, uic, matrix)?;

    // During ordinary startup the node clamp is present in the initial
    // bias equations only. The first integration step releases it.
    if !uic {
        for (&node, &voltage) in circuit.initial_voltages() {
            if paths.join(node, 0, &constraints.voltages)? {
                constraints.voltages.push((node, 0, voltage));
            } else {
                let name = circuit.node_name(node).unwrap_or_default();
                constraints.redundant.push((name, node, 0, voltage));
            }
        }
        return Ok(constraints);
    }

    // With UIC only the storage elements retain the requested voltages.
    // An explicit device IC (even zero) takes precedence over .IC.
    for element in circuit.elements() {
        let device = element.as_any();
        let value = if let Some(c) = device.downcast_ref::<Capacitor>() {
            let voltage = c
                .initial_voltage
                .unwrap_or_else(|| circuit.initial_difference(c.node_p, c.node_n));
            if paths.join(c.node_p, c.node_n, &constraints.voltages)? {
                constraints.voltages.push((c.node_p, c.node_n, voltage));
            } else {
                constraints
                    .redundant
                    .push((&c.name, c.node_p, c.node_n, voltage));
            }
            voltage
        } else if let Some(l) = device.downcast_ref::<Inductor>() {
            if l.node_p >= circuit.node_count() || l.node_n >= circuit.node_count() {
                return Err(SpicError::Analysis(format!(
                    "invalid .TRAN UIC terminal on '{}'",
                    l.name
                )));
            }
            l.initial_current.unwrap_or_default()
        } else {
            continue;
        };
        if !value.is_finite() {
            return Err(SpicError::Analysis(format!(
                "non-finite IC on '{}'",
                element.get_name()
            )));
        }
    }
    constraints.charge =
        charge::ChargeBalance::compile(circuit, &mut paths, &mut constraints.voltages)?;
    Ok(constraints)
}

fn stamp_voltage(eq: &mut EquationSystem, p: usize, n: usize, voltage: f64) {
    // This temporary current unknown must never alias a named sense branch.
    let branch = eq.add_auxiliary_unknown();
    for (node, sign) in [(p, 1.), (n, -1.)] {
        if node > 0 {
            eq.add_matrix(node - 1, branch, sign);
            eq.add_matrix(branch, node - 1, sign);
        }
    }
    eq.add_rhs(branch, voltage);
}

fn stamp_current(eq: &mut EquationSystem, l: &Inductor) {
    // Retain the named branch to support dependent sources and mutual flux.
    let branch = eq.register_branch_current(&l.name);
    for (node, sign) in [(l.node_p, 1.), (l.node_n, -1.)] {
        if node > 0 {
            eq.add_matrix(node - 1, branch, sign);
        }
    }
    eq.add_matrix(branch, branch, 1.);
    eq.add_rhs(branch, l.initial_current.unwrap_or_default());
}
