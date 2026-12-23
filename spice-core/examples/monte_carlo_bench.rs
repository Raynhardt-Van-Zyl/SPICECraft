//! Checked release benchmark. See benchmarks/README.md for the protocol.
use spice_core::{
    analysis::{MonteCarloAnalysis, SeededMonteCarloResult},
    engine::SimulationSession,
    parser::parse_prepared_netlist,
    Result, SpicError,
};
use std::{fmt::Write, time::Instant};

const SEED: u64 = 42;
const TOLERANCE: f64 = 0.05;
const WORKERS: [usize; 3] = [1, 2, 4];

fn ladder(nodes: usize) -> String {
    let mut deck = String::from("I1 0 n1 1m\n");
    for i in 1..nodes {
        writeln!(deck, "R{i} n{i} n{} 1k", i + 1).unwrap();
    }
    writeln!(deck, "R{nodes} n{nodes} 0 1k").unwrap();
    deck
}

// Walk the reference SplitMix64 stream sequentially. Each trial first draws
// the source, then the series resistors in input-to-ground order.
fn check_ladder(nodes: usize, result: &SeededMonteCarloResult) {
    let mut state = SEED;
    let mut draw = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let u = ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64;
        1. + TOLERANCE * (2. * u - 1.)
    };
    let mut resistors = vec![0.; nodes];
    for (trial, &actual) in result.voltages.iter().enumerate() {
        let current = 1e-3 * draw();
        resistors.fill_with(|| 1e3 * draw());
        // Reduce the ladder from ground to input including the 1 pS node shunts.
        let resistance = resistors
            .iter()
            .rev()
            .fold(0., |tail, &r| (1e-12 + (r + tail).recip()).recip());
        let expected = current * resistance;
        assert!(
            (actual - expected).abs() <= 1e-10 * expected.abs(),
            "{nodes} nodes, trial {trial}: {actual} V vs {expected} V"
        );
    }
}

fn check_first_error() -> Result<()> {
    let mut session = SimulationSession::from_netlist("V1 in 0 10\nRup in out 1k\nRdown out 0 1k")?;
    // Trial 1 draws negative Rdown, then trial 2 draws negative Rup.
    let study = MonteCarloAnalysis::new().with_runs(17).with_tolerance(2.);
    let mut serial = None;
    for workers in WORKERS {
        session.set_sweep_workers(workers)?;
        let error = session
            .run_seeded_monte_carlo(&study, "out", None, 26)
            .unwrap_err();
        assert!(
            matches!(&error, SpicError::Analysis(m) if m.contains("reverses the sign") && m.contains("Rdown")),
            "{error}"
        );
        assert_eq!(
            serial.get_or_insert_with(|| error.to_string()),
            &error.to_string()
        );
    }
    Ok(())
}

fn median(data: &[f64]) -> f64 {
    let mut sorted = data.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    (sorted[(sorted.len() - 1) / 2] + sorted[mid]) / 2.
}

fn measure(nodes: usize, runs: usize, rounds: usize, table: &mut String) -> Result<()> {
    let prepared = parse_prepared_netlist(&ladder(nodes))?.without_source_text();
    let mut sessions = Vec::new();
    for workers in WORKERS {
        let mut session = SimulationSession::from_prepared(prepared.clone())?;
        session.set_sweep_workers(workers)?;
        sessions.push(session);
    }
    let study = MonteCarloAnalysis::new()
        .with_runs(runs)
        .with_tolerance(TOLERANCE);
    let mut times = [vec![], vec![], vec![]];
    let mut reference: Option<SeededMonteCarloResult> = None;
    for round in 0..=rounds {
        for offset in 0..WORKERS.len() {
            let i = (round + offset) % WORKERS.len();
            let session = &mut sessions[i];
            let start = Instant::now();
            let result = session.run_seeded_monte_carlo(&study, "n1", Some(nodes as f64), SEED)?;
            let elapsed_ms = start.elapsed().as_secs_f64() * 1e3;
            assert_eq!(result.voltages.len(), runs);
            if let Some(serial) = &reference {
                for (trial, (&v, &expected)) in
                    result.voltages.iter().zip(&serial.voltages).enumerate()
                {
                    assert_eq!(v.to_bits(), expected.to_bits(),
                        "{nodes} nodes, {} workers, round {round}, trial {trial}: {v} V vs {expected} V", WORKERS[i]);
                }
                assert_eq!(result.summary, serial.summary);
            } else {
                check_ladder(nodes, &result);
                reference = Some(result);
            }
            if round != 0 {
                times[i].push(elapsed_ms);
            }
        }
    }
    if rounds > 0 {
        let baseline = median(&times[0]);
        for (workers, samples) in WORKERS.into_iter().zip(times) {
            let ms = median(&samples);
            let deviations: Vec<_> = samples.iter().map(|s| (s - ms).abs()).collect();
            writeln!(
                table,
                "| {nodes} | {runs} | {workers} | {ms:.3} | {:.3} | {:.2}× |",
                median(&deviations),
                baseline / ms
            )
            .unwrap();
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let smoke = args == ["--smoke"];
    assert!(smoke || args.is_empty(), "expected no arguments or --smoke");
    assert!(smoke || !cfg!(debug_assertions), "use --release for timing");
    check_first_error()?;
    let mut table = String::new();
    for (nodes, runs) in [(4, 4099), (48, 513), (192, 127)] {
        if smoke {
            measure(nodes, 7, 0, &mut table)?;
        } else {
            measure(nodes, runs, 6, &mut table)?;
        }
    }
    if smoke {
        println!("Seeded Monte Carlo checks passed.");
    } else {
        println!("| Nodes | Trials | Workers | Median ms | MAD ms | Speedup |");
        println!("| ---: | ---: | ---: | ---: | ---: | ---: |");
        print!("{table}");
    }
    Ok(())
}
