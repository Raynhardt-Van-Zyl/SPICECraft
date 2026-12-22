//! A capacitor voltage given with UIC can force a junction far into
//! conduction. Its excess charge then leaves within a fraction of a step.
use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    circuit::Circuit,
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const STEP_INTO_BASE: &str = "V1 a 0 5\nVcc vcc 0 5\nC1 a b 1n\nIb 0 b 10u\nRc vcc c 1k\n";

fn base_voltage(circuit: &Circuit, method: IntegrationMethod) -> Vec<f64> {
    let base = circuit.get_node_index("b").unwrap() - 1;
    TransientAnalysis::new(200e-6, 100e-9)
        .with_method(method)
        .run_window_with_startup(circuit, 0., None, TransientStartup::UseInitialConditions)
        .unwrap()
        .voltages
        .iter()
        .map(|nodes| nodes[base])
        .collect()
}

#[test]
fn an_overdriven_junction_decays_without_reversing() {
    let thermal = 8.617_333_262_145e-5 * 300.15;
    // A 10 uA bias settles at IS/BF (exp(V/Vt) - 1), with BF = 1 for a diode.
    for (junction, scale) in [
        ("Q1 c b 0 Q\n.model Q NPN(IS=1f BF=100 TF=2n)", 1e-17_f64),
        (
            "Q1 c b 0 Q\n.model Q NPN(IS=1f BF=100 TF=2n CJE=20p CJC=5p)",
            1e-17,
        ),
        ("D1 b 0 D\n.model D D(IS=1f TT=200n)", 1e-15),
    ] {
        let circuit = parse_netlist(&format!("{STEP_INTO_BASE}{junction}\n")).unwrap();
        let final_bias = thermal * (1e-5 / scale).ln_1p();
        for method in [
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::Gear,
        ] {
            let base = base_voltage(&circuit, method);
            assert!((base[0] - 5.).abs() < 1e-9);
            let rise = base.windows(2).map(|v| v[1] - v[0]).fold(0., f64::max);
            assert!(rise < 1e-4, "{method:?} {junction}: {rise:e}");
            let error = base.last().unwrap() - final_bias;
            assert!(error.abs() < 1e-7, "{method:?} {junction}: {error:e}");
        }
    }
}
