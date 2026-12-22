use super::{CurrentControlledSwitch, VoltageControlledSwitch};
use crate::circuit::elements::{Element, ElementState, ElementType};
use crate::circuit::Circuit;
use crate::stamping::{ComplexEquationSystem, EquationSystem};
use crate::{Result, SpicError};
use std::any::Any;

/// A voltage- or current-controlled switch with a hold band.
///
/// It closes above `threshold + half_width` and opens below
/// `threshold - half_width`. Between them, both limits included, it keeps
/// its state. Each analysis tracks that state in [`ElementState`], so a
/// circuit can be reused or shared without carrying one run into another.
pub struct HystereticSwitch {
    contact: Contact,
    limits: [f64; 2],
    initially_on: bool,
}

enum Contact {
    Voltage(VoltageControlledSwitch),
    Current(CurrentControlledSwitch),
}

impl HystereticSwitch {
    /// Add a hold band of `half_width` volts on each side of the threshold.
    /// `initially_on` selects the state if an analysis starts inside it.
    pub fn voltage(
        switch: VoltageControlledSwitch,
        half_width: f64,
        initially_on: bool,
    ) -> Result<Self> {
        let limits = band(&switch.name, switch.threshold, half_width)?;
        Ok(Self {
            contact: Contact::Voltage(switch),
            limits,
            initially_on,
        })
    }

    /// Add a hold band of `half_width` amperes on each side of the threshold.
    /// `initially_on` selects the state if an analysis starts inside it.
    pub fn current(
        switch: CurrentControlledSwitch,
        half_width: f64,
        initially_on: bool,
    ) -> Result<Self> {
        let limits = band(&switch.name, switch.threshold, half_width)?;
        Ok(Self {
            contact: Contact::Current(switch),
            limits,
            initially_on,
        })
    }

    /// State of element `id` in this bias, or the initial state if the
    /// analysis has not settled it yet.
    pub fn is_on(&self, state: &ElementState, id: usize) -> bool {
        state
            .switch_latches
            .get(&id)
            .copied()
            .unwrap_or(self.initially_on)
    }

    /// The state that the control in `bias` selects, starting from `on`.
    pub(crate) fn next(&self, bias: &ElementState, on: bool) -> bool {
        let control = match &self.contact {
            Contact::Voltage(s) => s.control_voltage(bias),
            Contact::Current(s) => s.sense_current(Some(bias)),
        };
        let [low, high] = self.limits;
        control > high || (on && control >= low)
    }

    /// The sense source of a current-controlled switch.
    pub(crate) fn sense_source(&self) -> Option<&str> {
        match &self.contact {
            Contact::Voltage(_) => None,
            Contact::Current(s) => Some(&s.voltage_source_name),
        }
    }

    fn pins_and_resistance(&self, on: bool) -> (usize, usize, f64) {
        let (p, n, on_resistance, off_resistance) = match &self.contact {
            Contact::Voltage(s) => (s.node_p, s.node_n, s.on_resistance, s.off_resistance),
            Contact::Current(s) => (s.node_p, s.node_n, s.on_resistance, s.off_resistance),
        };
        let resistance = if on { on_resistance } else { off_resistance };
        (p, n, resistance.max(1e-12))
    }

    fn stamp(&self, eq: &mut EquationSystem, on: bool) {
        let (p, n, resistance) = self.pins_and_resistance(on);
        VoltageControlledSwitch::stamp_real_conductance(eq, p, n, resistance);
    }

    fn stamp_complex(&self, eq: &mut ComplexEquationSystem, on: bool) {
        let (p, n, resistance) = self.pins_and_resistance(on);
        VoltageControlledSwitch::stamp_complex_conductance(eq, p, n, resistance);
    }
}

fn band(name: &str, threshold: f64, half_width: f64) -> Result<[f64; 2]> {
    // Decimal thresholds rarely add up exactly. A control written as the
    // same decimal limit must hold, so widen the band by a few roundings.
    let margin = 4. * f64::EPSILON * (threshold.abs() + half_width);
    let limits = [
        threshold - half_width - margin,
        threshold + half_width + margin,
    ];
    if half_width >= 0. && limits.iter().all(|v| v.is_finite()) {
        return Ok(limits);
    }
    Err(SpicError::Circuit(format!(
        "switch '{name}' requires a finite threshold band with a nonnegative half-width"
    )))
}

impl Element for HystereticSwitch {
    fn element_type(&self) -> ElementType {
        match self.contact {
            Contact::Voltage(_) => ElementType::VoltageControlledSwitch,
            Contact::Current(_) => ElementType::CurrentControlledSwitch,
        }
    }

    fn get_nodes(&self) -> Vec<usize> {
        match &self.contact {
            Contact::Voltage(s) => s.get_nodes(),
            Contact::Current(s) => s.get_nodes(),
        }
    }

    fn get_name(&self) -> &str {
        match &self.contact {
            Contact::Voltage(s) => &s.name,
            Contact::Current(s) => &s.name,
        }
    }

    fn stamp_dc(&self, eq: &mut EquationSystem) {
        self.stamp(eq, self.initially_on);
    }

    fn stamp_ac(&self, eq: &mut ComplexEquationSystem, _omega: f64) {
        self.stamp_complex(eq, self.initially_on);
    }

    fn stamp_operating_point(&self, eq: &mut EquationSystem, state: &ElementState, id: usize) {
        self.stamp(eq, self.is_on(state, id));
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut ComplexEquationSystem,
        _: f64,
        state: &ElementState,
        id: usize,
    ) {
        self.stamp_complex(eq, self.is_on(state, id));
    }

    fn stamp_transient(&self, eq: &mut EquationSystem, _dt: f64, _: &ElementState) {
        self.stamp(eq, self.initially_on);
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut EquationSystem,
        _dt: f64,
        state: &ElementState,
        id: usize,
    ) {
        self.stamp(eq, self.is_on(state, id));
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The hysteretic switches of one circuit with their element identities.
pub(crate) struct Latches<'a>(Vec<(usize, &'a HystereticSwitch)>);

impl<'a> Latches<'a> {
    pub(crate) fn of(circuit: &'a Circuit) -> Self {
        let elements = circuit.elements().iter().enumerate();
        Self(
            elements
                .filter_map(|(id, e)| Some((id, e.as_any().downcast_ref()?)))
                .collect(),
        )
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// States held during the last solve.
    pub(crate) fn held(&self, bias: &ElementState) -> Vec<bool> {
        self.0.iter().map(|(id, s)| s.is_on(bias, *id)).collect()
    }

    /// States selected by the controls of a converged bias.
    pub(crate) fn next(&self, bias: &ElementState) -> Vec<bool> {
        self.select(bias, &self.held(bias))
    }

    /// States selected by the controls of `bias`, starting from `states`.
    pub(crate) fn select(&self, bias: &ElementState, states: &[bool]) -> Vec<bool> {
        self.0
            .iter()
            .zip(states)
            .map(|((_, s), &on)| s.next(bias, on))
            .collect()
    }

    pub(crate) fn crossed(&self, bias: &ElementState) -> bool {
        !self.is_empty() && self.held(bias) != self.next(bias)
    }

    pub(crate) fn set(&self, bias: &mut ElementState, states: &[bool]) {
        bias.switch_latches = self
            .0
            .iter()
            .map(|(id, _)| *id)
            .zip(states.iter().copied())
            .collect();
    }
}
