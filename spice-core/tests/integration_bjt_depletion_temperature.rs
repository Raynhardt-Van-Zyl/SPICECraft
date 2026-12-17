use spice_core::{analysis::ACAnalysis, circuit::Circuit, parser::parse_netlist, SpicError};

fn fixture(kind: &str, vbe: f64, vbc: f64) -> Circuit {
    let sign = if kind == "NPN" { 1.0 } else { -1.0 };
    parse_netlist(&format!(
        "Vb b 0 DC 0 AC 1\nVe e 0 {}\nVc c 0 {}\nQ1 c b e QA\n\
         .model QA {kind}(IS=1e-18 CJE=10p CJC=4p VJE=.68 VJC=.86 MJE=.29 MJC=.49 FC=.4 TNOM=50 TF=0 TR=0)\n\
         .temp -40\n",
        -sign * vbe,
        -sign * vbc
    ))
    .unwrap()
}

fn capacitances_pf(circuit: &Circuit) -> [f64; 2] {
    // A unit base phasor with AC-grounded emitter and collector sends
    // jωCbe into Ve and jωCbc into Vc. The DC Jacobian is purely real.
    let ac = ACAnalysis::new(1e6, 1e6, 1).run(circuit).unwrap();
    let result = &ac[0];
    ["ve", "vc"].map(|name| result.branch_currents[name].im * 1e12 / result.omega)
}

#[test]
fn both_junctions_follow_temperature_and_return_to_their_original_admittances() {
    // ngspice 44.2 .op @q1[cpi] and @q1[cmu] in pF for these model cards,
    // measured at -40, 50 (TNOM) and 125 °C. The last bias pair crosses
    // both FC * VJ(T) continuation points as the device heats up.
    let cases = [
        (
            -0.3,
            -0.5,
            [
                [8.4771389701, 3.0106708620],
                [8.9943963773, 3.1954363212],
                [9.3632404375, 3.3372720328],
            ],
        ),
        (
            0.2,
            -0.7,
            [
                [10.0184166587, 2.8284446672],
                [11.0628653340, 2.9876738043],
                [12.1941561671, 3.1045352924],
            ],
        ),
        (
            0.245,
            0.31,
            [
                [10.2318395019, 4.4541538624],
                [11.3832349601, 4.9795089189],
                [12.6904820045, 5.5339934552],
            ],
        ),
    ];
    for kind in ["NPN", "PNP"] {
        for (vbe, vbc, [cold, nominal, hot]) in cases {
            let mut circuit = fixture(kind, vbe, vbc);
            assert_eq!(circuit.ambient_temperature_c(), Some(-40.));
            let original = capacitances_pf(&circuit);
            for (temperature, expected) in [(-40., cold), (125., hot), (50., nominal)] {
                circuit.set_temperature(temperature).unwrap();
                let actual = capacitances_pf(&circuit);
                for (value, reference) in actual.into_iter().zip(expected) {
                    // ngspice uses an older Boltzmann constant and electron charge.
                    assert!(
                        (value - reference).abs() < 1e-7 * reference,
                        "{kind} at {temperature} °C, Vbe={vbe}, Vbc={vbc}: {actual:?} vs {expected:?}"
                    );
                }
            }
            circuit.set_temperature(-40.).unwrap();
            assert_eq!(capacitances_pf(&circuit), original);
        }
    }
}

#[test]
fn a_nonpositive_effective_junction_potential_rolls_back_temperature_and_admittance() {
    let mut circuit = fixture("NPN", 0.2, -0.7);
    circuit.set_temperature(80.).unwrap();
    let before = capacitances_pf(&circuit);
    // At 400 °C the .68 V emitter potential falls below zero. The
    // collector potential and the transport parameters remain finite.
    assert!(matches!(
        circuit.set_temperature(400.),
        Err(SpicError::Analysis(message)) if message.contains("Q1")
    ));
    assert_eq!(circuit.ambient_temperature_c(), Some(80.));
    let q = circuit
        .elements()
        .iter()
        .find(|e| e.get_name() == "Q1")
        .unwrap();
    assert_eq!(q.get_temperature(), 80.);
    assert_eq!(capacitances_pf(&circuit), before);
}
