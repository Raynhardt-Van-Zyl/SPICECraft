//! Reverse avalanche branch of a standalone diode. All voltages in the
//! coefficient calculation are positive magnitudes. Terminal current remains
//! positive from anode to cathode, including when the pins are reversed.

use super::Diode;

#[derive(Clone, Copy)]
pub(super) struct Breakdown {
    pub knee: f64,
    pub scale: f64,
}

impl Diode {
    /// Match the specified current at BV using the SPICE knee correction.
    /// Let y = (BV - knee) / (NBV * VT). The positive root satisfies
    /// expm1(y) - NBV*y = IBV/IS - BV/VT. The thermal voltage and
    /// saturation current here already include the trial temperature.
    pub(super) fn breakdown(&self, (is, nvt): (f64, f64)) -> Option<Breakdown> {
        let bv = self.bv?;
        let vt = nvt / self.n;
        let nbv = self.nbv.unwrap_or(self.n);
        let scale = nbv * vt;
        if !(bv.is_finite()
            && bv > 0.
            && is.is_finite()
            && is > 0.
            && self.ibv.is_finite()
            && self.ibv > 0.
            && vt.is_finite()
            && vt > 0.
            && scale.is_finite()
            && scale > 0.)
        {
            return None;
        }
        let ratio = self.ibv / is;
        let bias = bv / vt;
        let y = if self.ibv <= is * bias {
            // The requested current lies below the SPICE matching range.
            // Keep the onset at BV, including the leakage at the knee.
            0.
        } else if ratio > 1e300 {
            // The additive terms are negligible for ordinary BV even when
            // IBV/IS cannot be represented by a floating point quotient.
            self.ibv.ln() - is.ln()
        } else {
            let excess = ratio - bias;
            // Start on the convex, increasing side, above a positive root
            // for any admissible knee. Reject an overlapping forward region.
            let mut y = ratio.ln_1p();
            let mut converged = false;
            for _ in 0..64 {
                let derivative = y.exp() - nbv;
                if derivative <= 0. {
                    return None;
                }
                let delta = (y.exp_m1() - nbv.mul_add(y, excess)) / derivative;
                y -= delta;
                if delta.abs() <= 8. * f64::EPSILON * y.abs().max(1.) {
                    converged = true;
                    break;
                }
            }
            if !converged {
                return None;
            }
            y
        };
        let knee = bv - scale * y;
        (knee.is_finite() && knee > 3. * nvt && knee <= bv).then_some(Breakdown { knee, scale })
    }

    /// Voltage scale with sign for successive derivatives of I(Vj).
    pub(super) fn signed_scale(&self, vj: f64) -> f64 {
        let parameters = self.junction_parameters();
        self.breakdown(parameters)
            .filter(|b| vj < -b.knee)
            .map_or(parameters.1, |b| -b.scale)
    }
}

impl Breakdown {
    /// With negative drive, monotone junction charge and current imply
    /// |Iav| ≤ |drive| / (Rs * factor), where factor includes TT in transient.
    /// Invert that bound to start on the steep side of the reverse knee.
    pub(super) fn lower_bound(self, drive: f64, rs: f64, is: f64, factor: f64) -> f64 {
        let log_ratio = (-drive).ln() - rs.ln() - is.ln() - factor.ln();
        drive.max(-self.knee - self.scale * log_ratio.max(0.))
    }
}
