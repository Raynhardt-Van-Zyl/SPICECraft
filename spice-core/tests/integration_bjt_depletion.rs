use spice_core::{
    analysis::{ACAnalysis, TransientAnalysis},
    parser::parse_netlist,
    solver::IntegrationMethod,
};
use std::f64::consts::TAU;

// A very small saturation current isolates the displacement current even at
// the most forward-biased point (0.55 V). The collector ramp crosses VJC.
const MODEL: &str = "IS=1e-25 CJE=2n VJE=0.8 MJE=0.5 CJC=3n VJC=0.4 MJC=1 FC=0.4 TF=0 TR=0";
const FC: f64 = 0.4;
const POLARITIES: [(&str, f64); 2] = [("NPN", 1.), ("PNP", -1.)];

struct Junction {
    c0: f64,
    vj: f64,
    m: f64,
}

const BE: Junction = Junction {
    c0: 2e-9,
    vj: 0.8,
    m: 0.5,
};
const BC: Junction = Junction {
    c0: 3e-9,
    vj: 0.4,
    m: 1.,
};

impl Junction {
    // All reference voltages are positive in the forward direction.
    fn capacitance(&self, u: f64) -> f64 {
        let knee = FC * self.vj;
        if u < knee {
            self.c0 / (1. - u / self.vj).powf(self.m)
        } else {
            let at_knee = self.c0 / (1. - FC).powf(self.m);
            let slope = self.m * at_knee / (self.vj - knee);
            at_knee + slope * (u - knee)
        }
    }

    fn charge(&self, u: f64) -> f64 {
        let knee = FC * self.vj;
        let end = u.min(knee);
        // Exact primitives for an abrupt junction and the logarithmic limit.
        let q = match self.m {
            0.5 => 2. * self.c0 * end / (1. + (1. - end / self.vj).sqrt()),
            1.0 => self.c0 * self.vj * (self.vj / (self.vj - end)).ln(),
            _ => unreachable!(),
        };
        // The linear extension contributes the area of a trapezoid.
        q + (u - end) * (self.capacitance(end) + self.capacitance(u)) / 2.
    }
}

#[test]
fn ac_currents_follow_differential_capacitance_at_each_bias() {
    let frequency = 1e6;
    let omega = TAU * frequency;
    for (kind, sign) in POLARITIES {
        for (be, bc) in [(-0.35, 0.45), (0., -0.2), (0.32, 0.16), (0.55, 0.1)] {
            let circuit = parse_netlist(&format!(
                "Vb b 0 DC 0 AC 2\nVe e 0 DC {} AC 1\nVc c 0 DC {} AC 4\n\
                 Q1 c b e 0 QMOD\n.MODEL QMOD {kind}({MODEL})\n",
                -sign * be,
                -sign * bc
            ))
            .unwrap();
            let samples = ACAnalysis::new(frequency, frequency, 1)
                .run(&circuit)
                .unwrap();
            // Source branch currents are positive into the voltage sources.
            // The AC junction voltages are +1 and -2 V respectively.
            let ie = omega * BE.capacitance(be);
            let ic = -2. * omega * BC.capacitance(bc);
            for (source, expected) in [("ve", ie), ("vc", ic), ("vb", -ie - ic)] {
                let measured = samples[0].branch_currents[source].im;
                assert!(
                    (measured - expected).abs() < 1e-10,
                    "{kind} at {be}, {bc} V, Im I({source}): {measured} vs {expected}"
                );
            }
        }
    }
}

#[test]
fn default_grading_and_potential_match_explicit_junction_parameters() {
    // With VJ = 0.75 V, M = 0.33 and FC = 0.5, reverse bias of one
    // junction potential gives C0 / 2^M. Forward bias of 0.5 V reaches
    // 0.125 V past the knee, adding M/3 of the knee capacitance.
    let frequency = 1e6;
    let factor = 2_f64.powf(0.33);
    let reverse = 1. / factor;
    let forward = factor * (1. + 0.33 / 3.);
    for parameters in ["", "PE=0.75 PC=0.75 ME=0.33 MC=0.33 FC=0.5"] {
        for (ve, vc, ce, cc) in [
            (0.75, -0.5, reverse, forward),
            (-0.5, 0.75, forward, reverse),
        ] {
            let circuit = parse_netlist(&format!(
                "Ve e 0 DC {ve} AC 1\nVc c 0 DC {vc} AC 1\nQ1 c 0 e QN\n\
                 .MODEL QN NPN(CJE=2n CJC=3n {parameters} TF=0 TR=0)\n"
            ))
            .unwrap();
            let ac = ACAnalysis::new(frequency, frequency, 1)
                .run(&circuit)
                .unwrap();
            for (source, expected) in [("ve", 2e-9 * ce), ("vc", 3e-9 * cc)] {
                let measured = -ac[0].branch_currents[source].im / (TAU * frequency);
                assert!(
                    (measured - expected).abs() < 1e-17,
                    "{source} {measured} vs {expected} F"
                );
            }
        }
    }
}

