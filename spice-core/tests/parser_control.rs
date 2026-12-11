use spice_core::parser::{parse_netlist_with_controls, ControlCommand};

#[test]
fn parser_extracts_control_block_commands() {
    let (_circuit, control) = parse_netlist_with_controls(
        r#"
V1 in 0 DC 1
R1 in 0 1k
.control
run
print v(in)
dc v1 0 5 1
quit
.endc
"#,
    )
    .unwrap();

    let control = control.expect("control block should parse");
    assert!(matches!(control.commands[0], ControlCommand::Run));
    assert!(matches!(control.commands[1], ControlCommand::Print(ref expr) if expr == "V(IN)"));
    assert!(
        matches!(control.commands[2], ControlCommand::DC { ref source, start, end, step }
        if source == "V1" && start == 0.0 && end == 5.0 && step == 1.0)
    );
    assert!(matches!(control.commands[3], ControlCommand::Quit));
}
