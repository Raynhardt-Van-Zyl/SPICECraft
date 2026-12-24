//! Constant terminal resistances of a bipolar transistor.
//!
//! A diode solves its one hidden junction voltage on its own, inside a
//! bracket that always holds the root. A transistor has two coupled junctions
//! with a charge each and three terminal currents, and no such bracket. Its
//! intrinsic terminals are therefore unknowns of the circuit equations. They
//! share the junction limiting and the continuation methods with all other
//! devices, and every analysis sees the charges behind the resistances. As
//! with the private anode of a diode, no result lists these nodes.
use crate::stamping::{ComplexEquationSystem, EquationSystem};
use num_complex::Complex64;

/// Below this value in ohms the rounding of a voltage times the conductance
/// reaches the size of the currents, while 1 A drops less than 1 µV.
const NEGLIGIBLE: f64 = 1e-6;

/// RC, RB and RE in ohms, in the terminal order of the transistor. Zero
/// joins the intrinsic terminal to the public one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SeriesResistance(pub [f64; 3]);

impl SeriesResistance {
    /// Take a negligible resistance as zero.
    pub fn new(ohms: [f64; 3]) -> Self {
        Self(ohms.map(|r| if r < NEGLIGIBLE { 0.0 } else { r }))
    }

    pub fn is_zero(self) -> bool {
        self.0 == [0.0; 3]
    }

    pub fn resistive(self) -> [bool; 3] {
        self.0.map(|r| r != 0.0)
    }

    pub fn stamp(self, eq: &mut EquationSystem, terminals: [usize; 3], nodes: [usize; 3]) {
        for ((terminal, node), r) in terminals.into_iter().zip(nodes).zip(self.0) {
            if r != 0.0 {
                eq.stamp_norton(terminal, node, r.recip(), 0.0);
            }
        }
    }

    pub fn stamp_ac(
        self,
        eq: &mut ComplexEquationSystem,
        terminals: [usize; 3],
        nodes: [usize; 3],
    ) {
        for ((terminal, node), r) in terminals.into_iter().zip(nodes).zip(self.0) {
            if r != 0.0 {
                eq.stamp_admittance(terminal, node, Complex64::new(r.recip(), 0.0));
            }
        }
    }

    /// Replace each terminal that has a resistance by a new unknown. An
    /// element stamped on its own has no reserved nodes.
    pub fn split(self, terminals: [usize; 3], mut unknown: impl FnMut() -> usize) -> [usize; 3] {
        let mut nodes = terminals;
        for (node, r) in nodes.iter_mut().zip(self.0) {
            if r != 0.0 {
                *node = unknown() + 1;
            }
        }
        nodes
    }
}
