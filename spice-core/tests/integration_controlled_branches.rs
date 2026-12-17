use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, TransientAnalysis},
    circuit::Circuit,
    parser::parse_netlist,
    SpicError,
};

fn node(circuit: &Circuit, name: &str) -> usize {
    circuit.get_node_index(name).unwrap() - 1
}

fn transient() -> TransientAnalysis {
    let mut analysis = TransientAnalysis::new(2., 1.);
    analysis.timestep_controller.min_timestep = 1.;
    analysis.timestep_controller.max_timestep = 1.;
    analysis
}

#[test]
fn unknown_branches_are_errors_in_all_three_analyses() {
    for name in ["Fbad", "Hbad"] {
        for control in ["Vmissing", "Hmissing", "R1", "I1", "G1"] {
            let deck = format!(
                "V1 input 0 DC 2 AC 1\nI1 0 input 1m\nR1 input 0 1k\n\
                 G1 out 0 input 0 1m\nRload out 0 1k\n{name} out 0 {control} 2\n"
            );
            let circuit = parse_netlist(&deck).unwrap();
            for result in [
                DCAnalysis::new().run(&circuit).map(|_| ()),
                ACAnalysis::new(1e3, 1e3, 1).run(&circuit).map(|_| ()),
                transient().run(&circuit).map(|_| ()),
            ] {
                let Err(SpicError::Analysis(message)) = result else {
                    panic!("expected a missing branch diagnostic for {name} reading {control}, got {result:?}");
                };
                let message = message.to_ascii_lowercase();
                assert!(
                    message.contains(&name.to_ascii_lowercase())
                        && message.contains(&control.to_ascii_lowercase())
                        && message.contains("branch"),
                    "{message}"
                );
            }
        }
    }
}

#[test]
fn a_voltage_output_branch_can_control_f_and_h_in_either_order() {
    let driver = "Hgain output ref Vdrive 1k\n";
    let copies = "Fcopy copy ref hGain 2\nHcopy mirror ref HGAIN 3k\n";
    for controls in [format!("{copies}{driver}"), format!("{driver}{copies}")] {
        let circuit = parse_netlist(&format!(
            "Vref ref 0 DC 1 AC 0.25\n{controls}\n\
             Vdrive drive ref DC 2 AC 1 90 PWL(0 0 1 4 2 -2)\n\
             Rin drive ref 1k\nRmain output ref 1k\nRf copy ref 1k\nRh mirror ref 1k\n"
        ))
        .unwrap();
        let reference = node(&circuit, "ref");
        let dc = DCAnalysis::new().run(&circuit).unwrap();
        let ac = ACAnalysis::new(1e3, 1e3, 1)
            .run(&circuit)
            .unwrap()
            .remove(0);
        let trace = transient().run(&circuit).unwrap();
        assert_eq!(trace.time_points, [0., 1., 2.]);

        // For drive voltage d, Hgain sets V(output,ref) = -d. Its 1k
        // load makes I(Hgain) = d/1k. Fcopy sinks twice that current,
        // while Hcopy generates 3k * I(Hgain).
        assert!((ac.branch_currents["hgain"] - Complex64::I * 1e-3).norm() < 1e-10);
        for (output, gain) in [("output", -1.), ("copy", -2.), ("mirror", 3.)] {
            let index = node(&circuit, output);
            assert!(
                (dc[index] - dc[reference] - gain * 2.).abs() < 1e-7,
                "{controls}{output}"
            );
            let v = &ac.voltages;
            assert!(
                (v[index] - v[reference] - Complex64::I * gain).norm() < 1e-7,
                "{controls}{output}"
            );
            for (v, drive) in trace.voltages.iter().skip(1).zip([4., -2.]) {
                assert!(
                    (v[index] - v[reference] - gain * drive).abs() < 1e-7,
                    "{controls}{output}"
                );
            }
        }
    }
}

#[test]
fn named_controls_are_checked_after_behavioral_voltage_branches_exist() {
    let circuit = parse_netlist(
        "V1 input 0 DC 2 AC 1\nFcopy f 0 Bdrive 3\nHcopy h 0 Bdrive 500\n\
         Bdrive x 0 V={V(input)}\nRx x 0 1k\nRf f 0 1k\n",
    )
    .unwrap();
    let dc = DCAnalysis::new().run(&circuit).unwrap();
    let ac = ACAnalysis::new(1e3, 1e3, 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    let trace = transient().run(&circuit).unwrap();
    // The ideal Bdrive branch supplies the current through Rx.
    for (name, gain) in [("f", 3.), ("h", -0.5)] {
        let index = node(&circuit, name);
        assert!((dc[index] - 2. * gain).abs() < 1e-7);
        assert!((ac.voltages[index] - gain).norm() < 1e-7);
        assert!((trace.voltages[1][index] - 2. * gain).abs() < 1e-7);
    }
}
