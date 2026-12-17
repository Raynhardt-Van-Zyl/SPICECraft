use super::{
    junction_capacitors, Capacitor, Circuit, CurrentSource, DCAnalysis, DVector, Diode,
    ElementState, Inductor, MNAMatrix, Result, SourceWaveform, SpicError, VoltageSource,
};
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
            return Ok((voltages, state));
        }

        let uic = self == Self::UseInitialConditions;
        let constraints = independent_constraints(circuit, uic)?;
        let mut dc = DCAnalysis::new();
        dc.newton.vntol = 1e-9;
        let (voltages, state) = dc.solve_bias(circuit, ElementState::new(), |bias| {
            let mut matrix = MNAMatrix::stamp_real(circuit, Some(0.0), |id, element, eq| {
                let device = element.as_any();
                if let Some(v) = device.downcast_ref::<VoltageSource>() {
                    v.stamp_value(eq, initial_drive(v.waveform.as_ref(), v.value));
                    return;
                }
                if let Some(i) = device.downcast_ref::<CurrentSource>() {
                    i.stamp_value(eq, initial_drive(i.waveform.as_ref(), i.value));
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
            for &(p, n, voltage) in &constraints.voltages {
                stamp_voltage(&mut matrix.eq, p, n, voltage);
            }
            Ok(matrix)
        })?;
        constraints.validate(&voltages, uic)?;
        Ok((voltages, state))
    }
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

#[derive(Default)]
struct Constraints<'a> {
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
fn independent_constraints(circuit: &Circuit, uic: bool) -> Result<Constraints<'_>> {
    let mut constraints = Constraints::default();
    if !uic && circuit.initial_voltages().is_empty() {
        return Ok(constraints);
    }
    let mut parents: Vec<_> = (0..circuit.node_count()).collect();
    fn root(parents: &mut [usize], mut node: usize) -> usize {
        while parents[node] != node {
            parents[node] = parents[parents[node]];
            node = parents[node];
        }
        node
    }
    let mut join = |p: usize, n: usize| -> Result<bool> {
        if p >= parents.len() || n >= parents.len() {
            return Err(SpicError::Analysis(
                "invalid transient startup terminal".into(),
            ));
        }
        let a = root(&mut parents, p);
        let b = root(&mut parents, n);
        parents[a] = b;
        Ok(a != b)
    };
    for element in circuit.elements() {
        let device = element.as_any();
        if let Some(v) = device.downcast_ref::<VoltageSource>() {
            join(v.node_p, v.node_n)?;
        } else if !uic {
            if let Some(l) = device.downcast_ref::<Inductor>() {
                join(l.node_p, l.node_n)?;
            }
        }
    }

    // During ordinary startup the node clamp is present in the initial
    // bias equations only. The first integration step releases it.
    if !uic {
        for (&node, &voltage) in circuit.initial_voltages() {
            if join(node, 0)? {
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
            if join(c.node_p, c.node_n)? {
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
    // Junctions whose terminals are already forced by ideal voltage
    // constraints start at that imposed voltage.
    for (id, element) in circuit.elements().iter().enumerate() {
        let mut junction = |p, n, series_resistance: bool| -> Result<()> {
            let voltage = circuit.initial_difference(p, n);
            if !voltage.is_finite() {
                return Err(SpicError::Analysis(format!(
                    "non-finite junction IC on '{}'",
                    element.get_name()
                )));
            }
            if !series_resistance && join(p, n)? {
                constraints.voltages.push((p, n, voltage));
            }
            Ok(())
        };
        if let Some(d) = element.as_any().downcast_ref::<Diode>() {
            if d.has_storage() {
                junction(d.node_p, d.node_n, d.rs > 0.0)?;
            }
        }
        for branch in junction_capacitors(element.as_ref(), id) {
            junction(branch.p, branch.n, false)?;
        }
    }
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
