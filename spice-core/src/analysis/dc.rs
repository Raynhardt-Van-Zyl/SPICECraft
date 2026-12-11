use crate::circuit::elements::{
    BJTState, Capacitor, Diode, DiodeState, ElementType, Inductor, Mosfet, MosfetState, Resistor,
    BJT,
};
use crate::circuit::{Circuit, Element, ElementState};
use crate::solver::mna::first_live_source_name;
use crate::solver::{MNAMatrix, NewtonRaphson};
use crate::{Result, SpicError};
use nalgebra::DVector;

fn dc_sample_matrix(circuit: &Circuit) -> Result<MNAMatrix> {
    let matrix = MNAMatrix::stamp_dc(circuit);
    if matrix.eq.rhs.iter().any(|value| !value.is_finite())
        || matrix
            .eq
            .sparse_entries()
            .any(|(_, _, value)| !value.is_finite())
    {
        return Err(SpicError::Solver(
            "DC sample matrix contains non-finite values".into(),
        ));
    }
    Ok(matrix)
}

pub(super) fn solve_dc_node_voltages(circuit: &Circuit) -> Result<DVector<f64>> {
    let mut matrix = dc_sample_matrix(circuit)?;
    let solution = matrix.solve_dc_trial()?;
    Ok(matrix.node_solution(&solution))
}

pub(super) fn solve_dc_voltage(circuit: &Circuit, node: usize) -> Result<f64> {
    let solution = dc_sample_matrix(circuit)?.solve_dc_trial()?;
    match node.checked_sub(1) {
        Some(column) => solution.get(column).copied().ok_or_else(|| {
            SpicError::Analysis(format!("node index {node} is outside the DC solution"))
        }),
        None => Ok(0.0),
    }
}

pub(super) fn validate_dc_trial_value(element: &dyn Element, value: f64) -> Result<f64> {
    let name = element.get_name();
    if !value.is_finite() {
        return Err(SpicError::Analysis(format!(
            "non-finite trial value for element '{name}'"
        )));
    }
    let device = element.as_any();
    if value < 0.0
        && (device.is::<Resistor>() || device.is::<Capacitor>() || device.is::<Inductor>())
    {
        return Err(SpicError::Analysis(format!(
            "negative trial value for passive element '{name}'"
        )));
    }
    if value == 0.0 && device.is::<Resistor>() {
        return Err(SpicError::Analysis(format!(
            "zero trial resistance for element '{name}'"
        )));
    }
    Ok(value)
}

pub(super) fn perturb_dc_voltage(
    circuit: &mut Circuit,
    node: usize,
    element: usize,
    nominal_value: f64,
    trial_values: [f64; 2],
) -> Result<[f64; 2]> {
    for value in trial_values {
        validate_dc_trial_value(circuit.elements()[element].as_ref(), value)?;
    }
    circuit.elements_mut()[element].set_value(trial_values[0]);
    let voltages = solve_dc_voltage(circuit, node).and_then(|first| {
        circuit.elements_mut()[element].set_value(trial_values[1]);
        solve_dc_voltage(circuit, node).map(|second| [first, second])
    });
    circuit.elements_mut()[element].set_value(nominal_value);
    voltages
}

pub struct DCAnalysis {
    pub newton: NewtonRaphson,
}

impl Default for DCAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl DCAnalysis {
    pub fn new() -> Self {
        Self {
            newton: NewtonRaphson::default(),
        }
    }

    pub fn run(&self, circuit: &Circuit) -> Result<DVector<f64>> {
        let num_nodes = circuit.node_count();
        let num_unknowns = num_nodes.saturating_sub(1);

        if num_unknowns == 0 && first_live_source_name(circuit).is_none() {
            return Ok(DVector::zeros(1));
        }

        self.solve_operating_point(circuit)
    }

    pub fn operating_point(&self, circuit: &Circuit) -> Result<DVector<f64>> {
        self.run(circuit)
    }

    pub fn operating_point_state(&self, circuit: &Circuit) -> Result<(DVector<f64>, ElementState)> {
        self.solve_operating_point_with_state(circuit)
    }

    fn solve_operating_point(&self, circuit: &Circuit) -> Result<DVector<f64>> {
        self.solve_operating_point_with_state(circuit)
            .map(|(solution, _)| solution)
    }

