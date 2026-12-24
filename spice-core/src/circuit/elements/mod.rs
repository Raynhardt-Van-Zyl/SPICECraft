mod controlled_sources;
mod core;
mod magnetic;
mod passive;
mod semiconductor;
mod sources;
mod state;
mod transmission;
mod waveform;

pub use controlled_sources::{CCCS, CCVS, VCCS, VCVS};
pub use core::{Element, ElementCapabilities, ElementType, IS, N, VT};
pub use magnetic::{MagneticCoreModel, MutualInductor, NonlinearMagneticCore};
pub use passive::{Capacitor, Inductor, Resistor};
pub(crate) use semiconductor::{
    junction_capacitors, BaseCharge, Bipolar, GummelPoon, JunctionBranch,
};
pub use semiconductor::{
    BJTModel, BJTPolarity, BSIM3Model, BSIM3Params, Diode, JFETModel, JFETPolarity, Mosfet,
    MosfetModel, MosfetPolarity, VDMOSModel, BJT, BSIM3, FNOM, JFET, VDMOS,
};
pub use sources::{BehavioralCurrentSource, BehavioralVoltageSource, CurrentSource, VoltageSource};
pub(crate) use state::CapacitorKey;
pub use state::{
    BJTState, DiodeState, ElementState, ElementStateKey, ElementStateSlot, MosfetState,
};
pub use transmission::{LosslessTransmissionLine, LossyTransmissionLine};
pub use waveform::SourceWaveform;

use crate::expression::affine::needs_newton;

/// Device models whose transient conductance must be updated
/// during the same nonlinear iteration as their operating-point stamp.
pub(crate) fn uses_nonlinear_bias(element: &dyn Element) -> bool {
    let device = element.as_any();
    device.is::<Diode>()
        || device.is::<Mosfet>()
        || device.is::<JFET>()
        || Bipolar::of(element).is_some()
        || device.is::<super::CurrentControlledSwitch>()
        || device.is::<super::VoltageControlledSwitch>()
        || device.is::<super::HystereticSwitch>()
        || device
            .downcast_ref::<BehavioralVoltageSource>()
            .is_some_and(|b| needs_newton(&b.expression, &b.params))
        || device
            .downcast_ref::<BehavioralCurrentSource>()
            .is_some_and(|b| needs_newton(&b.expression, &b.params))
}
