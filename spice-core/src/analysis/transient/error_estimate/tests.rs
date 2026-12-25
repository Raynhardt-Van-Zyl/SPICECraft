//! Compare the estimate of each step with its true local error. That is the
//! distance from the exact curve through the sample before the step.
use super::*;
use crate::parser::parse_netlist;
use IntegrationMethod::{BackwardEuler, Gear, Trapezoidal};

/// Growing and shrinking steps, in units of the first one.
const PATTERN: [f64; 12] = [1.0, 1.4, 2.0, 2.0, 1.2, 0.7, 0.5, 0.5, 0.9, 1.6, 1.6, 1.0];

#[derive(Clone)]
struct Run<'a> {
    circuit: &'a Circuit,
    state: ElementState,
    solution: DVector<f64>,
}

impl<'a> Run<'a> {
    fn new(circuit: &'a Circuit, method: IntegrationMethod) -> Self {
        let startup = TransientStartup::UseInitialConditions;
        let (solution, mut state) = startup.initialize(circuit, true).unwrap();
        state.integration.method = method;
        TransientAnalysis::update_device_state(circuit, &solution, 1.0, &mut state, true).unwrap();
        state.integration.forget_initial_charge();
        Self {
            circuit,
            state,
            solution,
        }
    }

    fn step(&mut self, h: f64) {
        self.state.time += h;
        let trial = TransientAnalysis::solve_nonlinear_step(self.circuit, h, &self.state);
        (self.solution, self.state) = trial.unwrap();
        TransientAnalysis::update_device_state(
            self.circuit,
            &self.solution,
            h,
            &mut self.state,
            false,
        )
        .unwrap();
    }

    /// Capacitor voltages, inductor currents and diode charges.
    fn values(&self) -> Vec<f64> {
        let node = |id| TransientAnalysis::node_voltage(&self.solution, id);
        let elements = self.circuit.elements().iter().enumerate();
        let values = elements.filter_map(|(id, element)| {
            let device = element.as_any();
            if let Some(c) = device.downcast_ref::<Capacitor>() {
                Some(node(c.node_p) - node(c.node_n))
            } else if let Some(l) = device.downcast_ref::<Inductor>() {
                Some(self.state.branch_currents[&l.name.to_ascii_lowercase()])
            } else {
                device.downcast_ref::<Diode>()?;
                Some(self.state.integration.charge(CapacitorKey::Diode(id)).0)
            }
        });
        values.collect()
    }

    /// Give Gear an older sample on the exact curve through the last one.
    fn replace_older(&mut self, length: f64, older: Vec<f64>) {
        for values in [older, self.values()] {
            let mut values = values.into_iter();
            for (id, element) in self.circuit.elements().iter().enumerate() {
                let integration = &mut self.state.integration;
                if let Some(c) = element.as_any().downcast_ref::<Capacitor>() {
                    let key = CapacitorKey::Discrete(id);
                    integration.accept_capacitor(key, c.value, length, values.next().unwrap());
                } else if let Some(l) = element.as_any().downcast_ref::<Inductor>() {
                    integration.accept_inductor(&l.name, values.next().unwrap(), 0.0);
                }
            }
        }
        self.state.integration.accept_step(length);
    }
}