    fn solve_operating_point_with_state(
        &self,
        circuit: &Circuit,
    ) -> Result<(DVector<f64>, ElementState)> {
        const MAX_ITERATIONS: usize = 200;
        const VOLTAGE_TOLERANCE: f64 = 1e-6;

        let has_live_references = first_live_source_name(circuit).is_some();
        let mut state = ElementState::new();
        let mut previous: Option<DVector<f64>> = None;

        for iteration in 0..MAX_ITERATIONS {
            let mut mna = MNAMatrix::stamp_operating_point(circuit, &state);
            let solved_full = mna.solve_dc()?;
            let solved = mna.node_solution(&solved_full);
            let solution = if let Some(prev) = &previous {
                if iteration < 4 {
                    solved
                } else if has_live_references {
                    prev.zip_map(&solved, f64::midpoint)
                } else {
                    prev + (solved - prev) * 0.5
                }
            } else {
                solved
            };

            let max_delta = previous
                .as_ref()
                .map(|prev| {
                    solution
                        .iter()
                        .zip(prev.iter())
                        .map(|(a, b)| (a - b).abs())
                        .fold(0.0, f64::max)
                })
                .unwrap_or(f64::INFINITY);

            let state_delta = Self::update_device_state(circuit, &solution, &mut state);

            if max_delta.max(state_delta) < VOLTAGE_TOLERANCE {
                return Ok((solution, state));
            }

            previous = Some(solution);
        }

        if has_live_references {
            return Err(crate::SpicError::ConvergenceFailed {
                iterations: MAX_ITERATIONS,
            });
        }

        previous
            .map(|solution| (solution, state))
            .ok_or(crate::SpicError::Analysis(
                "DC operating point did not produce a solution".to_string(),
            ))
    }

    fn node_voltage(solution: &DVector<f64>, node_idx: usize) -> f64 {
        if node_idx == 0 {
            0.0
        } else {
            solution.get(node_idx - 1).copied().unwrap_or(0.0)
        }
    }

    fn update_device_state(
        circuit: &Circuit,
        solution: &DVector<f64>,
        state: &mut ElementState,
    ) -> f64 {
        let previous_diode_states = state.diode_state_snapshot();
        let previous_mosfet_states = state.mosfet_state_snapshot();
        let previous_bjt_states = state.bjt_state_snapshot();
        let mut max_state_delta = 0.0_f64;

        state.clear_semiconductor_states();

        for (element_id, element) in circuit.elements().iter().enumerate() {
            match element.element_type() {
                ElementType::Diode => {
                    if let Some(diode) = element.as_any().downcast_ref::<Diode>() {
                        let vd = Self::node_voltage(solution, diode.node_p)
                            - Self::node_voltage(solution, diode.node_n);
                        let (current, conductance) = diode.shockley(vd);
                        if let Some(previous) = previous_diode_states.get(&element_id) {
                            max_state_delta = max_state_delta.max((vd - previous.voltage).abs());
                        }
                        state.set_diode_state(
                            element_id,
                            DiodeState {
                                voltage: vd,
                                current,
                                conductance,
                            },
                        );
                    }
                }
                ElementType::Mosfet => {
                    if let Some(mosfet) = element.as_any().downcast_ref::<Mosfet>() {
                        let vd = Self::node_voltage(solution, mosfet.node_d);
                        let vg = Self::node_voltage(solution, mosfet.node_g);
                        let vs = Self::node_voltage(solution, mosfet.node_s);
                        let vb = Self::node_voltage(solution, mosfet.node_b);
                        let vgs = vg - vs;
                        let vds = vd - vs;
                        let vbs = vb - vs;
                        let (ids, gm, gds) = mosfet.ids(vgs, vds, vbs);
                        if let Some(previous) = previous_mosfet_states.get(&element_id) {
                            max_state_delta = max_state_delta
                                .max((vgs - previous.vgs).abs())
                                .max((vds - previous.vds).abs())
                                .max((vbs - previous.vbs).abs());
                        }
                        state.set_mosfet_state(
                            element_id,
                            MosfetState {
                                vgs,
                                vds,
                                vbs,
                                ids,
                                gm,
                                gds,
                            },
                        );
                    }
                }
                ElementType::BJT => {
                    if let Some(bjt) = element.as_any().downcast_ref::<BJT>() {
                        let vc = Self::node_voltage(solution, bjt.node_c);
                        let vb = Self::node_voltage(solution, bjt.node_b);
                        let ve = Self::node_voltage(solution, bjt.node_e);
                        let raw_vbe = vb - ve;
                        let raw_vbc = vb - vc;
                        let (vbe, vbc) =
                            if let Some(previous) = previous_bjt_states.get(&element_id) {
                                (
                                    Self::limit_junction_voltage(raw_vbe, previous.vbe),
                                    Self::limit_junction_voltage(raw_vbc, previous.vbc),
                                )
                            } else {
                                (raw_vbe.clamp(-5.0, 1.0), raw_vbc.clamp(-5.0, 1.0))
                            };
                        max_state_delta = max_state_delta
                            .max((raw_vbe - vbe).abs())
                            .max((raw_vbc - vbc).abs());
                        if let Some(previous) = previous_bjt_states.get(&element_id) {
                            max_state_delta = max_state_delta
                                .max((vbe - previous.vbe).abs())
                                .max((vbc - previous.vbc).abs());
                        }
                        let (ic, ib, ie) = bjt.terminal_currents(vbe, vbc);
                        state.set_bjt_state(
                            element_id,
                            BJTState {
                                vbe,
                                vbc,
                                ic,
                                ib,
                                ie,
                            },
                        );
                    }
                }
                _ => {}
            }
        }

        max_state_delta
    }

