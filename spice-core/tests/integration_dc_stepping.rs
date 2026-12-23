use spice_core::{
    analysis::{DCAnalysis, DCSweepAnalysis},
    circuit::{elements::Resistor, Element, ElementState, ElementType},
    parser::parse_netlist,
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::{any::Any, cell::Cell, rc::Rc};

const FOLLOWER: &str = include_str!("common/mos_follower.cir");
const PAIR: &str = "* Matched pair with a shared tail
Vs supply 0 5
V1 l 0 2.5
V2 r 0 2.5
It tail 0 0.001
R1 supply a 8200
R2 supply b 8200
.model N NMOS(LEVEL=1 VTO=.7 KP=2m LAMBDA=.01)
M1 a l tail 0 N W=10u L=10u
M2 b r tail 0 N W=10u L=10u
";
const SHUNT: f64 = 1e-12;
const SINK_PER_CHANNEL: f64 = 0.0005;

// Independent scalar solution. Each matched channel carries an equal
// share of the sink and the *single* source-node shunt. In both circuits
// Vd < Vg - Vt, so we can solve the triode equation on [0, Vd(open)].
fn root(channels: f64, lambda: f64) -> (f64, f64, f64) {
    let current = |vs| SINK_PER_CHANNEL + SHUNT * vs / channels;
    let drain = |vs| (5.0 - 8200.0 * current(vs)) / (1.0 + 8200.0 * SHUNT);
    let (mut lo, mut hi) = (0.0, drain(0.0));
    for _ in 0..60 {
        let vs = (lo + hi) / 2.0;
        let drop = drain(vs) - vs;
        let ids = 0.002 * drop * (1.8 - vs - drop * 0.5) * (1.0 + lambda * drop);
        if ids > current(vs) {
            lo = vs;
        } else {
            hi = vs;
        }
    }
    (drain(lo), lo, current(lo))
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-10 * expected.abs(),
        "{actual} vs {expected}"
    );
}