#[test]
fn junction_parameters_require_positive_potentials_and_bounded_grading_and_cutoff() {
    let parse = |params| {
        parse_netlist(&format!(
            "Q1 c b 0 QN\n.MODEL QN NPN(CJE=2n CJC=3n {params} TF=0 TR=0)\n"
        ))
    };
    for params in [
        "VJE=0",
        "VJC=-0.5",
        "PE=-1",
        "VJE=-.01 CJE=1p TNOM=100",
        "PC=0",
        "MJE=-0.1",
        "MJC=1.01",
        "ME=1.1",
        "MC=-1",
        "FC=-0.1",
        "FC=1",
        "FC=1.2",
    ] {
        assert!(parse(params).is_err(), "accepted {params}");
    }
    parse("VJE=0.8 VJC=0.6 MJE=0 MJC=1 FC=0").unwrap();
    parse("PE=0.8 PC=0.6 ME=1 MC=0 FC=0.999").unwrap();
}

#[test]
fn transient_source_currents_recover_junction_charge_on_both_ramp_directions() {
    for (kind, sign) in POLARITIES {
        // Ground the base and use 1 kΩ transresistance sources as ammeters.
        // Both ramps start and end with zero stored charge. Off-grid corners
        // deliberately change the step size and reverse the current.
        let circuit = parse_netlist(&format!(
            "Ve e 0 PWL(0 0 0.73u {} 2.1u {} 3.6u 0)\n\
             Vc c 0 PWL(0 0 1.27u {} 2.85u {} 3.6u 0)\n\
             He ie 0 Ve 1k\nHc ic 0 Vc 1k\n\
             Q1 c 0 e 0 QMOD\n.MODEL QMOD {kind}({MODEL})\n",
            sign * 0.25,
            -sign * 0.55,
            -sign * 0.45,
            sign * 0.35
        ))
        .unwrap();
        let col = |name| circuit.get_node_index(name).unwrap() - 1;
        for method in [
            IntegrationMethod::BackwardEuler,
            IntegrationMethod::Trapezoidal,
            IntegrationMethod::Gear,
        ] {
            let mut analysis = TransientAnalysis::new(3.6e-6, 1e-7).with_method(method);
            analysis.timestep_controller.min_timestep = 1e-7;
            analysis.timestep_controller.max_timestep = 1e-7;
            let trace = analysis.run(&circuit).unwrap();
            assert!(trace.time_points.windows(2).any(|t| t[1] - t[0] < 5e-8));
            for (node, meter, junction) in [("e", "ie", BE), ("c", "ic", BC)] {
                let bias = || trace.voltages.iter().map(|row| -sign * row[col(node)]);
                assert!(bias().any(|u| u < -0.2));
                assert!(bias().any(|u| u > 0.4));
                assert!(bias().next_back().unwrap().abs() < 1e-12);
                let mut charge = 0.;
                let mut prev_i = 0.;
                let mut prev_mean = 0.;
                let mut prev_dt = 0.;
                for (t, rows) in trace.time_points.windows(2).zip(trace.voltages.windows(2)) {
                    let dt = t[1] - t[0];
                    let v = &rows[1];
                    let i = sign * v[col(meter)] / 1e3;
                    // Recover each interval's mean current. In BDF2 the
                    // endpoint derivative extrapolates two secant slopes.
                    // Startup and excessive step growth use backward Euler.
                    // Three steps after a source corner estimate the current on
                    // its right side from the charge of a half and a whole step.
                    let after_corner = [0.73e-6, 1.27e-6, 2.1e-6, 2.85e-6]
                        .iter()
                        .any(|corner| (-1e-12..2.5e-7).contains(&(t[0] - corner)));
                    let [u0, u1] = [0, 1].map(|n: usize| -sign * rows[n][col(node)]);
                    let mean = match method {
                        IntegrationMethod::BackwardEuler => i,
                        _ if after_corner => {
                            let [start, middle, end] =
                                [u0, 0.5 * (u0 + u1), u1].map(|u| junction.charge(u));
                            let near = (middle - start) / (0.5 * dt);
                            let far = (end - start) / dt;
                            (i + 2. * near - far) / 2.
                        }
                        IntegrationMethod::Trapezoidal if prev_dt > 0. => (i + prev_i) / 2.,
                        IntegrationMethod::Gear if dt <= 2. * prev_dt => {
                            let w = dt / (dt + prev_dt);
                            (i + w * prev_mean) / (1. + w)
                        }
                        _ => i,
                    };
                    charge += mean * dt;
                    let expected = junction.charge(-sign * v[col(node)]);
                    // The 1 pS node shunt integrates to less than 2 aC here.
                    assert!(
                        (charge - expected).abs() < 1e-16,
                        "{kind} {method:?} {node} at {} s: {charge} vs {expected} C",
                        t[1]
                    );
                    prev_i = i;
                    prev_mean = mean;
                    prev_dt = dt;
                }
            }
        }
    }
}
