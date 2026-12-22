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
            && self.rs.is_finite()
            && self.rs >= 0.
            && self.n > 0.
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

#[cfg(test)]
mod tests {
    use super::Diode;

    fn relative(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance * expected.abs(),
            "{actual:e} != {expected:e}"
        );
    }

    #[test]
    fn matching_includes_reverse_leakage_and_the_low_current_limit() {
        let mut d = Diode::new("DZ", 1, 0);
        d.bv = Some(5.1);
        d.is = 1e-6;
        for nbv in [0.75, 1., 1.5] {
            d.nbv = Some(nbv);
            let b = d.breakdown(d.junction_parameters()).unwrap();
            // Check the original current balance in amperes independently
            // of the Newton iteration in dimensionless log coordinates.
            let i = d.shockley(-5.1).0;
            relative(-i + d.is * (b.knee / d.vt - 1.), d.ibv, 1e-13);
            relative(d.shockley(-5.1).1, -i / (nbv * d.vt), 1e-14);
        }
        d.ibv = 1e-12;
        let b = d.breakdown(d.junction_parameters()).unwrap();
        assert_eq!(b.knee, 5.1);
        relative(
            d.shockley(-5.1 - b.scale).0,
            -d.is * std::f64::consts::E,
            2e-14,
        );
    }

    #[test]
    fn series_resistance_derivatives_follow_the_terminal_curve() {
        let mut d = Diode::new("DZ", 1, 0);
        d.bv = Some(5.1);
        d.tt = 2e-8;
        // Independently measured at a terminal bias of −5.1 V with
        // ngspice 44.2. The thermal voltage constants differ slightly.
        for (rs, second, third) in [
            (0., -1.49478186671, 57.7918678097),
            (10., -0.521976773445, 5.11097602329),
            (100., -0.0439500538569, -0.487247836362),
        ] {
            d.rs = rs;
            let v = -5.1;
            let (d2, d3) = d.current_derivatives(v);
            relative(d2, second, 3e-6);
            relative(d3, third, 3e-6);
            // Centered differences on the terminal conductance also
            // exercise the Rs solve at neighboring junction voltages.
            let h = 1e-4;
            let g = |i: f64| d.shockley(v + i * h).1;
            let diff = (g(-2.) - 8. * g(-1.) + 8. * g(1.) - g(2.)) / (12. * h);
            let curvature =
                (-g(-2.) + 16. * g(-1.) - 30. * g(0.) + 16. * g(1.) - g(2.)) / (12. * h * h);
            relative(d2, diff, 1e-9);
            relative(d3, curvature, 5e-7);
            let [(i2, i3), (q2, q3)] = d.storage_derivatives(v).unwrap();
            let (gj, cj) = d.small_signal_junction(v);
            relative(i2, -gj / d.vt, 1e-13);
            relative(i3, gj / d.vt.powi(2), 1e-13);
            relative(cj, d.tt * gj, 1e-13);
            relative(q2, d.tt * i2, 1e-13);
            relative(q3, d.tt * i3, 1e-13);
        }
    }

    #[test]
    fn extreme_reverse_drives_and_overflowing_current_ratios() {
        let mut d = Diode::new("DZ", 1, 0);
        d.is = 1e-312;
        d.bv = Some(30.);
        relative(d.shockley(-30.).0, -d.ibv, 1e-12);
        d.rs = 17.;
        let (vj, current, g) = d.junction_solution(-1e6);
        assert!(vj < -30. && current < 0. && g > 0.);
        relative(vj + d.rs * current, -1e6, 1e-12);
    }

    #[test]
    fn reverse_emission_defaults_to_n_and_leaves_forward_bias_unchanged() {
        let mut d = Diode::new("DZ", 1, 0);
        d.n = 1.5;
        for v in [-1., -0.01, 0., 0.4, 0.95] {
            d.bv = None;
            let expected = d.shockley(v);
            d.bv = Some(5.1);
            assert_eq!(d.shockley(v), expected);
        }
        let (i, g) = d.shockley(-5.1);
        relative(g, -i / (d.n * d.vt), 1e-14);
    }
}
