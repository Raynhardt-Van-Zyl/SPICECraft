use spice_core::{
    analysis::{ACAnalysis, TransientAnalysis, TransientStartup},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const POLARITIES: [(&str, f64); 2] = [("NMOS", 1.), ("PMOS", -1.)];
// Per device, bottom and sidewall contributions are (6, 11) pF for
// the drain and (14, 19) pF for the source. The multiplier applies to both.
const GEOMETRY: &str = "AD=300p AS=700p PD=110u PS=190u M=1.5";
const MODEL: &str = "LEVEL=1 CJ=20m CJSW=100n PB=0.8 FC=0.5";

fn check_ac(options: &str, (bd, cd_pf): (f64, f64), (bs, cs_pf): (f64, f64)) {
    for (kind, sign) in POLARITIES {
        let circuit = parse_netlist(&format!(
            "Vg g 0 {}\nVb b 0 DC 0 AC 1\nVd d 0 DC {} AC 3\nVs s 0 {}\n\
             M1 d g s b ch {GEOMETRY}\n.MODEL ch {kind}({MODEL} VTO={sign} {options})",
            2. * sign,
            -sign * bd,
            -sign * bs
        ))
        .unwrap();
        // The physical AC voltages are Vbd=-2 V and Vbs=+1 V. With
        // real drives only junction storage contributes imaginary current.
        let qd = -2. * 1.5 * cd_pf * 1e-12;
        let qs = 1.5 * cs_pf * 1e-12;
        let points = ACAnalysis::new(1e6, 1e6, 1).run(&circuit).unwrap();
        for (branch, expected) in [("vd", qd), ("vs", qs), ("vb", -qd - qs)] {
            let actual = points[0].branch_currents[branch].im / points[0].omega;
            assert!(
                (actual - expected).abs() < 1e-18,
                "{kind} {options} Vbd={bd} Vbs={bs}: {branch} {actual} vs {expected} C"
            );
        }
    }
}

#[test]
fn explicit_terminal_capacitance_replaces_only_its_bottom_area_term() {
    for (options, drain, source) in [
        ("", 17., 33.),
        ("CBD=9p", 20., 33.),
        ("CBS=0", 17., 19.),
        ("CBD=0 CBS=5p", 11., 24.),
        ("CBD=0 CBS=0", 11., 19.),
    ] {
        check_ac(options, (0., drain), (0., source));
    }
    // A nonzero override takes the bottom grading coefficient. A zero
    // override leaves the graded perimeter intact.
    check_ac(
        "CBD=9p CBS=0 MJ=0 MJSW=.5",
        (-2.4, 9. + 11. * 0.5),
        (0.8, 19. * 1.5 * 2_f64.sqrt()),
    );
}

#[test]
fn bottom_and_sidewall_grade_independently_on_each_physical_pin() {
    // At -2.4 V the scale is 4^(-m). At +0.8 V the tangent from
    // the 0.4 V knee gives 2^m * (1 + m). Swap the channel direction
    // without exchanging the areas or perimeters.
    let forward = 1.5 * 2_f64.sqrt();
    for (options, low, high) in [
        ("", (0.5, 0.5), (forward, forward)),
        ("MJ=0", (1., 0.5), (1., forward)),
        ("MJ=0 MJSW=.5", (1., 0.5), (1., forward)),
        ("MJ=.5 MJSW=0", (0.5, 1.), (forward, 1.)),
        ("MJ=1 MJSW=.5", (0.25, 0.5), (4., forward)),
        ("MJ=.5 MJSW=1", (0.5, 0.25), (forward, 4.)),
    ] {
        let drain = |(bottom, wall)| 6. * bottom + 11. * wall;
        let source = |(bottom, wall)| 14. * bottom + 19. * wall;
        check_ac(options, (-2.4, drain(low)), (0.8, source(high)));
        check_ac(options, (0.8, drain(high)), (-2.4, source(low)));
    }
}

// Primitive of the square-root junction law divided by C(0), including
// the quadratic charge from the linear capacitance extension at 0.4 V.
fn graded_charge(u: f64) -> f64 {
    let v = u.min(0.4);
    let excess = u - v;
    1.6 * (1. - (1. - v / 0.8).sqrt()) + 2_f64.sqrt() * excess * (1. + 0.625 * excess)
}

#[test]
fn uic_keeps_combined_bottom_and_sidewall_charge_through_bias_reversal() {
    // With the channel off and the bulk grounded, every coulomb drawn
    // by a terminal current source changes its combined junction charge.
    for (kind, sign) in POLARITIES {
        for (options, graded_wall) in [("MJ=0 MJSW=.5", true), ("MJ=.5 MJSW=0", false)] {
            let circuit = parse_netlist(&format!(
                "Id d 0 {}\nIs s 0 {}\nM1 d 0 s 0 ch {GEOMETRY}\n\
                 .MODEL ch {kind}({MODEL} VTO={} {options})\n.IC V(d)={} V(s)={}",
                sign * 42.5e-6,
                -sign * 79.2e-6,
                sign * 2.5,
                sign * 0.25,
                -sign * 0.6
            ))
            .unwrap();
            for method in [
                IntegrationMethod::BackwardEuler,
                IntegrationMethod::Trapezoidal,
                IntegrationMethod::Gear,
            ] {
                let mut analysis = TransientAnalysis::new(1e-6, 37e-9).with_method(method);
                analysis.timestep_controller.min_timestep = 37e-9;
                let trace = analysis
                    .run_window_with_startup(
                        &circuit,
                        0.,
                        Some(37e-9),
                        TransientStartup::UseInitialConditions,
                    )
                    .unwrap();
                assert_eq!(trace.time_points.last(), Some(&1e-6));
                for (pin, bottom, wall, initial, current) in [
                    ("d", 6., 11., -0.25, 42.5e-6),
                    ("s", 14., 19., 0.6, -79.2e-6),
                ] {
                    let (fixed, graded) = if graded_wall {
                        (bottom, wall)
                    } else {
                        (wall, bottom)
                    };
                    let charge = |u| 1.5e-12 * (fixed * u + graded * graded_charge(u));
                    let node = circuit.get_node_index(pin).unwrap();
                    for (time, voltage) in trace.node_voltage(node) {
                        let actual = charge(-sign * voltage);
                        let expected = charge(initial) + current * time;
                        // Allow the 1 pS shunt to each terminal.
                        assert!(
                            (actual - expected).abs() < 5e-18,
                            "{kind} {options} {method:?} {pin} at {time} s: {actual} vs {expected} C"
                        );
                    }
                }
            }
        }
    }
}
