use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, TransientAnalysis},
    circuit::{
        elements::{CCCS, CCVS},
        Circuit,
    },
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document},
    SpicError,
};

const PAIR: &str = r#"
.TITLE Two independent copies of the same stage
Va a 0 DC 2 AC 1 90
Vb b 0 DC 4 AC 3 180
Vref ref 0 DC 0.5 AC 0.25
Vsense unused 0 DC 8 AC 8
Xpair a b ref ea ga fa ha eb gb fb hb Pair
.SUBCKT Pair a b ref ea ga fa ha eb gb fb hb
Xa a ref ea ga fa ha cell
Xb b ref eb gb fb hb cell
.ENDS
.SUBCKT Cell input ref e g f h
Fcopy f ref VSENSE {scale + 1}
Hcopy h ref vsense '2k / scale'
Vsense probe input 0
Rin probe ref 1k
Ecopy e ref PROBE ref scale
Gcopy g ref probe REF 2m
Rg g ref 500
Rf f ref 1k
.ENDS
.PARAM scale=2
"#;

fn node(circuit: &Circuit, name: &str) -> usize {
    circuit.get_node_index(name).unwrap() - 1
}

fn element<'a, T: 'static>(circuit: &'a Circuit, name: &str) -> &'a T {
    circuit
        .elements()
        .iter()
        .find(|e| e.get_name() == name)
        .unwrap()
        .as_any()
        .downcast_ref()
        .unwrap()
}

#[test]
fn repeated_nested_stages_resolve_forward_branches_and_differential_nodes() {
    let mut document = parse_netlist_document(PAIR).unwrap();
    document.source_text.clear();
    for subcircuit in &mut document.subcircuits {
        for element in &mut subcircuit.body {
            element.source_line.clear();
        }
    }
    let circuit = assemble_document(&document).unwrap().circuit;
    let dc = DCAnalysis::new().run(&circuit).unwrap();
    let ac = ACAnalysis::new(100., 100., 1)
        .run(&circuit)
        .unwrap()
        .remove(0);
    let reference = 0.5;
    let ac_ref = Complex64::new(0.25, 0.);
    for (stage, input, signal) in [('a', 2., Complex64::I), ('b', 4., Complex64::new(-3., 0.))] {
        let prefix = format!("Xpair.X{stage}");
        let branch = format!("{prefix}.Vsense");
        let f = element::<CCCS>(&circuit, &format!("{prefix}.Fcopy"));
        let h = element::<CCVS>(&circuit, &format!("{prefix}.Hcopy"));
        assert_eq!(f.sense_source_name.as_ref(), Some(&branch));
        assert_eq!(h.sense_source_name.as_ref(), Some(&branch));
        let probe = circuit.get_node_index(&format!("{prefix}.probe")).unwrap();
        let pin = circuit.get_node_index(&stage.to_string()).unwrap();
        assert_eq!((f.sense_node_p, f.sense_node_n), (probe, pin));
        assert_eq!((h.sense_node_p, h.sense_node_n), (probe, pin));

        // Vsense drives the 1k input resistance, with signed branch current
        // -(Vin - Vref)/1k. The F load sees -Rf * gain * I(Vsense),
        // while H sets the voltage directly to Rm * I(Vsense).
        let current = ac.branch_currents[&branch.to_ascii_lowercase()];
        assert!((current + (signal - ac_ref) / 1000.).norm() < 1e-10);
        for (output, gain) in [('e', 2.), ('g', -1.), ('f', 3.), ('h', -1.)] {
            let index = node(&circuit, &format!("{output}{stage}"));
            let expected = reference + gain * (input - reference);
            let expected_ac = ac_ref + gain * (signal - ac_ref);
            assert!(
                (dc[index] - expected).abs() < 1e-7,
                "{output}{stage}: {} vs {expected}",
                dc[index]
            );
            assert!(
                (ac.voltages[index] - expected_ac).norm() < 1e-7,
                "{output}{stage}: {} vs {expected_ac}",
                ac.voltages[index]
            );
        }
    }
}

#[test]
fn local_pwl_control_changes_the_sensed_current_during_transient_analysis() {
    let circuit = parse_netlist(
        "Xstage f h Cell\n.SUBCKT Cell f h\n\
         Vpulse x 0 PWL(0 0 1 4 2 0)\nR1 x 0 1k\n\
         F1 f 0 vpulse 2\nRf f 0 1k\nH1 h 0 VPULSE -500\n.ENDS\n",
    )
    .unwrap();
    let f = node(&circuit, "f");
    let h = node(&circuit, "h");
    let mut analysis = TransientAnalysis::new(2., 0.25);
    analysis.timestep_controller.min_timestep = 0.25;
    analysis.timestep_controller.max_timestep = 0.25;
    let trace = analysis.run(&circuit).unwrap();
    assert_eq!(trace.time_points.last(), Some(&2.));
    assert!(trace.time_points.contains(&1.));
    for (&time, row) in trace.time_points.iter().zip(&trace.voltages) {
        let drive = 4. * time.min(2. - time);
        assert!((row[f] - 2. * drive).abs() < 1e-7);
        assert!((row[h] - 0.5 * drive).abs() < 1e-7);
    }
}

#[test]
fn invalid_nested_controls_report_their_owner_even_with_legacy_cards() {
    for (cards, owner, reason) in [
        ("E1 p 0 p 0", "E1", "6 fields"),
        ("G1 p 0 p", "G1", "6 fields"),
        ("F1 p 0 Vsense", "F1", "5 fields"),
        ("H1 p 0 Vsense", "H1", "5 fields"),
        ("E1 p 0 p 0 1k extra", "E1", "gain"),
        ("G1 p 0 p 0 {MISSING}", "G1", "MISSING"),
        ("F1 p 0 Vsense {sqrt(-1)}", "F1", "gain"),
        ("H1 p 0 Vsense 1e999", "H1", "gain"),
        ("F1 p 0 Vsense 1", "F1", "local independent voltage source"),
        (
            "H1 p 0 I1 2\nI1 p 0 1m",
            "H1",
            "local independent voltage source",
        ),
        ("F1 p 0 Vbad 1\nVbad p 0", "Vbad", "4 fields"),
        ("H1 p 0 Vbad 1\nVbad x 0 DC", "Vbad", "missing"),
    ] {
        let deck = format!(
            "Vsense source 0 1\nD1 source 0\nX1 out Pair\n\
            .SUBCKT Pair x\nVsense other 0 1\nXchild x Cell\n.ENDS\n\
            .SUBCKT Cell p\n{cards}\n.ENDS\n"
        );
        let doc = parse_netlist_document(&deck).unwrap();
        for result in [
            assemble_document(&doc),
            assemble_document_with_source_fallback(&doc),
            assemble_document_with_source_fallback(&NetlistDocument::new(deck)),
        ] {
            let Err(SpicError::Circuit(message)) = result else {
                panic!("expected scoped assembly error for {cards}");
            };
            assert!(
                message.contains(&format!("X1.Xchild.{owner}")) && message.contains(reason),
                "{cards}: {message}"
            );
        }
    }
}
