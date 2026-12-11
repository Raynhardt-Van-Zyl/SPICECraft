use spice_core::parser::parse_netlist;

#[test]
fn parser_assembles_nodes_and_elements_while_skipping_metadata() {
    let circuit = parse_netlist(
        r#"
* comment
.title assembly test
.param r=1k
V1 in 0 DC 5
R1 in out {r}
C1 out 0 1u
.op
.end
"#,
    )
    .unwrap();

    assert_eq!(circuit.node_count(), 3);
    assert_eq!(circuit.get_node_index("0"), Some(0));
    assert_eq!(circuit.get_node_index("in"), Some(1));
    assert_eq!(circuit.get_node_index("out"), Some(2));
    assert_eq!(circuit.elements().len(), 3);
}
