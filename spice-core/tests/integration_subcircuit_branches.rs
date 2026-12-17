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
    let source = "Edrive probe ref input ref -1\n";
    let first = "Fe first ref EDRIVE 2\nHstage stage ref edrive 1k\n";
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
             .SUBCKT Pair a b ref\nXa a ref Stage\nXb b ref Stage\n.ENDS\n\
             .SUBCKT Stage input ref\n{controls}\n\
             R0 probe ref 1k\nR1 first ref 1k\nR2 stage ref 1k\n\
             R3 copy ref 1k\nR4 mirror ref 1k\n.ENDS\n"
        );
        let mut doc = parse_netlist_document(&deck).unwrap();
        doc.source_text.clear();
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
            // For differential input d, Edrive sets -d across its 1k
            // resistor, so I(Edrive) = d/1k. Hstage then sets +d across
            // its own 1k load. Its current is -d/1k.
            for (branch, sign) in [("Edrive", 1.), ("Hstage", -1.)] {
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
fn controls_cannot_escape_to_parent_branches_or_use_nonvoltage_outputs() {
    for (controls, owner, reason) in [
        ("F1 p 0 Eouter 2", "F1", "Eouter"),
        ("H1 p 0 Houter 3", "H1", "Houter"),
        ("F1 p 0 G1 1\nG1 x 0 p 0 1m", "F1", "G1"),
        ("H1 p 0 F1 1\nF1 x 0 V1 2\nV1 y 0 1", "H1", "F1"),
        ("F1 p 0 Ebad 2\nEbad x 0 p 0", "Ebad", "6 fields"),
        ("H1 p 0 Hbad 1\nHbad x 0 Vi", "Hbad", "5 fields"),
        ("F1 p 0 Hbad 1\nHbad x 0 Eunknown 3", "Hbad", "Eunknown"),
    ] {
        let deck = format!(
            "Xmain out Parent\n.SUBCKT Parent p\nV1 v 0 1\n\
             Eouter e 0 v 0 1\nHouter h 0 V1 1k\nXchild p Child\n.ENDS\n\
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