/// Run with the steps of `PATTERN` and compare each estimate with the errors
/// that `curve(run, h)` gives. It returns the exact values a time `h` after
/// the last sample. An estimate may differ by `part` of the largest error
/// within three steps.
fn compare(
    deck: &str,
    method: IntegrationMethod,
    first: f64,
    part: f64,
    curve: impl Fn(&Run<'_>, f64) -> Vec<f64>,
) {
    let circuit = parse_netlist(deck).unwrap();
    let mut run = Run::new(&circuit, method);
    let mut estimate = ErrorEstimate::new(&circuit, 1e-3, &run.solution, &run.state);
    // For each step its end and the true errors of each value.
    let mut errors: Vec<(f64, [Vec<f64>; 2])> = Vec::new();
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut length = 0.0;
    for scale in PATTERN.into_iter().cycle().take(36) {
        let start = run.state.time;
        let h = start + scale * first - start;
        let error = run.state.integration.local_error(h);
        let mut trial = run.clone();
        if !error.first_order && method == Gear {
            let older = curve(&run, -length);
            trial.replace_older(length, older);
        }
        trial.step(h);
        let before = run.values();
        let difference = |a: Vec<f64>, b: Vec<f64>| -> Vec<f64> {
            a.into_iter().zip(b).map(|(a, b)| (a - b).abs()).collect()
        };
        let integration = difference(trial.values(), curve(&run, h));
        let last = run.clone();
        estimate.prepare(&circuit, h, &run.state, true);
        run.step(h);
        // The curve through both samples, against the straight line.
        let after = run.values();
        let end = curve(&last, h);
        let mut line = vec![0.0; before.len()];
        for i in 1..20 {
            let along = f64::from(i) / 20.0;
            for (n, value) in curve(&last, along * h).into_iter().enumerate() {
                let bend = value - before[n] - along * (end[n] - before[n]);
                line[n] = f64::max(line[n], bend.abs());
            }
        }
        assert_eq!(after.len(), before.len());
        errors.push((run.state.time, [integration, line]));

        let mut counts = TransientStepCounts::default();
        let sample = (&run.solution, &run.state);
        estimate.accept(
            [start, run.state.time],
            error,
            Edge::None,
            sample,
            &mut counts,
        );
        for (i, step) in estimate.steps.iter().enumerate() {
            for (kind, checked) in [step.integration_checked, step.line_checked]
                .into_iter()
                .enumerate()
            {
                if checked && seen.insert((kind, step.end.to_bits())) {
                    for (n, quantity) in estimate.quantities[..before.len()].iter().enumerate() {
                        let error = match kind {
                            0 => quantity.integration_error(&estimate.steps, i),
                            _ => quantity.line_error(&estimate.steps, i),
                        };
                        found.push((kind, step.end, n, error));
                    }
                }
            }
        }
        length = h;
    }
    // Only the last step has no later sample.
    assert!(seen.len() >= 2 * errors.len() - 1, "{} checks", seen.len());
    for (kind, time, n, estimate) in found {
        let i = errors.iter().position(|e| e.0 == time).unwrap();
        let near = &errors[i.saturating_sub(3)..(i + 4).min(errors.len())];
        let scale = near.iter().map(|e| e.1[kind][n]).fold(0.0, f64::max);
        let error = errors[i].1[kind][n];
        assert!(
            (estimate - error).abs() < part * scale,
            "{method:?}, kind {kind}, value {n}, step {i}: {estimate:e}, true {error:e}, \
             largest nearby {scale:e}"
        );
    }
}

/// A sample of `V1 a 0`, `C1 a 0`, `L1 a 0` and `D1 a 0` with this voltage.
fn sample(state: &mut ElementState, volts: f64) -> DVector<f64> {
    state.node_voltages.insert(1, volts);
    state.branch_currents.insert("l1".into(), volts);
    DVector::from_element(1, volts)
}

/// Begin with the initial sample, without private steps.
fn begin<'a>(circuit: &'a Circuit, state: &mut ElementState) -> ErrorEstimate<'a> {
    let solution = sample(state, 0.0);
    let mut estimate = ErrorEstimate::new(circuit, 1e-3, &solution, state);
    estimate.begins = false;
    estimate
}

fn accept(
    estimate: &mut ErrorEstimate<'_>,
    times: [f64; 2],
    edge: Edge,
    volts: f64,
) -> TransientStepCounts {
    let mut state = ElementState::new();
    let solution = sample(&mut state, volts);
    let mut counts = TransientStepCounts::default();
    let error = LocalError {
        first_order: true,
        factor: (times[1] - times[0]).powi(2) / 2.0,
    };
    estimate.accept(times, error, edge, (&solution, &state), &mut counts);
    counts
}

#[test]
fn the_limit_forgets_old_extremes_and_uses_the_present_capacitance() {
    let model =
        "V1 a 0 0\nC1 a 0 1u\nL1 a 0 1\nD1 a 0 DM\n.model DM D(IS=1e-30 CJO=1p M=0.5 VJ=1)\n";
    let circuit = parse_netlist(model).unwrap();
    let mut state = ElementState::new();
    let mut estimate = begin(&circuit, &mut state);
    let limits = |estimate: &ErrorEstimate<'_>, samples| -> Vec<f64> {
        let quantities = estimate.quantities.iter();
        quantities.map(|q| q.limit(1e-3, 1e-6, samples)).collect()
    };
    // At 0 V the diode has 1 pF, and at -3 V 0.5 pF. 1 pA for 1 us adds 1e-18 C.
    for (step, volts, range, capacitance) in [
        (0, 0.0, 0.0, 1e-12),
        (1, -3.0, 3.0 * (-0.02_f64).exp(), 0.5e-12),
        (50, -3.0, 3.0 * (-1.0_f64).exp(), 0.5e-12),
        (51, 0.0, 3.0 * (-0.02_f64).exp(), 1e-12),
    ] {
        let mut time = estimate.last;
        while time < f64::from(step) {
            let level = if step == 50 { -3.0 } else { volts };
            accept(&mut estimate, [time, time + 1.0], Edge::None, level);
            time += 1.0;
        }
        let [capacitor, inductor, diode, node] = limits(&estimate, 1)[..] else {
            unreachable!()
        };
        let volts_limit = 1e-3 * range + 1e-6;
        for (limit, expected) in [
            (capacitor, volts_limit),
            (node, volts_limit),
            (inductor, 1e-3 * range + 1e-9),
            (diode, capacitance * volts_limit + 1e-18),
        ] {
            assert!(
                (limit / expected - 1.0).abs() < 1e-9,
                "{step}: {limit:e} {expected:e}"
            );
        }
        if step == 1 {
            // The first sample had the larger capacitance.
            let limit = limits(&estimate, 2)[2];
            assert!((limit / (1e-12 * volts_limit + 1e-18) - 1.0).abs() < 1e-9);
        }
    }
}

