use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, DCSweepAnalysis, ParamSweepAnalysis},
    circuit::elements::VT,
    parser::parse_netlist,
};
use std::f64::consts::LN_2;

const POLARITIES: [(&str, f64); 2] = [("NJF", 1.), ("PJF", -1.)];
const GMIN: f64 = 1e-12;
const NVT: f64 = 1.25 * VT;
const TINY_IS: f64 = f64::MIN_POSITIVE / 262144.; // 2^-1040 A

#[track_caller]
fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-14 + 1e-8 * expected.abs(),
        "{actual:e} vs {expected:e}"
    );
}

// Each tuple contains the forward-positive bias, current and conductance.
// VTO keeps the channel off so the three voltage sources measure only
// the physical junction currents and the simulator's 1 pS node shunts.
fn check_clamped(is: f64, (gd, id, yd): (f64, f64, f64), (gs, isrc, ys): (f64, f64, f64)) {
    for (kind, sign) in POLARITIES {
        let vg = sign * 0.15;
        let vd = vg - sign * gd;
        let vs = vg - sign * gs;
        let circuit = parse_netlist(&format!(
            "Vg g 0 DC {vg} AC 2\nVd d 0 DC {vd} AC 3\nVs s 0 DC {vs} AC 0.5\n\
             J1 d g s dev\n.MODEL dev {kind}(IS={is:e} N=1.25 VTO=40)"
        ))
        .unwrap();
        let (_, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
        let ac = ACAnalysis::new(1e3, 1e3, 1).run(&circuit).unwrap();
        // The AC junction voltages are -1 V on GD and +1.5 V on GS.
        for (branch, voltage, drive, current, response) in [
            ("vd", vd, 3., id, -yd),
            ("vs", vs, 0.5, isrc, 1.5 * ys),
            ("vg", vg, 2., -id - isrc, yd - 1.5 * ys),
        ] {
            close(
                state.branch_currents[branch] + GMIN * voltage,
                sign * current,
            );
            close(ac[0].branch_currents[branch].re + GMIN * drive, response);
            close(ac[0].branch_currents[branch].im, 0.);
        }
    }
}

#[test]
fn both_gate_currents_and_slopes_remain_finite_past_exponential_overflow() {
    // The two forward exponential terms are exactly 2^-10 and 2^-13 A.
    // The first pair exceeds 80 NVT and the second pair exceeds 710 NVT,
    // where computing exp(V/NVT) in isolation would overflow.
    for (is, power) in [(2_f64.powi(-140), 130.), (TINY_IS, 1030.)] {
        let high = (power * LN_2 * NVT, 1. / 1024. - is, 1. / (1024. * NVT));
        let low = (
            (power - 3.) * LN_2 * NVT,
            1. / 8192. - is,
            1. / (8192. * NVT),
        );
        check_clamped(is, high, low);
        check_clamped(is, low, high);
    }
}

#[test]
fn reverse_cubic_and_its_slope_still_join_the_exponential_at_minus_three_nvt() {
    let is = 1e-6;
    let e = (-3_f64).exp();
    let join = (-3. * NVT, is * (e - 1.), is * e / NVT);
    // Doubling reverse voltage reduces I+IS by 2³ and dI/dV by 2⁴.
    let reverse = (-6. * NVT, is * (e / 8. - 1.), is * e / (16. * NVT));
    check_clamped(is, join, reverse);
    check_clamped(is, reverse, join);
}

#[test]
fn current_driven_gate_and_diffusions_rebias_across_temperature() {
    for (kind, sign) in POLARITIES {
        let mut circuit = parse_netlist(&format!(
            "Ig 0 g {}\nId d 0 {}\nIs s 0 {}\nJ1 0 g 0 dev\nJ2 d 0 s dev\n\
             .MODEL dev {kind}(VTO=40 IS=1e-48 TNOM=20 N=1.4 XTI=2.1 EG=0.85)",
            sign * 1e-3,
            sign * 2e-3,
            sign * 100e-6
        ))
        .unwrap();
        let sweep = ParamSweepAnalysis::new()
            .sweep_temperatures(&mut circuit, &[20., -40., 100., 20.])
            .unwrap();
        let nominal = 1.4 * VT * (293.15 / 300.15);
        for (&temp, row) in sweep.step_values.iter().zip(&sweep.node_voltages) {
            let nvt = 1.4 * VT * ((temp + 273.15) / 300.15);
            let is = 1e-48 * (nvt / nominal).powf(2.1) * (0.85 / nominal - 0.85 / nvt).exp();
            // The gate drive is shared by two parallel junctions. Each
            // independently driven terminal of J2 sees just one junction.
            for (pin, direction, drive, saturation) in [
                ("g", sign, 1e-3, 2. * is),
                ("d", -sign, 2e-3, is),
                ("s", -sign, 100e-6, is),
            ] {
                let u = direction * row[circuit.get_node_index(pin).unwrap() - 1];
                assert!(u > 80. * nvt, "{kind} {pin} at {temp} °C: {u} V");
                close(u, nvt * ((drive - GMIN * u) / saturation).ln_1p());
            }
        }
    }
}

#[test]
fn large_reverse_to_forward_drive_step_converges_above_seven_hundred_nvt() {
    for (kind, sign) in POLARITIES {
        let mut circuit = parse_netlist(&format!(
            "V1 rail 0 0\nR1 rail g 1k\nJ1 0 g 0 dev\n\
             .MODEL dev {kind}(IS={TINY_IS:e} N=1.25 VTO=40)"
        ))
        .unwrap();
        let gate = circuit.get_node_index("g").unwrap() - 1;
        let sweep = DCSweepAnalysis::new()
            .sweep_1d(&mut circuit, "V1", -7. * sign, 40. * sign, 2)
            .unwrap();
        close(sign * sweep.node_voltages[0][gate], -7. / (1. + 1e3 * GMIN));
        let u = sign * sweep.node_voltages[1][gate];
        assert!(u > 710. * NVT && u < 40., "{kind} {u} V");
        let current = (40. - u) / 1e3 - GMIN * u;
        // The current/IS ratio cannot be represented. Subtract logs instead.
        close(
            u,
            NVT * ((current + 2. * TINY_IS).ln() - (2. * TINY_IS).ln()),
        );
    }
}
