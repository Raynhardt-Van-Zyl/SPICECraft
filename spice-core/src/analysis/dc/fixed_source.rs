//! Reuse the linear equations of a single-axis independent-source sweep.
use super::{
    Circuit, CurrentSource, DVector, DcTarget, ElementState, MNAMatrix, NewtonRaphson, Resistor,
    Result, StateRecorder, VoltageSource,
};
use crate::solver::mna::{EquationSystem, FixedDc};
use std::any::Any;

pub(super) enum Drive {
    Voltage {
        element: usize,
        branch: usize,
    },
    Current {
        sources: Vec<usize>,
        nodes: EquationSystem,
    },
}

pub(super) fn prepare(
    circuit: &Circuit,
    target: DcTarget,
    newton: &NewtonRaphson,
) -> Option<(MNAMatrix, Drive)> {
    let DcTarget::Source(element) = target else {
        return None;
    };
    // Linear bias normally converges by solving the same equations twice.
    // Leave exceptional iteration limits, invalid tolerances and the special
    // empty-node result to the ordinary operating point path.
    let nodes = circuit.node_count().saturating_sub(1);
    if nodes == 0 || newton.max_iterations < 2 || !newton.vntol.is_finite() || newton.vntol <= 0. {
        return None;
    }

    let source = circuit.elements()[element].as_ref();
    let sweep_current = (source as &dyn Any).is::<CurrentSource>();
    let mut sources = Vec::new();
    for (index, item) in circuit.elements().iter().enumerate() {
        // Custom devices can report a built-in element type or expose an
        // inner device through as_any(). Check the concrete object itself.
        let device = item.as_ref() as &dyn Any;
        let (p, n) = if let Some(i) = device.downcast_ref::<CurrentSource>() {
            if sweep_current {
                sources.push(index);
            }
            (i.node_p, i.node_n)
        } else if let Some(v) = device.downcast_ref::<VoltageSource>() {
            (v.node_p, v.node_n)
        } else {
            let r = device.downcast_ref::<Resistor>()?;
            (r.node_p, r.node_n)
        };
        if p > nodes || n > nodes {
            return None;
        }
    }

    let matrix = MNAMatrix::stamp_operating_point(circuit, &ElementState::new());
    let drive = if sweep_current {
        Drive::Current {
            sources,
            nodes: EquationSystem::new(nodes),
        }
    } else {
        Drive::Voltage {
            element,
            branch: matrix.eq.branch_current_index(source.get_name())?,
        }
    };
    Some((matrix, drive))
}

impl Drive {
    fn apply(&mut self, system: &mut FixedDc<'_>, trial: &Circuit) {
        match self {
            // Only this source contributes to its branch equation. Match
            // add_rhs on a fresh row even when the trial is negative zero.
            Self::Voltage { element, branch } => {
                system.rhs_mut()[*branch] = 0.0 + trial.elements()[*element].get_value();
            }
            Self::Current { sources, nodes } => {
                // Replay every current injection in stamp order. Updating by
                // a delta can lose offsets or mask an intermediate overflow.
                nodes.rhs.fill(0.);
                for &index in sources.iter() {
                    trial.elements()[index].stamp_dc(nodes);
                }
                system.rhs_mut()[..nodes.num_nodes].copy_from_slice(nodes.rhs.as_slice());
            }
        }
    }

    /// Multiple drives may use a different floating-point evaluation order
    /// inside the sparse backend. Keep this opt-in and preserve the scalar
    /// path for recordings, where a callback may fail before the next trial.
    #[cfg(feature = "experimental-dc-batch")]
    pub(super) fn solve_many(
        &mut self,
        system: &mut FixedDc<'_>,
        circuit: &mut Circuit,
        target: DcTarget,
        values: &[f64],
        output: &mut Vec<DVector<f64>>,
    ) -> Result<()> {
        for chunk in values.chunks(8) {
            let mut rhs = Vec::with_capacity(chunk.len());
            target.for_each(circuit, chunk, |trial| {
                self.apply(system, trial);
                rhs.push(system.matrix().eq.rhs.clone());
                Ok(())
            })?;
            for solution in system.solve_batch(rhs)? {
                output.push(system.matrix().node_solution(&solution));
            }
        }
        Ok(())
    }

    pub(super) fn solve(
        &mut self,
        system: &mut FixedDc<'_>,
        trial: &Circuit,
        record: Option<&mut StateRecorder<'_>>,
    ) -> Result<DVector<f64>> {
        self.apply(system, trial);
        let solution = system.solve()?;
        if let Some(record) = record {
            let mut state = ElementState::new();
            state.branch_currents = system.matrix().branch_current_solution(&solution);
            record(&state)?;
        }
        Ok(system.matrix().node_solution(&solution))
    }
}