#[test]
fn a_new_history_begins_after_an_edge_or_a_withdrawn_sample() {
    let circuit = parse_netlist("V1 a 0 0\nL1 a 0 1\n").unwrap();
    let mut state = ElementState::new();
    // The line bends in the third step only, which follows the edge.
    for (edge, expected) in [
        (Edge::None, [true, true, true]),
        // Without a private step, the first step after an edge has no start.
        (Edge::Corner, [false, false, true]),
        (Edge::Jump, [false, false, true]),
    ] {
        let mut estimate = begin(&circuit, &mut state);
        accept(&mut estimate, [0.0, 1.0], Edge::None, 1.0);
        accept(&mut estimate, [1.0, 2.0], edge, 2.0);
        let checked = [(3.0, 5.0), (4.0, 9.0), (5.0, 14.0)].map(|(time, volts)| {
            let counts = accept(&mut estimate, [time - 1.0, time], Edge::None, volts);
            counts.line_error.is_some()
        });
        assert_eq!(checked, expected);
    }

    let mut estimate = begin(&circuit, &mut state);
    accept(&mut estimate, [0.0, 1.0], Edge::None, 1.0);
    accept(&mut estimate, [1.0, 2.0], Edge::None, 2.0);
    // The run goes on from the last sample, and then from the one before it.
    for (time, begins) in [(2.0, false), (1.0, true)] {
        state.time = time;
        estimate.prepare(&circuit, 1.0, &state, false);
        assert_eq!(estimate.begins, begins);
    }
}

#[test]
fn a_step_as_short_as_the_clock_after_an_edge_is_not_checked() {
    let circuit = parse_netlist("V1 a 0 0\nR1 a 0 1\n").unwrap();
    let mut state = ElementState::new();
    let spacing = f64::EPSILON;
    for (steps, checked) in [(1.0, false), (2.0, false), (4.0, true)] {
        let mut estimate = begin(&circuit, &mut state);
        estimate.last = 1.0;
        estimate.begins = true;
        state.time = 1.0;
        let middle = 1.0 + steps * spacing;
        estimate.prepare(&circuit, middle - 1.0, &state, false);
        accept(&mut estimate, [1.0, middle], Edge::None, 1.0);
        let counts = accept(&mut estimate, [middle, 2.0], Edge::None, 0.0);
        assert_eq!(counts.line_error.is_some(), checked, "{steps}");
        assert_eq!(estimate.steps.len(), 1 + usize::from(checked));
    }
}

#[test]
fn a_diode_without_storage_has_no_charge_to_check() {
    for (model, charges) in [
        ("IS=1e-14", 0),
        ("IS=1e-14 CJO=1p", 1),
        ("IS=1e-14 TT=1n", 1),
    ] {
        let deck = format!("V1 a 0 0\nD1 a 0 DM\n.model DM D({model})\n");
        let circuit = parse_netlist(&deck).unwrap();
        let estimate = begin(&circuit, &mut ElementState::new());
        assert_eq!(estimate.quantities.len(), 1 + charges, "{model}");
    }
}

#[test]
fn the_sample_of_a_jump_is_not_in_the_recent_range() {
    let circuit = parse_netlist("V1 a 0 0\n").unwrap();
    let mut state = ElementState::new();
    let mut estimate = begin(&circuit, &mut state);
    accept(&mut estimate, [0.0, 1.0], Edge::Jump, 1e6);
    accept(&mut estimate, [1.0, 2.0], Edge::None, 5.0);
    let limit = estimate.quantities[0].limit(1e-3, 1.0, 1);
    assert!((4e-3..6e-3).contains(&limit), "{limit}");
}

