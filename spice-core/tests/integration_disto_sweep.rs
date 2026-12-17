use num_complex::Complex64;
use spice_core::{
    analysis::DistoResult,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
};
use std::f64::consts::TAU;

const BETA: f64 = 20e-6 * 10.;
const GMIN: f64 = 1e-12;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 5e-7 * expected.abs() + 1e-18,
        "got {actual:e}, expected {expected:e}"
    );
}

fn infer(session: &mut SimulationSession, node: &str) -> Vec<DistoResult> {
    let RunOutput::Distortion {
        points,
        reference_signal,
        results,
        ..
    } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected distortion output");
    };
    assert_eq!(reference_signal, node);
    assert_eq!(points, results.len());
    results
}

#[test]
fn two_phased_gates_add_or_cancel_their_second_harmonics_at_the_printed_node() {
    // Saturated MOS1 channels deliver β A²/4 at twice the drive phase.
    // With a 90° separation H2 cancels while the fundamental remains finite.
    for separation in [0., 60., 90.] {
        let deck = format!(
            "Vdd rail 0 DC 5 AC 3\nRload rail sum 1k\nC1 sum 0 1u\n\
             V1 a 0 DC 1.1 AC 1 90 DISTOF1 10m 23\n\
             V2 b 0 DC 1.1 AC 1 90 DISTOF1 10m {}\n\
             M1 sum a 0 0 NM W=10u L=1u\nM2 sum b 0 0 NM W=10u L=1u\n\
             .MODEL NM NMOS(KP=20u VTO=.7 LAMBDA=0)\n\
             .DISTO LIN 2 100 400\n.PRINT DISTO V(sum)\n",
            23. + separation
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let results = infer(&mut session, "sum");
        assert_eq!(results.len(), 4);
        for (point, f) in results.iter().zip([100., 200., 300., 400.]) {
            close(point.frequency, f);
            // Include the two channel conductance floors and node shunt.
            let load = |k: f64| (1e-3 + 3. * GMIN).hypot(TAU * f * k * 1e-6);
            let angle = f64::to_radians(separation);
            let first = 2. * BETA * 0.4 * 0.01 * (angle / 2.).cos() / load(1.);
            let second = 2. * BETA * 0.01_f64.powi(2) / 4. * angle.cos() / load(2.);
            close(point.second_harmonic_amplitude, second);
            close(point.third_harmonic_amplitude, 0.);
            if separation == 90. {
                assert!(point.total_distortion_percent < 1e-12);
            } else {
                close(point.total_distortion_percent, 100. * second / first);
            }
        }
    }
}

#[test]
fn current_direction_matches_ac_and_distortion_excitation_is_isolated_across_runs() {
    for (pins, sign) in [("0 gate", 1.), ("gate 0", -1.)] {
        // DISTOF1 sets a 3 mV drive and ±2 µA through the 1 kΩ input path.
        // The independent AC-only source must not enter the distortion solve.
        let deck = format!(
            "Vdd rail 0 5\nRload rail drain 1k\n\
             Vsig in 0 DC 1.1 AC 1.5 30 DISTOF1 3m 37\nRin in gate 1k\n\
             Itrim {pins} DC 0 DISTOF1 2u 37 AC 250u 90\nIac 0 gate AC 50u -90\n\
             M1 drain gate 0 0 NM W=10u L=1u\n.MODEL NM NMOS(KP=20u VTO=.7 LAMBDA=0)\n\
             .disto dec 2 100 800\n.print disto v(drain)\n.AC LIN 1 100 100\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let before = infer(&mut session, "drain");
        let ac_card = AnalysisRequest::infer_from_specs(&session.analyses()[1..]);
        let RunOutput::Ac { nodes, results, .. } = session.run(ac_card).unwrap() else {
            panic!("expected AC output");
        };
        let gate = nodes.iter().position(|n| n == "gate").unwrap();
        let ac = results[0].voltages[gate];
        let expected = (Complex64::from_polar(1.5, 30_f64.to_radians())
            + Complex64::I * (sign * 0.25 - 0.05))
            / (1. + 1000. * GMIN);
        close(ac.re, expected.re);
        close(ac.im, expected.im);

        let after = infer(&mut session, "drain");
        let amplitude = (3e-3 + sign * 2e-3) / (1. + 1000. * GMIN);
        let second = BETA * amplitude.powi(2) / (4. * (1e-3 + 2. * GMIN));
        for run in [before, after] {
            assert_eq!(run.len(), 2);
            for (point, f) in run.iter().zip([100., 100. * 10_f64.sqrt()]) {
                close(point.frequency, f);
                close(point.second_harmonic_amplitude, second);
                close(point.third_harmonic_amplitude, 0.);
            }
        }
    }
}

#[test]
fn diode_harmonics_follow_peak_current_squared_and_cubed_without_ac_drive() {
    // For an ideal current drive V = VT ln(1 + I/IS). Expanding around
    // 1 mA gives peak amplitudes VT x²/4 and VT x³/12 for x=Iac/(Idc+IS).
    const VT: f64 = 1.380_649e-23 * 300.15 / 1.602_176_634e-19;
    for amplitude in [5e-6, 10e-6] {
        let deck = format!(
            "I1 0 junction DC 1m DISTOF1 {amplitude} -57\n\
             D1 junction 0 DM\n.MODEL DM D(IS=1e-14 N=1)\n\
             .DISTO OCT 2 100 900\n.PRINT DISTO V(junction)\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let results = infer(&mut session, "junction");
        assert_eq!(results.len(), 7);
        let x: f64 = amplitude / (1e-3 + 1e-14);
        for (i, point) in results.iter().enumerate() {
            close(point.frequency, 100. * 2_f64.powf(i as f64 / 2.));
            close(point.second_harmonic_amplitude, VT * x.powi(2) / 4.);
            close(point.third_harmonic_amplitude, VT * x.powi(3) / 12.);
        }
    }
}
