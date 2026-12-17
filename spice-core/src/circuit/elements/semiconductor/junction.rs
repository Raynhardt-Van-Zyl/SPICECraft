//! Forward-positive p-n junction equations shared by diodes, BJTs and MOSFETs.

/// Evaluate the current and its derivative at the same physical voltage.
/// At low temperatures the unscaled exponential may overflow even though
/// the product with the saturation current is well within range.
pub(super) fn current_and_slope(voltage: f64, is: f64, nvt: f64) -> (f64, f64) {
    if is == 0.0 {
        return (0.0, 0.0);
    }
    let x = voltage / nvt;
    if x > 700.0 {
        let forward = (is.ln() + x).exp();
        (forward - is, forward / nvt)
    } else {
        (is * x.exp_m1(), is * x.exp() / nvt)
    }
}

// The intrinsic conductance at the SPICE critical voltage is 1/√2 S.
// Work in logarithms so even a subnormal IS has a finite threshold.
fn critical(is: f64, nvt: f64) -> f64 {
    nvt * (nvt.ln() - is.ln() - 0.5 * std::f64::consts::LN_2)
}

/// Start at the conventional 0.7 V or below it if that would already
/// overwhelm the rest of the circuit on the very first stamp.
pub(super) fn initial_bias(is: f64, nvt: f64) -> f64 {
    critical(is, nvt).clamp(0.0, 0.7)
}

/// Allow a direct step to the critical voltage. Beyond it use the
/// voltage implied by the tangent prediction for forward current.
/// The accepted physical voltage has no fixed upper bound.
pub(super) fn limit_forward(raw: f64, old: f64, is: f64, nvt: f64) -> f64 {
    let old = old.max(0.0);
    let step = raw - old;
    if step <= 2.0 * nvt || is == 0.0 {
        return raw;
    }
    let critical = critical(is, nvt);
    if raw <= critical {
        return raw;
    }
    let ratio = step / nvt;
    let increment = if ratio.is_finite() {
        ratio.ln_1p()
    } else {
        step.ln() - nvt.ln()
    };
    (old + nvt * increment).max(critical)
}
