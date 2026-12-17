use spice_core::{
    analysis::pz::{PoleZeroInput, PoleZeroRoots, PoleZeroSweep},
    SpicError,
};

#[test]
fn decodes_both_drives_and_all_root_selections_without_changing_node_spelling() {
    for (drive, input) in [
        ("vOL", PoleZeroInput::Voltage),
        ("Cur", PoleZeroInput::Current),
    ] {
        for (selection, roots) in [
            ("pOl", PoleZeroRoots::Poles),
            ("ZER", PoleZeroRoots::Zeros),
            ("pz", PoleZeroRoots::Both),
        ] {
            let card =
                format!(" \t.Pz In+  In- \t X1.Out  0  {drive} {selection}; comment VOL POL\r\n");
            assert_eq!(
                PoleZeroSweep::from_directive(&card).unwrap(),
                PoleZeroSweep {
                    input_positive: "In+".into(),
                    input_negative: "In-".into(),
                    output_positive: "X1.Out".into(),
                    output_negative: "0".into(),
                    input,
                    roots,
                }
            );
        }
    }
}

#[test]
fn permits_ground_in_either_position_and_shared_ports() {
    let card = PoleZeroSweep::from_directive(".PZ 0 12 12 0 CUR PZ").unwrap();
    assert_eq!(card.input_positive, "0");
    assert_eq!(card.input_negative, "12");
    assert_eq!(card.output_positive, "12");
    assert_eq!(card.output_negative, "0");
    assert!(PoleZeroSweep::from_directive(".PZ in 0 in 0 CUR POL").is_ok());
}

fn rejects(line: &str) {
    let error = PoleZeroSweep::from_directive(line).unwrap_err();
    assert!(
        matches!(&error, SpicError::Parse(message) if message.contains(".PZ")),
        "{line}: {error}"
    );
}

#[test]
fn rejects_partial_extra_or_unsupported_flags() {
    for line in [
        "",
        "; comment",
        ".PZ",
        "PZ in 0 out 0 VOL POL",
        ".PZX in 0 out 0 VOL POL",
        ".PZ in 0 out VOL POL",
        ".PZ in 0 out 0 VOL ; POL",
        ".PZ in 0 out 0 VOL PZ extra",
        ".PZ in 0 out 0 VOL PZ ; comment\n.OP",
        ".PZ in 0 out 0 V POL",
        ".PZ in 0 out 0 VOLTAGE POL",
        ".PZ in 0 out 0 CURRENT ZER",
        ".PZ in 0 out 0 VOL BOTH",
        ".PZ in 0 out 0 CUR ZEROS",
        ".PZ in 0 out 0 POL VOL",
    ] {
        rejects(line);
    }
}

#[test]
fn rejects_shorted_ports_and_non_node_syntax() {
    for nodes in [
        "0 0 out 0",
        "in IN out 0",
        "in 0 Out out",
        "in 0 0 0",
        "V(in) 0 out 0",
        "in I(V1) out 0",
        "in 0 V(a,b) 0",
        "in 0 out ref,0",
        "in 0 out {ref}",
        "'in' 0 out 0",
        "in 0 out=ref 0",
        "in 0 out a\0b",
    ] {
        rejects(&format!(".PZ {nodes} VOL POL"));
    }
}
