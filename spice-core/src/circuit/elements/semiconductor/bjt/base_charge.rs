//! Gummel–Poon corrections to the transport model: high-level injection
//! through the knee currents, and base leakage with its own emission slope.
use super::{Bipolar, EarlyEffect, JunctionParameters, SeriesResistance, TransitBias, BJT};

/// A transistor with knee currents, base leakage, series resistances or a
/// transit time that depends on the bias. The public BJT keeps the plain
/// transport model and its evaluation order.
pub(crate) struct GummelPoon {
    pub(super) bjt: BJT,
    // Absent if only the other fields extend the plain model.
    base: Option<BaseCharge>,
    transit: TransitBias,
    series: SeriesResistance,
}

/// Nominal parameters in amperes. A zero knee current means no knee.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BaseCharge {
    pub ikf: f64,
    pub ikr: f64,
    pub ise: f64,
    pub ne: f64,
    pub isc: f64,
    pub nc: f64,
}

/// Reciprocal knee currents in the normalized minority charge q2.
#[derive(Clone, Copy, Default)]
pub(super) struct Knee {
    forward: f64,
    reverse: f64,
}

/// Reciprocal base charge 1/qb and its slopes in physical Vbe and Vbc.
#[derive(Clone, Copy)]
pub(super) struct Modulation {
    pub factor: f64,
    pub be: f64,
    pub bc: f64,
}

impl Default for Modulation {
    fn default() -> Self {
        Self {
            factor: 1.0,
            be: 0.0,
            bc: 0.0,
        }
    }
}

impl GummelPoon {
    pub fn new(
        bjt: BJT,
        mut base: BaseCharge,
        transit: TransitBias,
        series: SeriesResistance,
    ) -> Self {
        // An emission coefficient has no effect without its leakage. Keep a
        // placeholder in the card from reaching the exponentials.
        for (leakage, emission) in [(base.ise, &mut base.ne), (base.isc, &mut base.nc)] {
            if leakage == 0.0 {
                *emission = 1.0;
            }
        }
        Self {
            bjt,
            base: (!base.is_plain()).then_some(base),
            transit,
            series,
        }
    }
}

impl<'a> From<&'a GummelPoon> for Bipolar<'a> {
    fn from(q: &'a GummelPoon) -> Self {
        Self {
            device: &q.bjt,
            base: q.base.as_ref(),
            transit: q.transit,
            series: q.series,
        }
    }
}

impl BaseCharge {
    pub fn is_plain(&self) -> bool {
        [self.ikf, self.ikr, self.ise, self.isc] == [0.0; 4]
    }

    pub(super) fn knee(&self) -> Knee {
        let reciprocal = |i: f64| if i == 0.0 { 0.0 } else { i.recip() };
        Knee {
            forward: reciprocal(self.ikf),
            reverse: reciprocal(self.ikr),
        }
    }

    /// Saturation current and N·VT of the BE and BC leakage. The SPICE law
    /// scales each by the Nth root of the IS factor and divides by the
    /// temperature factor of the betas.
    pub(super) fn leakage(&self, junctions: &JunctionParameters) -> [(f64, f64); 2] {
        [(self.ise, self.ne), (self.isc, self.nc)].map(|(nominal, n)| {
            let scale = (junctions.is_exponent / n).exp() / junctions.beta_scale;
            (nominal * scale, n * junctions.vt)
        })
    }

    pub(super) fn valid(&self, junctions: &JunctionParameters) -> bool {
        let knee = self.knee();
        // Reverse bias takes each junction current down to −IS. The root
        // for qb must stay real there.
        let cutoff = junctions.is * (knee.forward + knee.reverse);
        [self.ikf, self.ikr, self.ise, self.isc]
            .into_iter()
            .all(|i| i.is_finite() && i >= 0.0)
            && [self.ne, self.nc]
                .into_iter()
                .all(|n| n.is_finite() && n > 0.0)
            && cutoff < 0.25
            && self
                .leakage(junctions)
                .into_iter()
                .all(|(is, nvt)| is.is_finite() && nvt.is_finite() && nvt > 0.0)
    }
}

impl Knee {
    /// With q1 = 1/D and q2 = If/IKF + Ir/IKR, the base charge is
    /// qb = q1 (1 + √(1 + 4 q2))/2. Without a knee this is D itself.
    /// Each junction supplies its normalized current and slope.
    pub fn modulation(
        self,
        early: EarlyEffect,
        [vbe, vbc]: [f64; 2],
        polarity: f64,
        forward: (f64, f64),
        reverse: impl FnOnce() -> (f64, f64),
    ) -> Modulation {
        let width = early.factor(vbe, vbc);
        if self.forward == 0.0 && self.reverse == 0.0 {
            return Modulation {
                factor: width,
                be: early.be,
                bc: early.bc,
            };
        }
        let reverse = reverse();
        let q2 = forward.0.mul_add(self.forward, reverse.0 * self.reverse);
        let root = q2.mul_add(4.0, 1.0).sqrt();
        let injection = 2.0 / (1.0 + root);
        // Every q2 slope passes through d(2/(1 + s))/dq2 = −4/(s (1 + s)²).
        let slope = |g: f64, knee: f64| -injection * injection / root * (polarity * g * knee);
        Modulation {
            factor: width * injection,
            be: early
                .be
                .mul_add(injection, width * slope(forward.1, self.forward)),
            bc: early
                .bc
                .mul_add(injection, width * slope(reverse.1, self.reverse)),
        }
    }
}