#[test]
fn recovered_bias_and_signed_branch_currents_satisfy_the_original_circuit() {
    let reversed = FOLLOWER
        .replace("supply 0 5", "0 supply -5")
        .replace("source 0 0.0005", "0 source -0.0005");
    for (deck, sign) in [(FOLLOWER, 1.), (reversed.as_str(), -1.)] {
        let circuit = parse_netlist(deck).unwrap();
        let (nodes, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
        let v = |name| nodes[circuit.get_node_index(name).unwrap() - 1];
        let (vd, vs, ids) = root(1., 0.02);
        close(v("supply"), 5.);
        close(v("gate"), 2.5);
        close(v("drain"), vd);
        close(v("source"), vs);
        let mos = state.mosfet_state(4).unwrap();
        close(mos.vgs, 2.5 - vs);
        close(mos.vds, vd - vs);
        close(mos.vbs, -vs);
        close(mos.ids, ids);
        close(
            state.branch_currents["vdd"],
            -sign * ((5. - vd) / 8200. + 5. * SHUNT),
        );
        close(state.branch_currents["vg"], -2.5 * SHUNT);
        assert_eq!(circuit.elements()[0].get_value(), sign * 5.);
        assert_eq!(circuit.elements()[3].get_value(), sign * SINK_PER_CHANNEL);
    }
}

#[test]
fn matched_channels_split_the_tail_current_and_its_shunt() {
    let circuit = parse_netlist(PAIR).unwrap();
    let (vd, vs, ids) = root(2., 0.01);
    let (nodes, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
    let v = |name| nodes[circuit.get_node_index(name).unwrap() - 1];
    close(v("tail"), vs);
    for (id, drain) in [(6, "a"), (7, "b")] {
        close(v(drain), vd);
        close(state.mosfet_state(id).unwrap().ids, ids);
    }
}

#[test]
fn sweep_reports_only_full_drives_and_restores_the_source_on_failure() {
    let mut circuit = parse_netlist(FOLLOWER).unwrap();
    let sweep = DCSweepAnalysis::new();
    let source = circuit.get_node_index("source").unwrap() - 1;
    let drain = circuit.get_node_index("drain").unwrap() - 1;
    let result = sweep
        .sweep_1d(&mut circuit, "I1", 0.00045, 0.00055, 3)
        .unwrap();
    assert_eq!(result.node_voltages.len(), 3);
    for (&sink, v) in result.source_values.iter().zip(result.node_voltages) {
        close(
            (5. - v[drain]) / 8200.,
            sink + SHUNT * (v[source] + v[drain]),
        );
    }
    // At 1 mA even the half-drive tangent is singular. Continuation finds
    // the bias with both channel ends below ground.
    let result = sweep
        .sweep_1d(&mut circuit, "I1", 0.0005, 0.001, 2)
        .unwrap();
    let v = &result.node_voltages[1];
    assert!(v[source] < v[drain] && v[drain] < -3.);
    close(
        (5. - v[drain]) / 8200.,
        0.001 + SHUNT * (v[source] + v[drain]),
    );
    let drop = v[drain] - v[source];
    let ids = 0.002 * drop * (1.8 - v[source] - drop * 0.5) * (1. + 0.02 * drop);
    close(ids, 0.001 + SHUNT * v[source]);
    assert_eq!(circuit.elements()[3].get_value(), SINK_PER_CHANNEL);

    // No device can carry the emitter current of an open transistor.
    let mut open = parse_netlist(
        "V1 in 0 5\nR1 in a 1T\nR2 a c 1k\nI1 e 0 0\nR3 c b 100k\nQ1 c b e Q\n\
         .model Q NPN(IS=1e-15 BF=100)\n",
    )
    .unwrap();
    assert!(matches!(
        sweep.sweep_1d(&mut open, "I1", 0., 0.001, 2),
        Err(SpicError::ConvergenceFailed { .. })
    ));
    assert_eq!(open.elements()[3].get_value(), 0.);
}

#[test]
fn ordinary_failures_and_explicit_iteration_limits_are_preserved() {
    for deck in [FOLLOWER, PAIR] {
        let circuit = parse_netlist(deck).unwrap();
        let mut dc = DCAnalysis::new();
        dc.newton.max_iterations -= 1;
        assert!(matches!(dc.run(&circuit), Err(SpicError::SingularMatrix)));
        dc.newton.max_iterations = 1;
        assert!(matches!(
            dc.run(&circuit),
            Err(SpicError::ConvergenceFailed { iterations: 1 })
        ));
    }
    let short = parse_netlist(&format!("{FOLLOWER}Vparallel supply 0 3\n")).unwrap();
    assert!(matches!(
        DCAnalysis::new().run(&short),
        Err(SpicError::SingularMatrix)
    ));
    let mut bad = parse_netlist(FOLLOWER).unwrap();
    bad.elements_mut()[3].set_value(f64::NAN);
    assert!(matches!(
        DCAnalysis::new().run(&bad),
        Err(SpicError::Solver(_))
    ));
}

// Even as_any() and element_type() can look like a built-in stamp.
struct Custom(Resistor, Rc<Cell<usize>>);

impl Element for Custom {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }
    fn get_nodes(&self) -> Vec<usize> {
        self.0.get_nodes()
    }
    fn get_name(&self) -> &str {
        self.0.get_name()
    }
    fn stamp_dc(&self, eq: &mut EquationSystem) {
        self.1.set(self.1.get() + 1);
        self.0.stamp_dc(eq);
    }
    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {}
    fn stamp_transient(&self, _: &mut EquationSystem, _: f64, _: &ElementState) {}
    fn as_any(&self) -> &dyn Any {
        &self.0
    }
}

#[test]
fn custom_device_stamps_keep_their_full_equations_during_recovery() {
    let expected = DCAnalysis::new()
        .run(&parse_netlist(FOLLOWER).unwrap())
        .unwrap();
    let mut circuit = parse_netlist(FOLLOWER).unwrap();
    let calls = Rc::new(Cell::new(0));
    let r = Resistor::new(
        "R1",
        circuit.get_node_index("supply").unwrap(),
        circuit.get_node_index("drain").unwrap(),
        8200.,
    );
    circuit.elements_mut()[2] = Box::new(Custom(r, calls.clone()));
    let recovered = DCAnalysis::new().run(&circuit).unwrap();
    for (actual, expected) in recovered.iter().zip(&expected) {
        close(*actual, *expected);
    }
    assert!(calls.get() > 2);
}
