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

        let constraints = if self == Self::UseInitialConditions {
            Some(independent_constraints(circuit)?)
        } else {
            None
        };
        let mut dc = DCAnalysis::new();
        dc.newton.vntol = 1e-9;
        let (voltages, state) = dc.solve_bias(circuit, ElementState::new(), |bias| {
            let mut matrix = MNAMatrix::stamp_real(circuit, Some(0.0), |id, element, eq| {
                let device = element.as_any();
                if let Some(v) = device.downcast_ref::<VoltageSource>() {
                    v.stamp_value(eq, initial_drive(v.waveform.as_ref(), v.value));
                } else if let Some(i) = device.downcast_ref::<CurrentSource>() {
                    i.stamp_value(eq, initial_drive(i.waveform.as_ref(), i.value));
                } else {
                    if constraints.is_some() {
                        if let Some(l) = device.downcast_ref::<Inductor>() {
                            stamp_current(eq, l);
                            return;
                        }
                        if let Some(d) = device.downcast_ref::<Diode>() {
                            if d.has_storage() && d.rs > 0.0 {
                                // At zero junction charge the full terminal
                                // voltage drops across the series resistance.
                                eq.stamp_capacitor(d.node_p, d.node_n, d.rs.recip(), 0.0);
                                return;
                            }
                        }
                    }
                    element.stamp_operating_point(eq, bias, id);
                }
            });
            if let Some(ic) = &constraints {
                for &(p, n, voltage) in &ic.voltages {
                    stamp_voltage(&mut matrix.eq, p, n, voltage);
                }
            }
            Ok(matrix)
        })?;
        if let Some(ic) = constraints {
            ic.validate(&voltages)?;
        }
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
    redundant: Vec<&'a Capacitor>,
}

impl Constraints<'_> {
    // A loop of voltage constraints leaves a circulating current
    // undetermined. Verify the skipped equations against the solution.
    fn validate(&self, voltages: &DVector<f64>) -> Result<()> {
        for c in &self.redundant {
            let p = super::TransientAnalysis::node_voltage(voltages, c.node_p);
            let n = super::TransientAnalysis::node_voltage(voltages, c.node_n);
            let expected = c.initial_voltage.unwrap_or_default();
            let scale = p.abs().max(n.abs()).max(expected.abs());
            if ((p - n) - expected).abs() > 1e-12 + 1e-12 * scale {
                return Err(SpicError::Analysis(format!(
                    "inconsistent .TRAN UIC voltage for '{}': expected {expected} V, got {} V",
                    c.name,
                    p - n
                )));
            }
        }
        Ok(())
    }
}

// Keep a spanning forest of independent ideal voltage constraints, giving
// named voltage sources priority so their branch currents remain available.
fn independent_constraints(circuit: &Circuit) -> Result<Constraints<'_>> {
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
            return Err(SpicError::Analysis("invalid .TRAN UIC terminal".into()));
        }
        let a = root(&mut parents, p);
        let b = root(&mut parents, n);
        parents[a] = b;
        Ok(a != b)
    };
    for element in circuit.elements() {
        if let Some(v) = element.as_any().downcast_ref::<VoltageSource>() {
            join(v.node_p, v.node_n)?;
        }
    }
    let mut constraints = Constraints::default();
    for element in circuit.elements() {
        let device = element.as_any();
        let value = if let Some(c) = device.downcast_ref::<Capacitor>() {
            if join(c.node_p, c.node_n)? {
                constraints.voltages.push((
                    c.node_p,
                    c.node_n,
                    c.initial_voltage.unwrap_or_default(),
                ));
            } else {
                constraints.redundant.push(c);
            }
            c.initial_voltage
        } else if let Some(l) = device.downcast_ref::<Inductor>() {
            if l.node_p >= circuit.node_count() || l.node_n >= circuit.node_count() {
                return Err(SpicError::Analysis(format!(
                    "invalid .TRAN UIC terminal on '{}'",
                    l.name
                )));
            }
            l.initial_current
        } else {
            continue;
        };
        if value.is_some_and(|ic| !ic.is_finite()) {
            return Err(SpicError::Analysis(format!(
                "non-finite IC on '{}'",
                element.get_name()
            )));
        }
    }
    // An initially uncharged junction starts at zero voltage unless its
    // terminals are already forced by ideal sources or explicit conditions.
    for (id, element) in circuit.elements().iter().enumerate() {
        if let Some(d) = element.as_any().downcast_ref::<Diode>() {
            if d.has_storage() && d.rs == 0.0 && join(d.node_p, d.node_n)? {
                constraints.voltages.push((d.node_p, d.node_n, 0.0));
            }
        }
        for branch in junction_capacitors(element.as_ref(), id) {
            if join(branch.p, branch.n)? {
                constraints.voltages.push((branch.p, branch.n, 0.0));
            }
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
