//! Base-width modulation in the low-injection model. Use the reciprocal
//! normalized base charge directly, including where it passes through zero.
use super::{JunctionParameters, BJT};

/// Signed slopes with respect to physical Vbe and Vbc.
#[derive(Clone, Copy, Default)]
pub(super) struct EarlyEffect {
    pub be: f64,
    pub bc: f64,
}

impl EarlyEffect {
    pub fn factor(self, vbe: f64, vbc: f64) -> f64 {
        self.be.mul_add(vbe, self.bc.mul_add(vbc, 1.0))
    }

    /// Forward diffusion follows base-width modulation only while forward
    /// biased. Reverse diffusion does not use this factor.
    pub fn forward(self, normalized_vbe: f64) -> Self {
        if normalized_vbe > 0.0 {
            self
        } else {
            Self::default()
        }
    }
}

/// Raw derivatives with respect to a junction's own voltage x and the
/// opposite junction voltage y. The mixed terms are d²/dxdy and d³/dx²dy.
#[derive(Clone, Copy, Default)]
pub(crate) struct BjtDerivatives {
    pub pure: (f64, f64),
    pub mixed: (f64, f64),
}

impl BjtDerivatives {
    // For I(x) D(x,y) with affine D, all terms involving D'' vanish.
    fn transport(g: f64, inverse_vt: f64, factor: f64, dx: f64, dy: f64) -> Self {
        let second = g * inverse_vt;
        let third = second * inverse_vt;
        Self {
            pure: (
                factor * second + 2.0 * dx * g,
                factor * third + 3.0 * dx * second,
            ),
            mixed: (dy * g, dy * second),
        }
    }

    fn storage(self, time: f64, depletion: (f64, f64)) -> Self {
        Self {
            pure: (
                time.mul_add(self.pure.0, depletion.0),
                time.mul_add(self.pure.1, depletion.1),
            ),
            mixed: (time * self.mixed.0, time * self.mixed.1),
        }
    }
}

impl BJT {
    pub(super) fn early(&self) -> EarlyEffect {
        let sign = self.polarity_factor();
        let slope = |v: f64| if v == 0.0 { 0.0 } else { -sign / v };
        EarlyEffect {
            be: slope(self.model.var),
            bc: slope(self.model.vaf),
        }
    }

    /// Forward/reverse transport and the two base currents. The base
    /// recombination currents are independent of the Early voltages.
    pub(crate) fn current_derivatives(&self, vbe: f64, vbc: f64) -> [BjtDerivatives; 4] {
        let sign = self.polarity_factor();
        let JunctionParameters { vt, is, bf, br, .. } = self.model.junction_parameters();
        let d = self.early();
        let factor = d.factor(vbe, vbc);
        let conductance = |v, scale| Self::junction_terms(sign * v, scale, vt).1;
        [
            BjtDerivatives::transport(conductance(vbe, is), sign / vt, factor, d.be, d.bc),
            BjtDerivatives::transport(conductance(vbc, is), sign / vt, factor, d.bc, d.be),
            BjtDerivatives::transport(conductance(vbe, is / bf), sign / vt, 1., 0., 0.),
            BjtDerivatives::transport(conductance(vbc, is / br), sign / vt, 1., 0., 0.),
        ]
    }

    /// The nodes are the intrinsic collector, base and emitter. Terminals
    /// joined outside a series resistance do not share a junction voltage.
    pub(crate) fn charge_derivatives(
        &self,
        [node_c, node_b, node_e]: [usize; 3],
        vbe: f64,
        vbc: f64,
    ) -> [Option<BjtDerivatives>; 2] {
        let sign = self.polarity_factor();
        let JunctionParameters { vt, is, .. } = self.model.junction_parameters();
        let [be, bc] = self.model.depletion_capacitances(sign);
        let d = self.early();
        // A zero-bias expansion cannot choose a side of the transit charge
        // law when the Early factor varies with an independent voltage.
        let modulated = if node_c == node_e {
            d.be + d.bc != 0.0
        } else {
            d.be != 0.0 || (d.bc != 0.0 && node_b != node_c)
        };
        // Bias residuals can put a nominal zero on either side of the
        // boundary. Use the same DC voltage tolerance as FET distortion.
        let at_boundary =
            self.model.tf != 0.0 && node_b != node_e && modulated && vbe.abs() <= 1e-6;
        let forward = if at_boundary {
            None
        } else {
            be.derivatives(vbe).map(|depletion| {
                let d = d.forward(sign * vbe);
                let g = Self::junction_terms(sign * vbe, is, vt).1;
                BjtDerivatives::transport(g, sign / vt, d.factor(vbe, vbc), d.be, d.bc)
                    .storage(self.model.tf, depletion)
            })
        };
        let reverse = bc.derivatives(vbc).map(|depletion| {
            let g = Self::junction_terms(sign * vbc, is, vt).1;
            BjtDerivatives::transport(g, sign / vt, 1.0, 0.0, 0.0).storage(self.model.tr, depletion)
        });
        [forward, reverse]
    }
}
