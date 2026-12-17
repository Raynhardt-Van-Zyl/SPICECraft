use super::{compare, ngspice, ACAnalysis, DCAnalysis, SimulationSession};

const BOTH_AREAS: &str = "AD=100p AS=80p M=2.5";
const BOTH_CURRENTS: &str = "IS=1n JS=20";

#[test]
#[ignore = "requires ngspice"]
fn saturation_current_and_density_selection() {
    // With both areas present JS gives 5 and 4 nA after M. If either
    // area is missing or zero both junctions use M × IS = 2.5 nA.
    for (model, instance) in [
        ("IS=1n", ""),
        ("JS=20", BOTH_AREAS),
        (BOTH_CURRENTS, BOTH_AREAS),
        (BOTH_CURRENTS, "M=2.5"),
        (BOTH_CURRENTS, "AD=100p M=2.5"),
        (BOTH_CURRENTS, "AS=80p M=2.5"),
        (BOTH_CURRENTS, "AD=0 AS=80p M=2.5"),
        (BOTH_CURRENTS, "AD=100p AS=0 M=2.5"),
        ("IS=1n JS=0", BOTH_AREAS),
        ("IS=0 JS=20", BOTH_AREAS),
        ("IS=0 JS=20", "AD=100p M=2.5"),
    ] {
        check_body_currents(model, instance, 35, [0.15, 0.1]);
    }
}

#[test]
#[ignore = "requires ngspice"]
fn temperature_dependent_body_currents_and_conductances() {
    for temp in [-40, 27, 100] {
        for model in ["IS=1n", BOTH_CURRENTS] {
            // The drain is weakly reverse biased, the source forward biased.
            check_body_currents(model, BOTH_AREAS, temp, [-0.025, 0.13]);
            // ngspice drops the exponential at −3 VT. Far into reverse
            // bias the smooth Shockley slope is negligible in SPICECraft.
            check_body_currents(model, BOTH_AREAS, temp, [-2.0, -1.8]);
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn current_driven_bulk_bias_and_gain() {
    // Grounding both diffusions puts the two body junctions in parallel.
    // The 1 mA bias requires a nonlinear solve for the substrate voltage.
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        for temp in [-40, 35, 100] {
            let deck = format!(
                "* Current-driven MOS1 substrate\n.TEMP {temp}\nI1 0 out {sign}m AC 1u\n\
                 M1 0 0 0 out MOD W=12u L=2u {BOTH_AREAS}\n\
                 .MODEL MOD {kind}(LEVEL=1 VTO={sign} KP=100u TNOM=35 JS=.05)\n"
            );
            let session = SimulationSession::from_netlist(&deck).unwrap();
            let circuit = session.circuit();
            let out = circuit.get_node_index("out").unwrap() - 1;
            let dc = DCAnalysis::new().run(circuit).unwrap();
            let ac = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap();
            let [bias, response] =
                ngspice(&deck, "op\nac lin 1 1k 1k", ["op1.out", "real(v(out))"]);
            let label = format!("{kind} substrate at {temp} °C");
            compare(&format!("{label} DC V"), dc[out], bias, 1e-6, 0.0);
            compare(
                &format!("{label} AC V"),
                ac[0].voltages[out].re,
                response,
                0.0,
                1e-6,
            );
        }
    }
}

fn check_body_currents(model: &str, instance: &str, temp: i32, [bd, bs]: [f64; 2]) {
    for (kind, sign) in [("NMOS", 1.0), ("PMOS", -1.0)] {
        // An ideal source at each diffusion holds the channel in cutoff.
        // A unit bulk drive gives the two conductances and their signed sum.
        let vd = -sign * bd;
        let vs = -sign * bs;
        let deck = format!(
            "* MOS1 body current\n.TEMP {temp}\nVd d 0 {vd}\nVs s 0 {vs}\nVb b 0 DC 0 AC 1\n\
             M1 d 0 s b MOD W=12u L=2u {instance}\n\
             .MODEL MOD {kind}(LEVEL=1 VTO={sign} KP=100u TNOM=35 {model})\n"
        );
        let session = SimulationSession::from_netlist(&deck).unwrap();
        let circuit = session.circuit();
        let (_, state) = DCAnalysis::new().operating_point_state(circuit).unwrap();
        let ac = ACAnalysis::new(1e3, 1e3, 1).run(circuit).unwrap();
        let reference = ngspice(
            &deck,
            "option gmin=1e-30\nop\nac lin 1 1k 1k",
            [
                "op1.vd#branch",
                "real(i(Vd))",
                "op1.vs#branch",
                "real(i(Vs))",
                "op1.vb#branch",
                "real(i(Vb))",
            ],
        );
        let label = format!("{kind} {model} {instance} Vd={vd} Vs={vs} at {temp} °C");
        let probes = [("vd", vd, 0.), ("vs", vs, 0.), ("vb", 0., 1.)];
        for ((branch, dc_v, ac_v), &[i, g]) in probes.into_iter().zip(reference.as_chunks::<2>().0)
        {
            // Remove the current drawn by SPICECraft's 1 pS node shunts.
            // Cold reverse leakage can be much smaller than the shunt current.
            let current = state.branch_currents[branch] + 1e-12 * dc_v;
            let conductance = ac[0].branch_currents[branch].re + 1e-12 * ac_v;
            compare(&format!("{label} I({branch}) A"), current, i, 1e-21, 1e-5);
            compare(
                &format!("{label} G({branch}) S"),
                conductance,
                g,
                1e-21,
                1e-5,
            );
        }
    }
}
