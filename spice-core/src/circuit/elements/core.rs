use std::any::Any;

use super::state::ElementState;

/// Thermal voltage in volts at the default model temperature of 27 °C.
pub const VT: f64 = crate::constants::KB * 300.15 / crate::constants::Q;
pub const IS: f64 = 1e-14;
pub const N: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ElementType {
    Resistor,
    Capacitor,
    Inductor,
    VoltageSource,
    CurrentSource,
    BehavioralVoltageSource,
    BehavioralCurrentSource,
    Diode,
    Mosfet,
    VDMOS,
    BJT,
    JFET,
    BSIM3,
    MutualInductor,
    VCVS,
    VCCS,
    CCVS,
    CCCS,
    LosslessTransmissionLine,
    LossyTransmissionLine,
    VoltageControlledSwitch,
    CurrentControlledSwitch,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ElementCapabilities {
    pub requires_branch_current: bool,
    pub uses_dynamic_state: bool,
    pub provides_waveform: bool,
    pub supports_scalar_value_mutation: bool,
    pub supports_temperature: bool,
}

impl ElementCapabilities {
    pub fn from_element_type(element_type: ElementType) -> Self {
        match element_type {
            ElementType::Inductor
            | ElementType::VoltageSource
            | ElementType::VCVS
            | ElementType::CCVS
            | ElementType::LosslessTransmissionLine
            | ElementType::LossyTransmissionLine
            | ElementType::MutualInductor => Self {
                requires_branch_current: true,
                uses_dynamic_state: matches!(
                    element_type,
                    ElementType::Inductor
                        | ElementType::LosslessTransmissionLine
                        | ElementType::LossyTransmissionLine
                        | ElementType::MutualInductor
                ),
                supports_scalar_value_mutation: true,
                ..Self::default()
            },
            ElementType::Capacitor
            | ElementType::Diode
            | ElementType::Mosfet
            | ElementType::VDMOS
            | ElementType::BJT
            | ElementType::JFET
            | ElementType::BSIM3
            | ElementType::VoltageControlledSwitch
            | ElementType::CurrentControlledSwitch => Self {
                uses_dynamic_state: true,
                supports_scalar_value_mutation: matches!(
                    element_type,
                    ElementType::Capacitor
                        | ElementType::VoltageControlledSwitch
                        | ElementType::CurrentControlledSwitch
                ),
                supports_temperature: matches!(
                    element_type,
                    ElementType::Diode | ElementType::BJT | ElementType::Mosfet | ElementType::JFET
                ),
                ..Self::default()
            },
            ElementType::CurrentSource
            | ElementType::BehavioralVoltageSource
            | ElementType::BehavioralCurrentSource => Self {
                provides_waveform: true,
                supports_scalar_value_mutation: matches!(element_type, ElementType::CurrentSource),
                ..Self::default()
            },
            ElementType::Resistor | ElementType::VCCS | ElementType::CCCS => Self {
                supports_scalar_value_mutation: true,
                supports_temperature: matches!(element_type, ElementType::Resistor),
                ..Self::default()
            },
        }
    }
}

pub trait Element: Any {
    fn element_type(&self) -> ElementType;
    fn get_nodes(&self) -> Vec<usize>;
    fn get_name(&self) -> &str;

    fn capabilities(&self) -> ElementCapabilities {
        ElementCapabilities::from_element_type(self.element_type())
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem);

    fn stamp_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        state: &ElementState,
        element_id: usize,
    ) {
        let _ = (state, element_id);
        self.stamp_dc(eq);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64);

    fn stamp_ac_operating_point(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        omega: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let _ = (state, element_id);
        self.stamp_ac(eq, omega);
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    );

    /// Linearize a nonlinear device at the current Newton iterate. Device
    /// storage must use the last accepted state throughout the trial step.
    fn stamp_transient_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        _dt: f64,
        _accepted: &ElementState,
        bias: &ElementState,
        element_id: usize,
    ) -> crate::Result<()> {
        self.stamp_operating_point(eq, bias, element_id);
        Ok(())
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let _ = element_id;
        self.stamp_transient(eq, dt, state);
    }

    fn as_any(&self) -> &dyn Any;

    fn get_value(&self) -> f64 {
        0.0
    }

    fn set_value(&mut self, _value: f64) {}

    /// Operating temperature in degrees Celsius.
    fn get_temperature(&self) -> f64 {
        27.0
    }

    fn set_temperature(&mut self, _temp: f64) {}
}
