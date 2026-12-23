use spice_core::{analysis::TransientAnalysis, circuit::Circuit, parser::parse_netlist};

#[test]
fn grid_aligned_corners_do_not_corrupt_trapezoidal_current_history() {
    // The independent marker cannot affect the capacitor. Previously the
    // rounded interval at 5 ns set the next dt just below 8 ps, leaving
    // a 1.16e-23 s step at 8 ns and a 4.13 µV error on the next sample.
    let circuit =
        parse_netlist("I1 0 out 1m\nC1 out 0 10p\nVmark mark 0 PWL(0 0 5n 0 8n 0)\n").unwrap();
    let trace = TransientAnalysis::new(10e-9, 8e-12).run(&circuit).unwrap();
    let out = circuit.get_node_index("out").unwrap();
    for (time, voltage) in trace.node_voltage(out) {
        // V = I t / C. The 1 pS node shunt accounts for up to 0.5 nV.
        assert!(
            (voltage - 1e8 * time).abs() < 1e-9,
            "at {time:e} s: {voltage}"
        );
    }
    // The step after each corner is split in two, which keeps the grid.
    assert_eq!(trace.time_points.len(), 1253);
    assert_eq!(trace.time_points[625], 5e-9);
    assert_eq!(trace.time_points[1001], 8e-9);
    assert_eq!(trace.time_points[1252], 10e-9);
}

#[test]
fn a_genuinely_clipped_interval_can_still_land_on_the_stop_grid() {
    // The last step to 5.002 ns is 2 ps. Repeating this rounded difference
    // 1000 times falls hundreds of ulps short of the requested stop.
    let circuit = parse_netlist("Vmark mark 0 PWL(0 0 5.002n 0)\n").unwrap();
    let mut analysis = TransientAnalysis::new(7.002e-9, 8e-12);
    analysis.timestep_controller.grow_factor = 1.;
    let trace = analysis.run(&circuit).unwrap();
    assert_eq!(trace.time_points[626], 5.002e-9);
    assert_eq!(trace.time_points.len(), 1627);
    assert_eq!(trace.time_points[1626], 7.002e-9);
}

#[test]
fn separate_knots_and_short_pulse_edges_survive_endpoint_alignment() {
    let edge = 7.002e-9_f64;
    let next = edge.next_up();
    let width = 1e-22;
    let circuit = parse_netlist(&format!(
        "Vmark mark 0 PWL(0 0 5.002n 0 {edge:e} 0 {next:e} 1)\n\
         Vsrc pulse 0 PULSE(0 1 {edge:e} 0 0 {width:e} 10n)\n"
    ))
    .unwrap();
    let mut analysis = TransientAnalysis::new(7.01e-9, 8e-12);
    analysis.timestep_controller.grow_factor = 1.;
    let trace = analysis.run(&circuit).unwrap();
    let marker = circuit.get_node_index("mark").unwrap() - 1;
    let pulse = circuit.get_node_index("pulse").unwrap() - 1;
    for (time, mark, high) in [(edge, 0., 1.), (next, 1., 1.), (edge + width, 1., 0.)] {
        let index = trace.time_points.iter().position(|&t| t == time).unwrap();
        assert_eq!(trace.voltages[index][marker], mark);
        assert_eq!(trace.voltages[index][pulse], high);
    }
}

#[test]
fn roundoff_alignment_cannot_extend_a_hard_step_limit() {
    let stop = 8e-9 + 1e-22;
    let step = 8e-12;
    let trace = TransientAnalysis::new(stop, step)
        .run_window(&Circuit::new("off grid"), 0., Some(step))
        .unwrap();
    assert_eq!(trace.time_points.len(), 1002);
    assert_eq!(trace.time_points.last(), Some(&stop));
    for pair in trace.time_points.windows(2) {
        assert!(pair[1] - pair[0] <= step + f64::EPSILON * stop);
    }
}
