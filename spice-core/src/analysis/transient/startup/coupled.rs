//! First-step error control for linear networks with multiple storage elements.
use super::{
    Capacitor, Circuit, CurrentSource, DVector, ElementState, Inductor, Resistor, Result,
    SpicError, VoltageSource,
};
use crate::{analysis::TransientAnalysis, solver::IntegrationMethod};
use std::any::Any;

// Additional trial stamps are only safe for known, stateless devices. Verify
// concrete types since a custom element can expose a different inner model.
pub(in crate::analysis::transient) fn eligible(circuit: &Circuit) -> bool {
    let mut count = 0;
    for element in circuit.elements() {
        let device = element.as_ref() as &dyn Any;
        let value = if let Some(c) = device.downcast_ref::<Capacitor>() {
            c.value
        } else if let Some(l) = device.downcast_ref::<Inductor>() {
            l.value
        } else if device
            .downcast_ref::<VoltageSource>()
            .is_some_and(|v| v.waveform.is_none())
            || device
                .downcast_ref::<CurrentSource>()
                .is_some_and(|i| i.waveform.is_none())
            || device
                .downcast_ref::<Resistor>()
                .is_some_and(Resistor::valid_temperature_model)
        {
            continue;
        } else {
            return false;
        };
        if value <= 0. || !value.is_finite() {
            return false;
        }
        count += 1;
    }
    count >= 2
}

/// Compare the Euler startup trial to two private half steps, both Euler.
/// Neither half step contributes to the accepted clock, history or outputs.
pub(in crate::analysis::transient) fn needs_retry(
    circuit: &Circuit,
    initial: &ElementState,
    full: &ElementState,
    full_voltages: &DVector<f64>,
    reltol: f64,
) -> bool {
    // An optional half-step stamp may overflow even when the actual full
    // step solved and passed the equation checks. Preserve that valid trial.
    estimate(circuit, initial, full, full_voltages, reltol).unwrap_or_else(|error| {
        log::debug!("Skipping unavailable passive startup estimate: {error}");
        false
    })
}

fn estimate(
    circuit: &Circuit,
    initial: &ElementState,
    full: &ElementState,
    full_voltages: &DVector<f64>,
    reltol: f64,
) -> Result<bool> {
    let h = full.time * 0.5;
    let mut fine = initial.clone();
    fine.integration.method = IntegrationMethod::BackwardEuler;
    fine.time = h;
    let middle = TransientAnalysis::solve_step(circuit, h, &mut fine, false)?;
    TransientAnalysis::update_device_state(circuit, &middle, h, &mut fine, false)?;
    fine.time = full.time;
    let refined = TransientAnalysis::solve_step(circuit, h, &mut fine, false)?;

    // Compare changes in (sqrt(C) * Vc, sqrt(L) * Il). The components
    // share units and an unrelated, already charged device cannot mask
    // a large relative error in the changing part of the circuit.
    let mut difference = 0_f64;
    let mut scale = 0_f64;
    for element in circuit.elements() {
        let device = element.as_ref() as &dyn Any;
        let (weight, old, a, b) = if let Some(c) = device.downcast_ref::<Capacitor>() {
            let drop = |v| {
                TransientAnalysis::node_voltage(v, c.node_p)
                    - TransientAnalysis::node_voltage(v, c.node_n)
            };
            let old = initial.node_voltages[&c.node_p] - initial.node_voltages[&c.node_n];
            (c.value.sqrt(), old, drop(full_voltages), drop(&refined))
        } else if let Some(l) = device.downcast_ref::<Inductor>() {
            let name = l.name.to_ascii_lowercase();
            let current = |s: &ElementState| {
                s.branch_currents.get(&name).copied().ok_or_else(|| {
                    SpicError::Analysis(format!("missing startup current for {}", l.name))
                })
            };
            (
                l.value.sqrt(),
                current(initial)?,
                current(full)?,
                current(&fine)?,
            )
        } else {
            continue;
        };
        let excursion = (a - old).abs().max((b - old).abs());
        if excursion <= 64. * f64::EPSILON * old.abs() {
            continue;
        }
        difference = difference.hypot(weight * (a - b));
        scale = scale.hypot(weight * excursion);
    }
    if !difference.is_finite() || !scale.is_finite() {
        return Err(SpicError::Analysis(
            "non-finite passive startup error estimate".into(),
        ));
    }
    // The leading Euler error is proportional to h². Two half steps
    // contribute half that error, leaving half in the observed difference.
    Ok(difference > (0.5 * reltol) * scale)
}
