use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, TransientAnalysis},
    circuit::Circuit,
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::parse_netlist_document,
    SpicError,
};

fn node(circuit: &Circuit, name: &str) -> usize {
    circuit.get_node_index(name).unwrap() - 1
}

#[test]
fn repeated_instances_bind_local_e_and_h_branches_in_either_order() {
    check_local_controls("Edrive", "input ref -1");
}

#[test]
fn repeated_instances_bind_behavioral_voltage_controls_in_either_order() {
    check_local_controls("Bdrive", "V = {V(ref, input)}");
}

fn check_local_controls(driver: &str, expression: &str) {
    let source = format!("{driver} probe ref {expression}\n");
    let first = format!(
        "Fe first ref {} 2\nHstage stage ref {} 1k\n",
        driver.to_ascii_uppercase(),
        driver.to_ascii_lowercase()
    );
    let second = "Fh copy ref hStage 3\nHh mirror ref HSTAGE 4k\n";
    for controls in [
        format!("{second}{first}{source}"),
        format!("{source}{first}{second}"),
    ] {
        let deck = format!(
            "Vref ref 0 DC 1 AC 0.25\n\
             Va a ref DC 2 AC 1 90 PWL(0 0 1 4 2 -2)\n\
             Vb b ref DC -3 AC 2 PWL(0 0 1 -1 2 2)\n\
             Xpair a b ref Pair\n\
             .SUBCKT Pair a b ref\nBdrive other ref V=7\nRparent other ref 1k\n\
             Xa a ref Stage\nXb b ref Stage\n.ENDS\n\
             .SUBCKT Stage input ref\n{controls}\n\
             R0 probe ref 1k\nR1 first ref 1k\nR2 stage ref 1k\n\
             R3 copy ref 1k\nR4 mirror ref 1k\n.ENDS\n"
        );
        let mut doc = parse_netlist_document(&deck).unwrap();
        doc.source_text.clear();
        for element in doc.subcircuits.iter_mut().flat_map(|sub| &mut sub.body) {
            element.source_line.clear();
        }
        let circuit = assemble_document(&doc).unwrap().circuit;
        let reference = node(&circuit, "ref");
        let dc = DCAnalysis::new().run(&circuit).unwrap();
        let ac = ACAnalysis::new(1e3, 1e3, 1)
            .run(&circuit)
            .unwrap()
            .remove(0);
        let mut transient = TransientAnalysis::new(2., 1.);
        transient.timestep_controller.min_timestep = 1.;
        transient.timestep_controller.max_timestep = 1.;
        let trace = transient.run(&circuit).unwrap();
        assert_eq!(trace.time_points, [0., 1., 2.]);
        for (instance, bias, signal, values) in [
            ("Xa", 2., Complex64::I, [4., -2.]),
            ("Xb", -3., Complex64::new(2., 0.), [-1., 2.]),
        ] {
            let path = format!("Xpair.{instance}");
            // For differential input d, the driver sets -d across its
            // 1k load, so I = d/1k. Hstage then sets +d across
            // its own 1k load. Its current is -d/1k.
            for (branch, sign) in [(driver, 1.), ("Hstage", -1.)] {
                let name = format!("{path}.{branch}").to_ascii_lowercase();
                let current = ac.branch_currents[&name];
                assert!((current - sign * signal / 1e3).norm() < 1e-10, "{name}");
            }
            for (output, gain) in [
                ("probe", -1.),
                ("first", -2.),
                ("stage", 1.),
                ("copy", 3.),
                ("mirror", -4.),
            ] {
                let name = format!("{path}.{output}");
                let i = node(&circuit, &name);
                assert!((dc[i] - dc[reference] - gain * bias).abs() < 1e-7, "{name}");
                let v = &ac.voltages;
                assert!(
                    (v[i] - v[reference] - gain * signal).norm() < 1e-7,
                    "{name}"
                );
                for (row, drive) in trace.voltages.iter().skip(1).zip(values) {
                    assert!(
                        (row[i] - row[reference] - gain * drive).abs() < 1e-7,
                        "{name}"
                    );
                }
            }
        }
    }
}

#[test]
fn scalar_and_legacy_voltage_controls_use_their_actual_branch_currents() {
    // A 2 µV difference drives the 1 µΩ feed. A scalar B adds another
    // 1 µΩ in series, while the legacy DC form is an ideal voltage source.
    for (signal, amps) in [("V={bias}", 1.), ("{bias}", 1.), ("DC {bias}", 2.)] {
        let deck = format!(
            ".PARAM bias=2u\nVin in 0 DC 4u AC 2u 90\nX1 in f h Stage\n\
             .SUBCKT Stage p f h\nH1 h 0 Boffset 3\nR1 p x 1u\n\
             Boffset x 0 {signal}\nF1 f 0 Boffset 2\nRf f 0 1\n.ENDS\n"
        );
        let circuit = assemble_document_with_source_fallback(&NetlistDocument::new(deck))
            .unwrap()
            .circuit;
        let dc = DCAnalysis::new().run(&circuit).unwrap();
        let ac = ACAnalysis::new(100., 100., 1).run(&circuit).unwrap();
        for (output, gain) in [("f", -2.), ("h", 3.)] {
            let i = node(&circuit, output);
            assert!((dc[i] - gain * amps).abs() < 1e-8, "{signal}");
            assert!(
                (ac[0].voltages[i] - Complex64::I * gain * amps).norm() < 1e-8,
                "{signal}"
            );
        }
    }
}

