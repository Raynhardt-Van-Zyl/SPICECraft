mod bjt;
mod bsim3;
mod depletion;
mod diode;
mod jfet;
mod junction;
mod mosfet;
mod vdmos;

pub use bjt::{BJTModel, BJTPolarity, BJT};
pub(crate) use bjt::{BaseCharge, Bipolar, GummelPoon, SeriesResistance, TransitBias};
pub use bsim3::{BSIM3Model, BSIM3Params, BSIM3, FNOM};
pub(crate) use depletion::JunctionBranch;
pub use diode::Diode;
pub use jfet::{JFETModel, JFETPolarity, JFET};
pub use mosfet::{Mosfet, MosfetModel, MosfetPolarity};
pub use vdmos::{VDMOSModel, VDMOS};

use super::*;

/// The same physical branches drive UIC constraints, source breakpoints
/// and the charge history committed after a successful transient trial.
/// A transistor with series resistances needs its intrinsic nodes.
pub(crate) fn junction_capacitors(
    element: &dyn Element,
    id: usize,
    intrinsic: Option<[usize; 3]>,
) -> impl Iterator<Item = JunctionBranch> {
    let device = element.as_any();
    let branches = if let Some(q) = Bipolar::of(element) {
        Some(q.junction_capacitors(id, intrinsic.unwrap_or_else(|| q.nodes())))
    } else {
        device
            .downcast_ref::<JFET>()
            .map(|j| j.junction_capacitors(id))
    };
    let mos_storage = device
        .downcast_ref::<Mosfet>()
        .map(|m| m.storage_branches(id));
    branches
        .into_iter()
        .flatten()
        .chain(mos_storage.into_iter().flatten())
        .filter(JunctionBranch::active)
}