#[test]
fn the_line_error_of_a_node_does_not_depend_on_the_method() {
    let circuit = parse_netlist("V1 a 0 0\n").unwrap();
    let mut state = ElementState::new();
    let mut estimate = begin(&circuit, &mut state);
    // A source with the voltage t^2, in Euler steps of 1 s and 3 s.
    accept(&mut estimate, [0.0, 1.0], Edge::None, 1.0);
    accept(&mut estimate, [1.0, 4.0], Edge::None, 16.0);
    let errors = [0, 1].map(|i| estimate.quantities[0].line_error(&estimate.steps, i));
    assert_eq!(errors, [2.25, 0.25]);
}

#[test]
fn a_step_above_both_limits_counts_once() {
    let circuit = parse_netlist("V1 a 0 0\nC1 a 0 1u\n").unwrap();
    let mut state = ElementState::new();
    let mut estimate = begin(&circuit, &mut state);
    let mut counts = TransientStepCounts::default();
    let error = LocalError {
        first_order: false,
        factor: 1.0 / 12.0,
    };
    // The voltage t^3. Two steps check the lines, and three the integration.
    for (time, lines, steps) in [(1.0, false, 0), (2.0, true, 2), (3.0, true, 3)] {
        let solution = sample(&mut state, time * time * time);
        let sample = (&solution, &state);
        estimate.accept([time - 1.0, time], error, Edge::None, sample, &mut counts);
        assert_eq!(counts.line_error.is_some(), lines);
        assert_eq!(counts.integration_error.is_some(), steps == 3);
        assert_eq!(counts.steps_above_limit, steps);
    }
}

const METHODS: [IntegrationMethod; 3] = [BackwardEuler, Trapezoidal, Gear];

#[test]
fn a_charging_capacitor_and_inductor_have_the_estimated_errors() {
    // Both have a time constant of 1 ms and settle at 1 V and 1 mA.
    let curve = |run: &Run<'_>, h: f64| {
        let settled = [1.0, 1e-3];
        let values = run.values().into_iter().zip(settled);
        values
            .map(|(x, end)| end + (x - end) * (-h / 1e-3).exp())
            .collect()
    };
    let deck = "V1 a 0 1\nR1 a b 1k\nC1 b 0 1u\nR2 a c 1k\nL1 c 0 1\n";
    for method in METHODS {
        compare(deck, method, 20e-6, 0.35, curve);
        compare(deck, method, 60e-6, 0.5, curve);
    }
}

#[test]
fn a_filtered_sine_has_the_estimated_errors() {
    // 1 kHz into 1 kohm and 100 nF. The free part decays.
    let forced = |time: f64| {
        let angle: f64 = TAU * 1e3 * 1e-4;
        let phase = TAU * 1e3 * time;
        (phase.sin() - angle * phase.cos()) / (1.0 + angle * angle)
    };
    let curve = |run: &Run<'_>, h: f64| {
        let time = run.state.time;
        let free = run.values()[0] - forced(time);
        vec![forced(time + h) + free * (-h / 1e-4).exp()]
    };
    for method in METHODS {
        compare(
            "V1 a 0 SIN(0 1 1k)\nR1 a b 1k\nC1 b 0 100n\n",
            method,
            5e-6,
            0.35,
            curve,
        );
    }
}

#[test]
fn a_ringing_tank_has_the_estimated_errors() {
    // The impedance is 31.6 ohm and the angular frequency 31.6 krad/s.
    let curve = |run: &Run<'_>, h: f64| {
        let impedance = 1e3_f64.sqrt();
        let [current, volts] = run.values()[..] else {
            unreachable!()
        };
        let (sin, cos) = (h * 1e3 * impedance).sin_cos();
        vec![
            current * cos + volts / impedance * sin,
            volts * cos - current * impedance * sin,
        ]
    };
    for method in METHODS {
        compare("L1 a 0 1m\nC1 a 0 1u IC=1\n", method, 1e-6, 0.35, curve);
    }
}

#[test]
fn the_charge_of_a_diode_has_the_estimated_errors() {
    // The diode turns off through 1 kohm. Very small steps from the same
    // sample give the curve.
    let deck = "V1 a 0 -1\nR1 a b 1k\nD1 b 0 DM\n.ic V(b)=0.6\n\
                .model DM D(IS=1e-14 RS=10 CJO=4p TT=5n)\n";
    let curve = |run: &Run<'_>, h: f64| {
        let mut fine = run.clone();
        if fine.state.time == 0.0 {
            // A second-order method needs a rate.
            for i in 0..10 {
                fine.step(h * 1e-6 * f64::from(i + 1));
            }
        }
        fine.state.integration.method = Trapezoidal;
        let rest = run.state.time + h - fine.state.time;
        for _ in 0..100 {
            fine.step(rest / 100.0);
        }
        fine.values()
    };
    for method in [BackwardEuler, Trapezoidal] {
        compare(deck, method, 0.1e-9, 0.5, curve);
    }
}
