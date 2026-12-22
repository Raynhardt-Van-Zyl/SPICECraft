use spice_core::{
    analysis::{measure::AnalysisKind, Measurement},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
    SpicError,
};

fn prepared(deck: &str) -> SimulationSession {
    let data = parse_prepared_netlist(deck).unwrap().without_source_text();
    SimulationSession::from_prepared(data).unwrap()
}

fn check(session: &mut SimulationSession, expected: &[(&str, f64)]) {
    let RunOutput::Measurements { analysis, results } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a measurement report")
    };
    assert_eq!(analysis, AnalysisKind::Dc);
    assert_eq!(results.len(), expected.len());
    for (result, &(name, value)) in results.iter().zip(expected) {
        assert_eq!(result.name, name);
        assert!(
            (result.value - value).abs() < 1e-14 + 1e-8 * value.abs(),
            "{name}: {} vs {value}",
            result.value
        );
    }
}

#[test]
fn sensor_orientation_controls_signed_results_and_sweep_direction_controls_edges() {
    // The grid visits -2 through +3 V in both directions. The branch
    // Vsense carries ±Vin/1k, while the node Vsense is held at 7 V.
    for (grid, direction) in [("-2 3.8 1", 1.), ("3 -2.8 -1", -1.)] {
        for (pins, sign) in [("n 0", 1.), ("0 n", -1.)] {
            let edge = if direction * sign > 0. {
                "RISE"
            } else {
                "FALL"
            };
            let deck = format!(
                "Vin in 0 9
                 Rload in n 1k
                 Vsense {pins} 0
                 Vother Vsense 0 7
                 .DC Vin {grid}
                 .measure dc peak MAX_AT i ( vSENSE )
                 .MEAS DC mean AVG I(Vsense) FROM=-1.25 TO=.75
                 .MEAS DC area INTEG I(Vsense)
                 .MEAS DC node MAX V(Vsense)
                 .MEAS DC supply FIND I(Vin) AT=1.25
                 .MEAS DC crossing WHEN I(vSense)={} {edge}=1
                 .MEAS DC voltage FIND V(in,n) WHEN I(Vsense)={} {edge}=LAST
                 .MEAS DC current FIND I(Vsense) WHEN V(in,n)=-1.5 CROSS=1",
                sign * 250e-6,
                sign * 750e-6
            );
            let mut session = prepared(&deck);
            check(
                &mut session,
                &[
                    ("peak", if sign > 0. { 3. } else { -2. }),
                    ("mean", -sign * 0.25e-3),
                    ("area", direction * sign * 2.5e-3),
                    ("node", 7.),
                    ("supply", -1.25 * (1e-3 + 1e-12)),
                    ("crossing", 0.25),
                    ("voltage", 0.75),
                    ("current", -sign * 1.5e-3),
                ],
            );
            assert_eq!(session.circuit().elements()[0].get_value(), 9.);
        }
    }
}

#[test]
fn temperature_sweep_records_inductor_current_before_restoring_the_ambient() {
    // At 77, 27 and -23 °C the resistor is 1500, 1000 and 500 Ω.
    // The ideal inductor shorts its output to ground. Interpolating its
    // last two currents gives 3 mA at 2 °C.
    let mut session = prepared(
        ".TEMP 37
         Vheat in 0 2
         Rload in n 1k TC=.01
         Lreturn n 0 1m
         .DC TEMP 77 -23 -50
         .MEAS DC cold MAX I(Lreturn)
         .MEAS DC hot MIN I(lRETURN)
         .MEAS DC midpoint FIND I(Lreturn) AT=2
         .MEAS DC temperature WHEN I(Lreturn)=3m RISE=1
         .MEAS DC drawn MIN I(Vheat)",
    );
    check(
        &mut session,
        &[
            ("cold", 4e-3),
            ("hot", 2. / 1500.),
            ("midpoint", 3e-3),
            ("temperature", 2.),
            ("drawn", -4e-3 - 2e-12),
        ],
    );
    assert_eq!(session.circuit().ambient_temperature_c(), Some(37.));
}

#[test]
fn nonlinear_sensor_and_controlled_voltage_sources_share_the_same_recorded_grid() {
    let mut session = prepared(
        "Vin in 0 0
         D1 in n DM
         Vsense n 0 0
         Eamp out 0 in 0 2
         R1 out 0 1k
         Bflip inv 0 V={-V(in)}
         R2 inv 0 2k
         .MODEL DM D(IS=1u VT=25m)
         .DC Vin 0 .2 .1
         .MEAS DC sample FIND I(Vsense) AT=.15
         .MEAS DC amplifier FIND I(Eamp) WHEN I(Vsense)=1m RISE=1
         .MEAS DC copy FIND I(Bflip) AT=.15",
    );
    // The sensor carries the diode current. The 0.15 V measurement lies
    // halfway between the currents sampled at 0.1 and 0.2 V.
    let lo = 1e-6 * 4_f64.exp_m1();
    let hi = 1e-6 * 8_f64.exp_m1();
    let crossing = 0.1 + 0.1 * (1e-3 - lo) / (hi - lo);
    check(
        &mut session,
        &[
            ("sample", (lo + hi) / 2.),
            ("amplifier", -2. * crossing * (1e-3 + 1e-12)),
            ("copy", 0.15 * (0.5e-3 + 1e-12)),
        ],
    );
}

#[test]
fn malformed_or_unavailable_current_probes_cannot_return_a_partial_report() {
    for probe in [
        "I()",
        "I(Vin,Vsense)",
        "I(Vin",
        "I(V(in))",
        "IM(Vin)",
        "IR(Vin)",
    ] {
        let line = format!(".MEAS DC bad MAX {probe}");
        assert!(
            matches!(Measurement::from_directive(&line), Err(SpicError::Parse(_))),
            "{line}"
        );
    }
    for query in [
        "MAX I(Vmissing)",
        "AVG I(Rload)",
        "FIND I(Idrive) AT=27",
        "FIND V(in) WHEN I(missing)=0",
        "FIND I(Vin) AT=99",
    ] {
        let deck = format!(
            ".TEMP 37\nVin in 0 1\nIdrive 0 in 2m\nRload in 0 1k TC=.01\n\
             .DC TEMP 27 77 25\n.MEAS DC ok MAX V(in)\n.MEAS DC bad {query}"
        );
        let mut session = prepared(&deck);
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{query}");
        assert_eq!(session.circuit().ambient_temperature_c(), Some(37.));
        let plot = AnalysisRequest::infer_from_specs(session.analyses());
        assert!(matches!(
            session.run(plot).unwrap(),
            RunOutput::DcSweep { .. }
        ));
    }
}

#[test]
fn scalar_voltage_source_measures_absorbed_and_delivered_current() {
    let mut session = prepared(
        "Boffset out 0 V={2u}\nVdrive in 0 0\nRlink in out 1u\n\
         .DC Vdrive 0 4u 2u\n.MEAS DC delivered MIN I(Boffset)\n.MEAS DC absorbed MAX I(boffset)",
    );
    check(&mut session, &[("delivered", -1.), ("absorbed", 1.)]);
}
