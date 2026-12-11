use crate::analysis::TransientResult;
use crate::circuit::elements::{
    Capacitor, CurrentSource, Diode, DiodeState, ElementState, ElementStateKey, ElementStateSlot,
    Inductor, Mosfet, MosfetState, VoltageSource, BSIM3, VDMOS,
};
use crate::circuit::Circuit;
use crate::solver::integration::BreakpointTable;
use crate::solver::{IntegrationMethod, MNAMatrix, TimestepController};
use crate::Result;
use nalgebra::DVector;

pub struct TransientAnalysis {
    pub stop_time: f64,
    pub time_step: f64,
    pub method: IntegrationMethod,
    pub timestep_controller: TimestepController,
}

impl Default for TransientAnalysis {
    fn default() -> Self {
        Self::new(1e-3, 1e-6)
    }
}

impl TransientAnalysis {
    pub fn new(stop_time: f64, time_step: f64) -> Self {
        Self {
            stop_time,
            time_step,
            method: IntegrationMethod::Trapezoidal,
            timestep_controller: TimestepController {
                min_timestep: (time_step * 1e-3).max(1e-12),
                max_timestep: (time_step * 100.0).max(time_step),
                ..TimestepController::default()
            },
        }
    }

    pub fn with_method(mut self, method: IntegrationMethod) -> Self {
        self.method = method;
        self
    }

    pub fn run(&self, circuit: &Circuit) -> Result<TransientResult> {
        crate::solver::mna::require_no_live_references(circuit, "transient")?;
        let num_nodes = circuit.node_count();
        let mut time_points = Vec::new();
        let mut voltages = Vec::new();

        let mut t = 0.0;
        let mut dt = self.time_step;

        let mut state = ElementState::new();
        let matrix_size = num_nodes.saturating_sub(1);
        let mut solution_old = DVector::zeros(matrix_size);
        Self::update_device_state(
            circuit,
            &solution_old,
            std::collections::HashMap::new(),
            self.time_step,
            &mut state,
        );

        let breakpoints = self.compute_breakpoints(circuit);
        let breakpoint_tolerance = self.timestep_controller.min_timestep * 10.0;

        time_points.push(t);
        voltages.push(solution_old.clone());

        while t < self.stop_time {
            let current_time = t;
            let next_breakpoint = breakpoints.next_breakpoint(t);
            let suggested_dt = self.timestep_controller.suggest_timestep_with_breakpoint(
                dt,
                0.0,
                next_breakpoint,
                t,
            );

            let mut t_next = t + suggested_dt;
            if let Some(tbp) = next_breakpoint {
                if t_next >= tbp - breakpoint_tolerance && tbp <= self.stop_time {
                    t_next = tbp;
                }
            }

            if t_next > self.stop_time {
                t_next = self.stop_time;
            }

            let step_dt = t_next - current_time;
            if step_dt <= 0.0 {
                break;
            }

            state.time = t_next;

            let mut mna = MNAMatrix::new_for_circuit(circuit);

            for (element_id, elem) in circuit.elements().iter().enumerate() {
                elem.stamp_transient_for_element(&mut mna.eq, step_dt, &state, element_id);
            }
            mna.eq.add_gmin_shunts();

            match mna.solve_dc() {
                Ok(solution) => {
                    let branch_currents = mna.branch_current_solution(&solution);
                    let sol = mna.node_solution(&solution);
                    let mut next_dt = suggested_dt;
                    if solution_old.norm() > 1e-12 {
                        let error =
                            self.timestep_controller
                                .compute_error(&sol, &solution_old, step_dt);
                        next_dt = self.timestep_controller.suggest_timestep(step_dt, error);
                    }
                    dt = self.timestep_controller.clamp_timestep(next_dt);

                    t = t_next;
                    Self::update_device_state(circuit, &sol, branch_currents, step_dt, &mut state);
                    solution_old = sol;
                }
                Err(e) => {
                    log::warn!("Transient solve failed at t={}: {}", t_next, e);
                    dt = self
                        .timestep_controller
                        .clamp_timestep(dt * self.timestep_controller.shrink_factor);
                    continue;
                }
            }

            time_points.push(t);
            voltages.push(solution_old.clone());

            if time_points.len() > 100000 {
                break;
            }
        }

        Ok(TransientResult {
            time_points,
            voltages,
        })
    }

