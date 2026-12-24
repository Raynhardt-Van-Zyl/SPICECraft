use spice_core::{
    analysis::{
        noise::{KB, Q},
        DCAnalysis, PZResult, PoleZeroSweep,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist, parse_netlist_full, parse_prepared_netlist},
};

const RC: &str = "R1 in 0 1k\nR2 in out 1k\nC1 out 0 1u\n";
const DIFFERENTIAL: &str = include_str!("../examples/rc_ports.cir");

fn roots(deck: &str) -> PZResult {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::PoleZero { result } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a pole-zero transfer");
    };
    result
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-7 * b.abs().max(1.0), "{a} vs {b}");
}

#[test]
fn voltage_and_current_ports_load_the_same_rc_network_differently() {
    for (mode, pole) in [("VOL", -1000.), ("CUR", -500.)] {
        for ports in ["in 0 out 0", "0 in out 0", "in 0 0 out", "0 in 0 out"] {
            let result = roots(&format!("{RC}.PZ {ports} {mode} PZ\n"));
            assert_eq!(result.pole_real.len(), 1);
            close(result.pole_real[0], pole);
            close(result.pole_imag[0], 0.);
            assert!(result.zero_real.is_empty());
        }
    }
}

#[test]
fn differential_ports_share_one_drive_and_keep_the_finite_zero() {
    // The two shunt impedances Z+ and Z- are in series with 3 kΩ.
    // H = (Z+ + Z-) / (3000 + Z+ + Z-), where Z+ = 1000/(1+s·1ms)
    // and Z- = 1000/(1+s·2ms). The denominator is 5 + 12x + 6x².
    for deck in [
        DIFFERENTIAL.to_owned(),
        DIFFERENTIAL.replace(".PZ", "Vbias inn inp 3\n.PZ"),
        DIFFERENTIAL.replace("inp inn op on", "inn inp on op"),
    ] {
        let mut result = roots(&deck);
        result.pole_real.sort_by(f64::total_cmp);
        assert_eq!(result.pole_real.len(), 2);
        close(result.pole_real[0], -1000.0 * (1. + 1.0 / 6_f64.sqrt()));
        close(result.pole_real[1], -1000.0 * (1. - 1.0 / 6_f64.sqrt()));
        assert_eq!(result.zero_real.len(), 1);
        close(result.zero_real[0], -2000.0 / 3.0);
        assert!(result
            .pole_imag
            .iter()
            .chain(&result.zero_imag)
            .all(|x| x.abs() < 1e-8));
    }
}

#[test]
fn polarity_and_root_selection_survive_materialization() {
    for selector in ["POL", "ZER", "PZ"] {
        let deck = format!(
            "V1 0 in 4\nC1 in out 1u\nR1 out 0 1k\n.pz in 0 out 0 vol {selector} ; high pass\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        for mut session in [
            SimulationSession::from_parsed(parse_netlist_full(&deck).unwrap()).unwrap(),
            SimulationSession::from_prepared(prepared).unwrap(),
        ] {
            let RunOutput::PoleZero { result } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected a pole-zero transfer");
            };
            assert_eq!(result.pole_real.len(), usize::from(selector != "ZER"));
            assert_eq!(result.zero_real.len(), usize::from(selector != "POL"));
            if selector != "ZER" {
                close(result.pole_real[0], -1000.);
            }
            if selector != "POL" {
                close(result.zero_real[0], 0.);
            }
        }
    }
}

#[test]
fn current_port_keeps_nonlinear_dc_bias_and_does_not_change_the_circuit() {
    let circuit =
        parse_netlist("I1 0 out 1m\nD1 out 0 DM\n.MODEL DM D(IS=1e-14)\nC1 out 0 1u\n").unwrap();
    let port = PoleZeroSweep::from_directive(".PZ out 0 out 0 CUR POL").unwrap();
    let result = port.run(&circuit).unwrap();
    let vt = 1.380649e-23 * 300.15 / 1.602176634e-19;
    let expected = -(1e-3 + 1e-14) / (vt * 1e-6);
    assert!((result.pole_real[0] / expected - 1.).abs() < 1e-4);
    assert_eq!(circuit.elements().len(), 3);
}

#[test]
fn invalid_transfer_never_becomes_a_nominal_bias() {
    for line in [
        ".PZ in 0 out",
        ".PZ bad 0 out 0 VOL PZ",
        ".PZ in 0 out out VOL PZ",
        ".PZ in 0 out missing VOL POL",
        ".PZ in 0 out 0 VOL BOGUS",
        ".PZ in 0 out 0 CUR PZ",
    ] {
        let mut session =
            SimulationSession::from_netlist(&format!("V1 in 0 1\n{RC}{line}\n")).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{line}");
        assert!(session.run(AnalysisRequest::OperatingPoint).is_ok());
    }
}

#[test]
fn an_emitter_resistor_keeps_both_zeros_of_the_transistor() {
    // Fixed charges, no Early effect and a reverse-biased collector.
    let deck = "Vin in 0 .75\nRS in b 1k\nVcc cc 0 5\nRL cc c 1k\nQ1 c b e QX\nRE e 0 5\n\
        .MODEL QX NPN(IS=5f BF=150 CJE=4p MJE=0 CJC=3p MJC=0 TF=1n)\n.PZ in 0 c 0 VOL ZER\n";
    let result = roots(deck);
    let circuit = parse_netlist(deck).unwrap();
    let (_, state) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
    let ic = -state.branch_currents["vcc"];
    // With no collector voltage, gm Vbe = s Cbc Vb and the emitter current
    // through RE gives Vb = Vbe (1 + RE (gm + gpi + s Cbe)).
    let gm = ic / (KB * 300.15 / Q);
    let total = 1. + 5. * gm * (1. + 1. / 150.);
    let square = 3e-12 * 5. * (4e-12 + 1e-9 * gm);
    let root = (3e-12f64 * total).hypot((4. * square * gm).sqrt());
    let expected = [-1., 1.].map(|sign| (sign * root - 3e-12 * total) / (2. * square));
    assert_eq!(result.zero_real.len(), 2);
    for (actual, expected) in result.zero_real.iter().zip(expected) {
        assert!(
            (actual / expected - 1.).abs() < 1e-6,
            "{actual:e} vs {expected:e}"
        );
    }
}