#[test]
fn time_only_control_has_a_dc_and_transient_branch_but_no_ac_branch() {
    let doc = parse_netlist_document(
        "X1 out Stage\n.SUBCKT Stage out\nH1 out 0 Btime 1k\n\
         Btime x 0 V={2 + TIME}\nR1 x 0 1k\n.ENDS\n",
    )
    .unwrap();
    let circuit = assemble_document(&doc).unwrap().circuit;
    let out = node(&circuit, "out");
    let dc = DCAnalysis::new().run(&circuit).unwrap();
    assert!((dc[out] + 2.).abs() < 1e-7);
    let trace = TransientAnalysis::new(1., 1.).run(&circuit).unwrap();
    assert!((trace.voltages.last().unwrap()[out] + 3.).abs() < 1e-7);
    let error = ACAnalysis::new(100., 100., 1)
        .run(&circuit)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("X1.H1") && error.contains("X1.Btime"),
        "{error}"
    );
}

#[test]
fn controls_cannot_escape_to_parent_branches_or_use_nonvoltage_outputs() {
    for (controls, owner, reason) in [
        ("F1 p 0 Eouter 2", "F1", "Eouter"),
        ("H1 p 0 Houter 3", "H1", "Houter"),
        ("F1 p 0 Bouter 3", "F1", "Bouter"),
        (
            "F1 p 0 bOuter 2\nBouter x 0 i = 1m",
            "F1",
            "Xmain.Xchild.Bouter",
        ),
        ("B1 x 0 I={V(p)}\nH1 p 0 B1 3", "H1", "Xmain.Xchild.B1"),
        ("F1 p 0 Bbad 1\nBbad x 0", "Bbad", "4 fields"),
        ("H1 p 0 Bbad 1\nBbad x 0 V={unknown}", "Bbad", "UNKNOWN"),
        ("F1 p 0 G1 1\nG1 x 0 p 0 1m", "F1", "G1"),
        ("H1 p 0 F1 1\nF1 x 0 V1 2\nV1 y 0 1", "H1", "F1"),
        ("F1 p 0 Ebad 2\nEbad x 0 p 0", "Ebad", "6 fields"),
        ("H1 p 0 Hbad 1\nHbad x 0 Vi", "Hbad", "5 fields"),
        ("F1 p 0 Hbad 1\nHbad x 0 Eunknown 3", "Hbad", "Eunknown"),
    ] {
        let deck = format!(
            "Xmain out Parent\n.SUBCKT Parent p\nV1 v 0 1\n\
             Eouter e 0 v 0 1\nHouter h 0 V1 1k\nBouter b 0 V=4\nXchild p Child\n.ENDS\n\
             .SUBCKT Child p\n{controls}\n.ENDS\n"
        );
        let doc = parse_netlist_document(&deck).unwrap();
        for result in [
            assemble_document(&doc),
            assemble_document_with_source_fallback(&NetlistDocument::new(deck)),
        ] {
            let Err(SpicError::Circuit(message)) = result else {
                panic!("expected an assembly error for {controls}");
            };
            assert!(
                message.contains(&format!("Xmain.Xchild.{owner}")) && message.contains(reason),
                "{controls}: {message}"
            );
        }
    }
}

#[test]
fn removing_a_named_control_cannot_switch_to_resistive_sensing() {
    let deck = "V1 x 0 2\nX1 x out Stage\n.SUBCKT Stage p out\n\
                Fcopy out 0 Edrive 2\nRf out 0 1k\n\
                Edrive probe 0 p 0 1\nR1 probe 0 1k\n.ENDS\n";
    let mut circuit = assemble_document(&parse_netlist_document(deck).unwrap())
        .unwrap()
        .circuit;
    circuit
        .elements_mut()
        .retain(|e| e.get_name() != "X1.Edrive");
    for result in [
        DCAnalysis::new().run(&circuit).map(|_| ()),
        ACAnalysis::new(1e3, 1e3, 1).run(&circuit).map(|_| ()),
        TransientAnalysis::new(1., 1.).run(&circuit).map(|_| ()),
    ] {
        assert!(matches!(result, Err(SpicError::Analysis(message))
            if message.contains("X1.Fcopy") && message.contains("X1.Edrive")));
    }
}
