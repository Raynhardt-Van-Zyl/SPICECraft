use super::*;
use crate::stamping::{ComplexEquationSystem, EquationSystem};
use num_complex::Complex64;
use std::any::Any;

pub struct JFET {
    pub name: String,
    pub node_d: usize,
    pub node_g: usize,
    pub node_s: usize,
    pub model: JFETModel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JFETPolarity {
    NChannel,
    PChannel,
}

#[derive(Debug, Clone)]
pub struct JFETModel {
    pub polarity: JFETPolarity,
    pub is: f64,
    pub beta: f64,
    pub lambda: f64,
    /// Pinch-off voltage in channel coordinates. A depletion device uses
    /// a negative value for either channel polarity.
    pub vto: f64,
    /// External series resistances and junction capacitances are reserved
    /// for future models. Use zero for the quasi-static level-1 channel.
    pub rd: f64,
    pub rs: f64,
    pub cgd: f64,
    pub cgs: f64,
    pub pb: f64,
}

impl Default for JFETModel {
    fn default() -> Self {
        Self {
            polarity: JFETPolarity::NChannel,
            is: 1e-14,
            beta: 1e-4,
            lambda: 0.0,
            vto: -2.0,
            rd: 0.0,
            rs: 0.0,
            cgd: 0.0,
            cgs: 0.0,
            pb: 1.0,
        }
    }
}

impl JFET {
    pub fn new(name: impl Into<String>, node_d: usize, node_g: usize, node_s: usize) -> Self {
        Self {
            name: name.into(),
            node_d,
            node_g,
            node_s,
            model: JFETModel::default(),
        }
    }

    fn polarity(&self) -> f64 {
        match self.model.polarity {
            JFETPolarity::NChannel => 1.0,
            JFETPolarity::PChannel => -1.0,
        }
    }

    /// Intrinsic drain-to-source channel current and its partial derivatives
    /// with respect to Vgs and Vds, excluding the gate junctions.
    pub fn ids(&self, vgs: f64, vds: f64) -> (f64, f64, f64) {
        let polarity = self.polarity();
        let drain = polarity * vds;
        // The injecting terminal is the local source. Reverse operation uses
        // Vgd for gate drive, so dId/dVds also includes the local gm.
        let overdrive = polarity * vgs - drain.min(0.0) - self.model.vto;
        if overdrive <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let x = drain.abs();
        let h = x.min(overdrive);
        let modulation = 1.0 + self.model.lambda * x;
        // In the ohmic region I0 = β x (2u − x). Both current and slope
        // meet the saturation law β u² at x = u.
        let base = self.model.beta * h * (2.0 * overdrive - h);
        let gm = 2.0 * self.model.beta * h * modulation;
        let gds = 2.0 * self.model.beta * (overdrive - h) * modulation + self.model.lambda * base;
        let current = polarity * base * modulation;
        if drain < 0.0 {
            (-current, -gm, gds + gm)
        } else {
            (current, gm, gds)
        }
    }

    fn gate_junction(&self, voltage: f64) -> (f64, f64) {
        // Positive current flows from the gate into an N channel. Mirror
        // both voltage and current for a P channel, preserving conductance.
        let sign = self.polarity();
        // A first trial under current drive may span megavolts. Evaluate
        // both the slope and the tangent intercept at the same limited
        // voltage so Newton can return to the junction's forward region.
        let voltage = sign * (sign * voltage).min(80.0 * VT);
        let exponent = sign * voltage / VT;
        let current = sign * self.model.is * exponent.exp_m1();
        let conductance = self.model.is * exponent.exp() / VT;
        (current - conductance * voltage, conductance)
    }

    fn branches(&self, state: Option<&ElementState>) -> [Branch; 3] {
        let voltage = |node| {
            if node == 0 {
                return 0.0;
            }
            state
                .and_then(|state| state.node_voltages.get(&node))
                .copied()
                .unwrap_or(0.0)
        };
        let [d, g, s] = [self.node_d, self.node_g, self.node_s].map(voltage);
        let (vgs, vgd, vds) = (g - s, g - d, d - s);
        let (ids, gm, gds) = self.ids(vgs, vds);
        let (gs_offset, ggs) = self.gate_junction(vgs);
        let (gd_offset, ggd) = self.gate_junction(vgd);
        [
            Branch {
                from: self.node_d,
                to: self.node_s,
                derivative: [gds, gm, -(gds + gm)],
                offset: ids - gds * vds - gm * vgs,
            },
            Branch {
                from: self.node_g,
                to: self.node_s,
                derivative: [0.0, ggs, -ggs],
                offset: gs_offset,
            },
            Branch {
                from: self.node_g,
                to: self.node_d,
                derivative: [-ggd, ggd, 0.0],
                offset: gd_offset,
            },
        ]
    }

    fn linearize(
        &self,
        state: Option<&ElementState>,
        mut row: impl FnMut(usize, [(usize, f64); 3], f64),
    ) {
        for branch in self.branches(state) {
            let [gd, gg, gs] = branch.derivative;
            for (node, sign) in [(branch.from, 1.0), (branch.to, -1.0)] {
                if node != 0 {
                    let gains = [
                        (self.node_d, sign * gd),
                        (self.node_g, sign * gg),
                        (self.node_s, sign * gs),
                    ];
                    row(node - 1, gains, -sign * branch.offset);
                }
            }
        }
    }

    fn stamp_real(&self, eq: &mut EquationSystem, state: Option<&ElementState>) {
        self.linearize(state, |row, gains, rhs| {
            for (node, gain) in gains {
                if node != 0 && gain != 0.0 {
                    eq.add_matrix(row, node - 1, gain);
                }
            }
            eq.add_rhs(row, rhs);
        });
    }

    fn stamp_small_signal(&self, eq: &mut ComplexEquationSystem, state: Option<&ElementState>) {
        self.linearize(state, |row, gains, _| {
            for (node, gain) in gains {
                if node != 0 && gain != 0.0 {
                    eq.add_matrix(row, node - 1, Complex64::new(gain, 0.0));
                }
            }
        });
    }
}

/// A terminal current linearized as dI/dV · [Vd, Vg, Vs] + offset.
struct Branch {
    from: usize,
    to: usize,
    derivative: [f64; 3],
    offset: f64,
}

impl Element for JFET {
    fn element_type(&self) -> ElementType {
        ElementType::JFET
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_d, self.node_g, self.node_s]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut EquationSystem) {
        self.stamp_real(eq, None);
    }

    fn stamp_operating_point(&self, eq: &mut EquationSystem, state: &ElementState, _: usize) {
        self.stamp_real(eq, Some(state));
    }

    fn stamp_ac(&self, eq: &mut ComplexEquationSystem, _: f64) {
        self.stamp_small_signal(eq, None);
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut ComplexEquationSystem,
        _: f64,
        state: &ElementState,
        _: usize,
    ) {
        self.stamp_small_signal(eq, Some(state));
    }

    fn stamp_transient(&self, eq: &mut EquationSystem, _: f64, state: &ElementState) {
        self.stamp_real(eq, Some(state));
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
