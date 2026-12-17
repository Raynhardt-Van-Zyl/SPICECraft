//! Level 1 bulk junctions on the physical source and drain diffusions.
//! Channel reversal has no effect on their geometry or polarity.
use super::{junction, Mosfet, MosfetModel, VT};

#[derive(Clone, Copy)]
pub(crate) struct BodyDiode {
    pub(crate) pin: usize,
    saturation: f64,
    vt: f64,
    polarity: f64,
}

impl MosfetModel {
    pub(super) fn bandgap(t: f64) -> f64 {
        1.16 - 7.02e-4 * t * t / (t + 1108.0)
    }

    // MOS1 uses area density only when both diffusions have an area.
    // An incomplete pair selects the same absolute current on both pins.
    fn use_density(&self) -> bool {
        self.js > 0.0 && self.drain_area > 0.0 && self.source_area > 0.0
    }

    fn saturation_currents(&self) -> Option<([f64; 2], f64)> {
        let nominal = if self.use_density() {
            [self.js * self.source_area, self.js * self.drain_area]
        } else if self.is != 0.0 {
            [self.is; 2]
        } else {
            return None;
        };
        let t = self.temperature_c + 273.15;
        let vt = VT * (t / 300.15);
        let log_scale = if self.temperature_c == self.tnom {
            0.0
        } else {
            let t0 = self.tnom + 273.15;
            Self::bandgap(t0) / (VT * (t0 / 300.15)) - Self::bandgap(t) / vt
        };
        let currents = nominal.map(|value| {
            let parallel = value * self.multiplier;
            // Avoid overflowing or underflowing the temperature factor
            // when the final scaled saturation current is representable.
            if log_scale.abs() > 700.0 {
                (parallel.ln() + log_scale).exp()
            } else {
                parallel * log_scale.exp()
            }
        });
        Some((currents, vt))
    }

    pub(super) fn valid_body_currents(&self) -> bool {
        [self.is, self.js, self.drain_area, self.source_area]
            .into_iter()
            .all(|value| value.is_finite() && value >= 0.0)
            && self.saturation_currents().is_none_or(|(currents, vt)| {
                vt.is_finite()
                    && vt > 0.0
                    && currents
                        .into_iter()
                        .all(|value| value.is_finite() && value > 0.0 && (value / vt).is_finite())
            })
    }
}

impl Mosfet {
    /// Ordered BS, BD like the depletion branches. With neither IS nor
    /// an applicable JS, existing channel-only devices have no body current.
    pub(crate) fn body_diodes(&self) -> Option<[BodyDiode; 2]> {
        let ([source, drain], vt) = self.model.saturation_currents()?;
        Some(
            [(self.node_s, source), (self.node_d, drain)].map(|(pin, saturation)| BodyDiode {
                pin,
                saturation,
                vt,
                polarity: self.model.polarity_sign(),
            }),
        )
    }
}

impl BodyDiode {
    pub(crate) fn limit(self, raw: f64, old: f64) -> f64 {
        self.polarity
            * junction::limit_forward(
                self.polarity * raw,
                self.polarity * old,
                self.saturation,
                self.vt,
            )
    }

    /// Current flowing from bulk to the physical terminal and its slope
    /// with respect to V(bulk,pin). Both polarities have positive slope.
    pub(crate) fn current_and_slope(self, voltage: f64) -> (f64, f64) {
        let (current, slope) =
            junction::current_and_slope(self.polarity * voltage, self.saturation, self.vt);
        (self.polarity * current, slope)
    }

    pub(crate) fn derivatives(self, voltage: f64) -> Option<(f64, f64)> {
        let (_, slope) = self.current_and_slope(voltage);
        let second = slope / self.vt;
        let third = second / self.vt;
        (second.is_finite() && third.is_finite()).then_some((self.polarity * second, third))
    }
}