    fn limit_junction_voltage(candidate: f64, previous: f64) -> f64 {
        let max_step = 0.2;
        let delta = (candidate - previous).clamp(-max_step, max_step);
        (previous + delta).clamp(-5.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub struct DCSweepResult {
    pub source_values: Vec<f64>,
    pub node_voltages: Vec<DVector<f64>>,
    pub source_name: String,
}

pub struct DCSweepAnalysis {
    pub newton: NewtonRaphson,
}

impl Default for DCSweepAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl DCSweepAnalysis {
    pub fn new() -> Self {
        Self {
            newton: NewtonRaphson::default(),
        }
    }

    fn find_source_index(circuit: &Circuit, source_name: &str) -> Option<usize> {
        circuit
            .elements()
            .iter()
            .position(|e| e.get_name() == source_name)
    }

    pub fn sweep_1d(
        &self,
        circuit: &mut Circuit,
        source_name: &str,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<DCSweepResult> {
        let source_idx = Self::find_source_index(circuit, source_name).ok_or_else(|| {
            crate::SpicError::Analysis(format!("Source '{}' not found", source_name))
        })?;

        let original_value = circuit.elements()[source_idx].get_value();

        let step = if points > 1 {
            (end - start) / (points - 1) as f64
        } else {
            0.0
        };

        let mut source_values = Vec::with_capacity(points);
        let mut node_voltages = Vec::with_capacity(points);

        for i in 0..points {
            let value = start + step * i as f64;
            circuit.elements_mut()[source_idx].set_value(value);

            let solution = match DCAnalysis::new().run(circuit) {
                Ok(solution) => solution,
                Err(error) => {
                    circuit.elements_mut()[source_idx].set_value(original_value);
                    return Err(error);
                }
            };

            source_values.push(value);
            node_voltages.push(solution);
        }

        circuit.elements_mut()[source_idx].set_value(original_value);

        Ok(DCSweepResult {
            source_values,
            node_voltages,
            source_name: source_name.to_string(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct TFResult {
    pub gain: f64,
    pub input_impedance: f64,
    pub output_impedance: f64,
    pub input_source: String,
    pub output_node: String,
}

pub struct TransferFunctionAnalysis {
    pub newton: NewtonRaphson,
}

impl Default for TransferFunctionAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFunctionAnalysis {
    pub fn new() -> Self {
        Self {
            newton: NewtonRaphson::default(),
        }
    }

    pub fn run(
        &self,
        circuit: &mut Circuit,
        input_source: &str,
        output_node: &str,
    ) -> Result<TFResult> {
        let num_nodes = circuit.node_count();
        let num_unknowns = num_nodes.saturating_sub(1);

        if num_unknowns == 0 {
            return Err(crate::SpicError::Analysis(
                "Not enough nodes for transfer function analysis".to_string(),
            ));
        }

        let output_node_idx = circuit.get_node_index(output_node).ok_or_else(|| {
            crate::SpicError::Analysis(format!("Node '{}' not found", output_node))
        })?;

        let source_idx =
            DCSweepAnalysis::find_source_index(circuit, input_source).ok_or_else(|| {
                crate::SpicError::Analysis(format!("Source '{}' not found", input_source))
            })?;

        let source_value = circuit.elements()[source_idx].get_value();

        let delta_v = 0.001;
        circuit.elements_mut()[source_idx].set_value(source_value + delta_v);

        let operating_points = DCAnalysis::new().run(circuit).and_then(|op1| {
            circuit.elements_mut()[source_idx].set_value(source_value - delta_v);
            DCAnalysis::new().run(circuit).map(|op2| (op1, op2))
        });
        circuit.elements_mut()[source_idx].set_value(source_value);
        let (op1, op2) = operating_points?;

        let output_matrix_idx = output_node_idx.saturating_sub(1);

        if output_matrix_idx >= op1.len() {
            return Err(crate::SpicError::Analysis(format!(
                "Node index {} out of range for solution vector",
                output_node_idx
            )));
        }

        let delta_vo = op1[output_matrix_idx] - op2[output_matrix_idx];
        let gain = delta_vo / (2.0 * delta_v);

        let delta_i = 2.0 * delta_v / 1e6;
        let input_impedance = (2.0 * delta_v) / delta_i.max(1e-12);

        let output_impedance = delta_v / delta_vo.max(1e-12) * 1e6;

        Ok(TFResult {
            gain,
            input_impedance,
            output_impedance,
            input_source: input_source.to_string(),
            output_node: output_node.to_string(),
        })
    }
}
