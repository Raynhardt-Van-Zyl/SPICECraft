//! Forward transit time that grows with the current and the collector voltage.
//!
//! The forward diffusion charge without base-width modulation is
//! `TF × IF × (1 + XTF × w² × exp(v/(1.44 × VTF)))` with `w = IF/(IF + ITF)`
//! and `v` the forward-positive base-collector voltage. Since
//! `d(IF × w²)/dIF = w² × (3 − 2w)`, both partial derivatives are closed.

/// At VTF = 10 mV, 1.15 V of forward bias reaches this exponent. Continue
/// along the tangent above it, so a tiny VTF cannot overflow the charge.
const MAX_EXPONENT: f64 = 80.0;

/// Checked nominal parameters. They do not depend on temperature. A zero ITF or VTF
/// removes the dependence on the current or on the voltage.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TransitBias {
    pub xtf: f64,
    /// Volts.
    pub vtf: f64,
    /// Amperes.
    pub itf: f64,
}

/// Transport current that the transit time multiplies, in forward-positive
/// amperes, and its slopes in both forward-positive junction voltages.
#[derive(Clone, Copy)]
pub(super) struct StoredCurrent {
    pub value: f64,
    pub be: f64,
    pub bc: f64,
}

impl TransitBias {
    /// Without XTF the transit time is constant.
    pub fn is_constant(self) -> bool {
        self.xtf == 0.0
    }

    /// `current` and `g` belong to a base-emitter junction in forward bias.
    pub(super) fn stored(self, (current, g): (f64, f64), vbc: f64) -> StoredCurrent {
        if self.is_constant() {
            return StoredCurrent {
                value: current,
                be: g,
                bc: 0.0,
            };
        }
        let (growth, slope) = if self.vtf == 0.0 {
            (1.0, 0.0)
        } else {
            let scale = 1.44 * self.vtf;
            let x = vbc / scale;
            let exp = x.min(MAX_EXPONENT).exp();
            (exp * (1.0 + (x - MAX_EXPONENT).max(0.0)), exp / scale)
        };
        let w = if self.itf == 0.0 {
            1.0
        } else {
            (1.0 + self.itf / current).recip()
        };
        let excess = self.xtf * w * w;
        StoredCurrent {
            value: current * (1.0 + excess * growth),
            be: g * (1.0 + excess * (3.0 - 2.0 * w) * growth),
            bc: current * excess * slope,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slopes_match_differences_on_both_sides_of_the_exponent_limit() {
        let bias = TransitBias {
            xtf: 3.0,
            vtf: 0.01,
            itf: 0.02,
        };
        let join = MAX_EXPONENT * 1.44 * bias.vtf;
        // A quadratic current keeps the central difference free of a
        // truncation error in its own slope.
        let current = |u: f64| (u * u, 2.0 * u);
        for v in [-0.05, 0.0, 0.02, 0.6 * join, 1.2 * join, 9.0 * join] {
            for u in [0.03, 0.14, 0.8] {
                let at = |u, v| bias.stored(current(u), v).value;
                let stored = bias.stored(current(u), v);
                let h = 1e-6;
                let be = (at(u + h, v) - at(u - h, v)) / (2.0 * h);
                let bc = (at(u, v + h) - at(u, v - h)) / (2.0 * h);
                for (actual, expected) in [(stored.be, be), (stored.bc, bc)] {
                    assert!(
                        (actual - expected).abs() <= 1e-7 * expected.abs() + 1e-10,
                        "[{u}, {v}]: {actual:e} vs {expected:e}"
                    );
                }
            }
        }
        // Value and slope are continuous at the limit.
        let [below, above] = [-1e-12, 1e-12].map(|d| bias.stored(current(0.1), join + d));
        for (below, above) in [
            (below.value, above.value),
            (below.be, above.be),
            (below.bc, above.bc),
        ] {
            assert!((below / above - 1.0).abs() < 1e-9, "{below:e} {above:e}");
        }
    }

    #[test]
    fn the_exponential_ends_at_an_exponent_of_eighty() {
        // One volt is one unit of the exponent.
        let bias = TransitBias {
            xtf: 1.0,
            vtf: 1.0 / 1.44,
            itf: 0.0,
        };
        let limit = 80f64.exp();
        for (v, growth, slope) in [
            (60.0, 60f64.exp(), 60f64.exp()),
            (79.0, 79f64.exp(), 79f64.exp()),
            (81.0, 2.0 * limit, limit),
            (100.0, 21.0 * limit, limit),
        ] {
            let stored = bias.stored((1.0, 1.0), v);
            for (actual, expected) in [(stored.value, growth), (stored.bc, slope)] {
                assert!((actual / expected - 1.0).abs() < 1e-12, "{v}: {actual:e}");
            }
        }
    }

    #[test]
    fn extreme_values_stay_finite() {
        let bias = TransitBias {
            xtf: 1e3,
            vtf: 1e-6,
            itf: 1.0,
        };
        for vbc in [-5.0, 0.0, 5.0] {
            for forward in [(0.0, 1e-300), (1e-320, 1e-300), (1e6, 1e8)] {
                let stored = bias.stored(forward, vbc);
                assert!([stored.value, stored.be, stored.bc]
                    .into_iter()
                    .all(f64::is_finite));
            }
        }
    }
}