    fn compute_breakpoints(&self, circuit: &Circuit) -> BreakpointTable {
        let mut bp = BreakpointTable::with_capacity(16);
        for element in circuit.elements() {
            let waveform = element
                .as_any()
                .downcast_ref::<VoltageSource>()
                .and_then(|source| source.waveform.as_ref())
                .or_else(|| {
                    element
                        .as_any()
                        .downcast_ref::<CurrentSource>()
                        .and_then(|source| source.waveform.as_ref())
                });

            if let Some(waveform) = waveform {
                bp.add_breakpoints(&waveform.breakpoints_until(self.stop_time));
            }
        }
        bp.finalize();
        bp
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
        branch_currents: std::collections::HashMap<String, f64>,
        dt: f64,
        state: &mut ElementState,
    ) {
        let previous_scalar_slots = state.scalar_slots.clone();

        state.node_voltages.clear();
        state.branch_currents = branch_currents;
        state.clear_dynamic_device_state();

        for node_idx in 0..circuit.node_count() {
            state
                .node_voltages
                .insert(node_idx, Self::node_voltage(solution, node_idx));
        }

        for (element_id, element) in circuit.elements().iter().enumerate() {
            if let Some(capacitor) = element.as_any().downcast_ref::<Capacitor>() {
                let voltage = Self::node_voltage(solution, capacitor.node_p)
                    - Self::node_voltage(solution, capacitor.node_n);
                state.set_scalar_slot(
                    ElementStateKey::new(element_id, ElementStateSlot::CapacitorVoltage),
                    voltage,
                );
            } else if let Some(inductor) = element.as_any().downcast_ref::<Inductor>() {
                let current = state
                    .branch_currents
                    .get(&inductor.name.to_ascii_lowercase())
                    .copied()
                    .unwrap_or_else(|| {
                        let voltage = Self::node_voltage(solution, inductor.node_p)
                            - Self::node_voltage(solution, inductor.node_n);
                        let previous_current = previous_scalar_slots
                            .get(&ElementStateKey::new(
                                element_id,
                                ElementStateSlot::InductorCurrent,
                            ))
                            .copied()
                            .unwrap_or(0.0);
                        previous_current + dt / inductor.value.max(1e-30) * voltage
                    });
                state.set_scalar_slot(
                    ElementStateKey::new(element_id, ElementStateSlot::InductorCurrent),
                    current,
                );
            } else if let Some(diode) = element.as_any().downcast_ref::<Diode>() {
                let voltage = Self::node_voltage(solution, diode.node_p)
                    - Self::node_voltage(solution, diode.node_n);
                let (current, conductance) = diode.shockley(voltage);
                state.set_diode_state(
                    element_id,
                    DiodeState {
                        voltage,
                        current,
                        conductance,
                    },
                );
            } else if let Some(mosfet) = element.as_any().downcast_ref::<Mosfet>() {
                let vd = Self::node_voltage(solution, mosfet.node_d);
                let vg = Self::node_voltage(solution, mosfet.node_g);
                let vs = Self::node_voltage(solution, mosfet.node_s);
                let vb = Self::node_voltage(solution, mosfet.node_b);
                let vgs = vg - vs;
                let vds = vd - vs;
                let vbs = vb - vs;
                let (ids, gm, gds) = mosfet.ids(vgs, vds, vbs);
                let mosfet_state = MosfetState {
                    vgs,
                    vds,
                    vbs,
                    ids,
                    gm,
                    gds,
                };
                state.set_mosfet_state(element_id, mosfet_state);
            } else if let Some(vdmos) = element.as_any().downcast_ref::<VDMOS>() {
                let vd = Self::node_voltage(solution, vdmos.node_d);
                let vg = Self::node_voltage(solution, vdmos.node_g);
                let vs = Self::node_voltage(solution, vdmos.node_s);
                let vb = Self::node_voltage(solution, vdmos.node_b);
                let vgs = vg - vs;
                let vds = vd - vs;
                let vbs = vb - vs;
                let (ids, gm, gds) = vdmos.compute_ids(vgs, vds, 27.0);
                let mosfet_state = MosfetState {
                    vgs,
                    vds,
                    vbs,
                    ids,
                    gm,
                    gds,
                };
                state.set_mosfet_state(element_id, mosfet_state);
            } else if let Some(bsim3) = element.as_any().downcast_ref::<BSIM3>() {
                let vd = Self::node_voltage(solution, bsim3.node_d);
                let vg = Self::node_voltage(solution, bsim3.node_g);
                let vs = Self::node_voltage(solution, bsim3.node_s);
                let vb = Self::node_voltage(solution, bsim3.node_b);
                let vgs = vg - vs;
                let vds = vd - vs;
                let vbs = vb - vs;
                let vbd = vb - vd;
                let (ids, gm, gds) = bsim3.ids(vgs, vds, vbs, vbd);
                let mosfet_state = MosfetState {
                    vgs,
                    vds,
                    vbs,
                    ids,
                    gm,
                    gds,
                };
                state.set_mosfet_state(element_id, mosfet_state);
            }
        }
    }
}

impl TransientResult {
    pub fn node_voltage(&self, node_idx: usize) -> Vec<(f64, f64)> {
        self.time_points
            .iter()
            .zip(self.voltages.iter())
            .map(|(t, v)| (*t, TransientAnalysis::node_voltage(v, node_idx)))
            .collect()
    }

    pub fn num_nodes(&self) -> usize {
        self.voltages.first().map(|v| v.len()).unwrap_or(0)
    }
}
