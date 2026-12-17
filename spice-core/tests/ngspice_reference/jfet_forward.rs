use super::{
    compare, ngspice, transient_voltage, ACAnalysis, AnalysisRequest, DCAnalysis, RunOutput,
    SimulationSession, VT_27C,
};

#[test]
#[ignore = "requires ngspice"]
fn gate_bias_and_signed_ac_response_beyond_80_thermal_voltages() {
    // Ground both channel ends. The two equal gate diodes carry 0.5 mA
    // each, so a 100 µA perturbation gives approximately 0.1 N VT.
    for (kind, sign) in [("NJF", 1.0), ("PJF", -1.0)] {
        for (temp, nominal, n) in [
            (-150, 1e-14, 1.0),
            (-150, 1e-21, 1.2),
            (-180, 1e-14, 1.0),
            (27, 1e-42, 1.0),
        ] {
            let deck = format!(
                "* Forward gate bias\n.TEMP {temp}\nIg 0 gate DC {sign}m AC {}u\n\
                 J1 0 gate 0 MOD\n.MODEL MOD {kind}(LEVEL=1 IS={nominal:e} N={n})\n",
                sign * 100.0
            );
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let circuit = session.circuit();
            let gate = circuit.get_node_index("gate").unwrap() - 1;
            let dc = DCAnalysis::new().run(circuit).unwrap();
            let ac = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap();
            let [bias, response] =
                ngspice(&deck, "op\nac lin 1 1k 1k", ["op1.gate", "real(v(gate))"]);
            let label = format!("{kind} IS={nominal:e} N={n} at {temp} °C");
            compare(&format!("{label} bias V"), dc[gate], bias, 2e-6, 0.);
            compare(
                &format!("{label} AC V"),
                ac[0].voltages[gate].re,
                response,
                0.,
                1e-6,
            );
            let ratio = (f64::from(temp) + 273.15) / 300.15;
            let nvt = n * VT_27C * ratio;
            let saturation = nominal * (1.11 * (ratio - 1.) / nvt).exp();
            let exact = nvt * (0.5e-3 / saturation).ln_1p();
            assert!(sign * dc[gate] > 80. * nvt);
            assert!((sign * dc[gate] - exact).abs() < 1e-8);
            assert!((sign * ac[0].voltages[gate].re - 0.1 * nvt).abs() < 1e-10);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn gate_current_sweep_from_zero() {
    for (kind, sign) in [("NJF", 1.0), ("PJF", -1.0)] {
        for (temp, params) in [(-150, "IS=1e-21 N=1.2"), (27, "IS=1e-42")] {
            let deck = format!(
                "* Large gate current step\n.TEMP {temp}\nIg 0 gate 0\nJ1 0 gate 0 MOD\n\
                 .MODEL MOD {kind}(LEVEL=1 {params})\n.DC Ig 0 {sign}m {}u\n",
                sign * 250.0
            );
            let mut session = SimulationSession::from_netlist(&deck).unwrap();
            let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected DC sweep for {deck}");
            };
            let gate = session.circuit().get_node_index("gate").unwrap() - 1;
            let probes: [String; 5] = std::array::from_fn(|i| format!("v(gate)[{i}]"));
            let reference = ngspice(&deck, "run", probes);
            assert_eq!(result.node_voltages.len(), reference.len());
            for (i, sample) in reference.into_iter().enumerate() {
                let label = format!(
                    "{kind} at {temp} °C gate voltage for {} µA",
                    sign * i as f64 * 250.
                );
                compare(&label, result.node_voltages[i][gate], sample, 2e-6, 0.);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn cold_gate_charge_during_current_ramp() {
    for (kind, sign) in [("NJF", 1.0), ("PJF", -1.0)] {
        let low = sign * 0.2;
        let high = sign * 4.2;
        let deck = format!(
            "* Cold JFET gate charge\n.TEMP -150\nIg 0 gate PWL(0 {low}m 100n {low}m \
             300n {high}m 500n {low}m 600n {low}m)\nJ1 0 gate 0 MOD\n\
             .MODEL MOD {kind}(LEVEL=1 IS=1e-21 N=1.2 CGD=20p CGS=40p)\n.TRAN 1n 600n 0 50p\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient for {deck}");
        };
        let gate = session.circuit().get_node_index("gate").unwrap() - 1;
        let ticks = [100, 125, 150, 250, 300, 350, 450, 475, 500, 600];
        let reference = ngspice(
            &deck,
            "run\nlinearize v(gate)",
            ticks.map(|i| format!("v(gate)[{i}]")),
        );
        let samples = ticks.map(|ns| transient_voltage(&result, gate, f64::from(ns) / 1e9));
        for ((ns, actual), sample) in ticks.into_iter().zip(samples).zip(reference) {
            compare(
                &format!("{kind} gate V at {ns} ns"),
                actual,
                sample,
                2e-6,
                0.,
            );
        }
        // The drive returns to its initial level at 500 ns. Stored charge
        // keeps the forward voltage high for a few more nanoseconds.
        assert!(sign * (samples[8] - samples[0]) > 0.004);
        assert!((samples[9] - samples[0]).abs() < 2e-6);
    }
}
