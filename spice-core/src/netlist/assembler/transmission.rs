use crate::circuit::elements::LossyTransmissionLine;
use crate::netlist::LossyLineParams;

pub(super) fn build_lossy_transmission_line(
    name: &str,
    nodes: [usize; 4],
    line_params: LossyLineParams,
) -> LossyTransmissionLine {
    let [node_p1, node_n1, node_p2, node_n2] = nodes;

    if line_params.delay > 0.0 {
        LossyTransmissionLine::with_td(
            name,
            node_p1,
            node_n1,
            node_p2,
            node_n2,
            line_params.resistance,
            line_params.inductance,
            line_params.conductance,
            line_params.capacitance,
            line_params.delay,
        )
    } else {
        LossyTransmissionLine::new(
            name,
            node_p1,
            node_n1,
            node_p2,
            node_n2,
            line_params.resistance,
            line_params.inductance,
            line_params.conductance,
            line_params.capacitance,
            if line_params.length > 0.0 {
                line_params.length
            } else {
                1.0
            },
        )
    }
}
