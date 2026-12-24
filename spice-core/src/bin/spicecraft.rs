//! Run the analyses of a netlist or a seeded DC study and write CSV or RAW.
#[path = "spicecraft/raw_file.rs"]
mod raw_file;

use raw_file::RawFile;
use spice_core::{
    analysis::{
        dc::{convergence_failure, voltage_source_loop},
        MonteCarloAnalysis, SweepExecutor, TransientStepCounts,
    },
    engine::{AnalysisRequest, DeckAnalysis, SimulationSession},
    export::{
        check_raw_support, write_ac_probe_csv, write_csv, write_raw, write_seeded_trials_csv,
        write_transient_csv_with_counts, write_transient_probe_csv,
        write_transient_probe_csv_with_counts,
    },
    netlist::AnalysisSpec,
    parser::{netlist_warnings, IncludeSources},
    SpicError,
};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    io::{self, BufWriter, Read, Write},
    ops::ControlFlow,
    process::ExitCode,
};

const HELP: &str = "\
Usage: spicecraft [--strict] [--workers N] [--ac-probe EXPR]... <netlist.cir | ->
       spicecraft [--strict] [--workers N] [--tran-min-step SECONDS]
                  [--tran-max-steps N] [--tran-stats] [--tran-probe EXPR]... <netlist.cir | ->
       spicecraft [--strict] [--workers N] [--tran-min-step SECONDS]
                  [--tran-max-steps N] --raw FILE <netlist.cir | ->
       spicecraft [--strict] [--workers N] --monte-carlo NODE --runs N
                  --tolerance FRACTION --seed U64 [--upper-limit VOLTS] <netlist.cir | ->
       spicecraft --strict --include NAME=FILE [--include NAME=FILE]... [OPTIONS] <netlist.cir | ->

Read a UTF-8 SPICE netlist from a file or use - for standard input.
Write the result of the analysis as CSV to standard output.

A deck with several analyses gives one table for each, in the order of the
cards. A line such as '# analysis 2 of 3 (.AC)' precedes each table and an
empty line separates them. A failed analysis has a message on standard error
and no complete table. The later ones still run and the exit status is 1.
If the output cannot be written, the command stops at that table.

Use --raw FILE to write an ASCII RAW file for waveform viewers instead of CSV.
It has one plot for each analysis, in the order of the cards, with the node
voltages and the current of every voltage source, inductor and other branch.
FILE appears or changes only if every analysis succeeds. RAW supports .OP, .DC,
.STEP, .AC, .TRAN, .NOISE, .TF and .PZ. A deck with .MEAS, .FOUR, .SENS or
.DISTO fails before anything runs, and so do the probe, --tran-stats and
Monte Carlo options.

Use --strict to reject unsupported directives, missing models and unsupported
model parameters with source line numbers. Strict mode stops at .END. It
rejects .CONTROL and any .INCLUDE without opening the file it names.
Without --strict the command prints a warning to standard error for each
input that it ignores or guesses, and runs the deck. It still refuses .IF,
.GLOBAL and .CONTROL.

Repeat --include NAME=FILE with --strict to supply the text for .INC and
.INCLUDE cards. NAME is the path the deck uses, relative to the deck and
with '/' separators. It ends at the first '='. A name inside an included
text is relative to that text.
Each FILE comes from this command line. A deck cannot open any other file.

Use --workers N for .AC, .STEP PARAM, .STEP TEMP and seeded Monte Carlo trials
(1 to 256, default 1). Other analyses run serially.

Use --monte-carlo with a node name and an .OP deck (or no analysis).
Set --runs from 1 to 1000000, --tolerance to a nonnegative fraction
(0.05 for ±5%), and --seed to a decimal unsigned 64-bit integer.
--upper-limit marks trials at or below this signed DC voltage as passing.

Repeat --ac-probe EXPR for AC columns such as V(out), VP(out) or IR(V1).
Repeat --tran-probe EXPR for transient V(out), V(in,out) or I(V1).
Use --tran-min-step SECONDS to lower the default minimum step, preserving
the requested TSTEP and maximum. Supply positive seconds such as 1e-13.
Use --tran-stats to print step counts to stderr. Both options work with or
without selected columns. These options apply to each .TRAN or .AC of the
deck, which must have no reports. Use one probe mode at a time.
Use --tran-max-steps N for long runs. A run stops with an error after N accepted
steps (default 100000). It applies to each .TRAN, also with .MEAS or .FOUR.
CSV rows stream in order. A late error can leave partial output.

Supported analyses: .OP (default), .DC, .AC, .TRAN, .TF, .NOISE, .PZ, .SENS, .DISTO,
.STEP PARAM and .STEP TEMP. Use .MEAS with .TRAN, .AC or a single-target .DC sweep.
Use .FOUR with .TRAN and .STEP with .OP.
Use --help for this message or --version for the version.";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let stdout = io::stdout();
    let mut writer = BufWriter::new(stdout.lock());
    let result = match args.as_slice() {
        [arg] if arg == "--help" || arg == "-h" => writeln!(writer, "{HELP}"),
        [arg] if arg == "--version" => writeln!(writer, "spicecraft {}", env!("CARGO_PKG_VERSION")),
        _ => match Request::parse(&args) {
            Ok(request) => simulate(request, &mut writer),
            Err(message) => {
                eprintln!("{message}");
                return ExitCode::from(2);
            }
        },
    };
    match result.and_then(|_| writer.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            print_error(error);
            ExitCode::FAILURE
        }
    }
}

struct Request<'a> {
    input: &'a OsStr,
    strict: bool,
    includes: Vec<(&'a str, &'a str)>,
    workers: usize,
    ac_probes: Vec<&'a str>,
    tran_probes: Vec<&'a str>,
    tran_stats: bool,
    tran_min_step: Option<f64>,
    raw: Option<&'a OsStr>,
    tran_max_steps: Option<usize>,
    study: Option<TrialStudy<'a>>,
}

struct TrialStudy<'a> {
    node: &'a str,
    analysis: MonteCarloAnalysis,
    seed: u64,
    limit: Option<f64>,
}

#[derive(Default)]
struct TrialOptions<'a> {
    node: Option<&'a str>,
    runs: Option<usize>,
    tolerance: Option<f64>,
    seed: Option<u64>,
    limit: Option<f64>,
}

impl<'a> TrialOptions<'a> {
    fn set(&mut self, flag: &str, value: &'a str) -> Result<(), String> {
        let decimal = value.bytes().all(|b| b.is_ascii_digit());
        let number = || value.parse::<f64>().ok().filter(|v| v.is_finite());
        let invalid = || format!("spicecraft: invalid value for {flag}: {value}");
        match flag {
            "--monte-carlo" if self.node.is_none() => self.node = Some(value),
            "--runs" if self.runs.is_none() => {
                // Keep the CLI trial vector bounded to 8 MB. The Rust
                // interface supports studies sized by the caller.
                self.runs = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|n| decimal && (1..=1_000_000).contains(n))
                        .ok_or_else(invalid)?,
                );
            }
            "--seed" if self.seed.is_none() => {
                self.seed = Some(value.parse().ok().filter(|_| decimal).ok_or_else(invalid)?);
            }
            "--tolerance" if self.tolerance.is_none() => {
                self.tolerance = Some(number().filter(|v| *v >= 0.).ok_or_else(invalid)?);
            }
            "--upper-limit" if self.limit.is_none() => {
                self.limit = Some(number().ok_or_else(invalid)?)
            }
            _ => return Err(format!("spicecraft: duplicate option {flag}")),
        }
        Ok(())
    }

    fn finish(self) -> Result<TrialStudy<'a>, String> {
        let (Some(node), Some(runs), Some(tolerance), Some(seed)) =
            (self.node, self.runs, self.tolerance, self.seed)
        else {
            return Err("spicecraft: a seeded study requires --monte-carlo NODE --runs N --tolerance FRACTION --seed U64".into());
        };
        Ok(TrialStudy {
            node,
            analysis: MonteCarloAnalysis::new()
                .with_runs(runs)
                .with_tolerance(tolerance),
            seed,
            limit: self.limit,
        })
    }
}

impl<'a> Request<'a> {
    fn parse(args: &'a [OsString]) -> Result<Self, String> {
        let (input, options) = args.split_last().ok_or(HELP)?;
        // Keep accepting paths that happen to start with a dash.
        let flag = input
            .as_encoded_bytes()
            .split(|&b| b == b'=')
            .next()
            .unwrap_or_default();
        if matches!(input.to_str(), Some("-h" | "--help" | "--version"))
            || matches!(
                flag,
                b"--workers"
                    | b"--strict"
                    | b"--include"
                    | b"--raw"
                    | b"--ac-probe"
                    | b"--tran-probe"
                    | b"--tran-stats"
                    | b"--tran-min-step"
                    | b"--tran-max-steps"
                    | b"--monte-carlo"
                    | b"--runs"
                    | b"--seed"
                    | b"--tolerance"
                    | b"--upper-limit"
            )
        {
            return Err(HELP.into());
        }
        let mut trials = None;
        let mut ac_probes = Vec::new();
        let mut tran_probes = Vec::new();
        let mut tran_stats = false;
        let mut tran_min_step = None;
        let mut tran_max_steps = None;
        let mut strict = false;
        let mut includes = Vec::new();
        let mut raw = None;
        let mut workers = None;
        let mut options = options.iter();
        while let Some(option) = options.next() {
            match option.to_str() {
                Some("--strict") if !strict => strict = true,
                Some("--include") => includes.push(
                    options
                        .next()
                        .and_then(|arg| arg.to_str())
                        .and_then(|binding| binding.split_once('='))
                        .filter(|(name, file)| !name.is_empty() && !file.is_empty())
                        .ok_or("spicecraft: --include requires NAME=FILE")?,
                ),
                Some("--raw") => {
                    if raw.is_some() {
                        return Err("spicecraft: duplicate option --raw".into());
                    }
                    let is_file = |file: &&OsString| {
                        let name = file.as_encoded_bytes();
                        !name.is_empty() && name != b"-" && !name.starts_with(b"--")
                    };
                    let file = options.next().filter(is_file);
                    raw = Some(
                        file.ok_or("spicecraft: --raw requires a file name")?
                            .as_os_str(),
                    );
                }
                Some("--tran-stats") if !tran_stats => tran_stats = true,
                Some("--tran-min-step") => {
                    if tran_min_step.is_some() {
                        return Err("spicecraft: duplicate option --tran-min-step".into());
                    }
                    let seconds = options
                        .next()
                        .and_then(|arg| arg.to_str())
                        .and_then(|value| value.parse::<f64>().ok())
                        .filter(|value| value.is_finite() && *value > 0.)
                        .ok_or("spicecraft: --tran-min-step requires finite positive seconds")?;
                    tran_min_step = Some(seconds);
                }
                Some("--tran-max-steps") => {
                    if tran_max_steps.is_some() {
                        return Err("spicecraft: duplicate option --tran-max-steps".into());
                    }
                    let steps = options
                        .next()
                        .and_then(|arg| arg.to_str())
                        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
                        .and_then(|value| value.parse::<usize>().ok())
                        .filter(|&steps| steps > 0)
                        .ok_or("spicecraft: --tran-max-steps requires a positive integer")?;
                    tran_max_steps = Some(steps);
                }
                Some(flag @ ("--ac-probe" | "--tran-probe")) => {
                    let expr = options
                        .next()
                        .and_then(|arg| arg.to_str())
                        .filter(|expr| !expr.trim().is_empty() && !expr.starts_with("--"))
                        .ok_or_else(|| {
                            format!("spicecraft: {flag} requires an expression such as V(out)")
                        })?;
                    if flag == "--ac-probe" {
                        ac_probes.push(expr);
                    } else {
                        tran_probes.push(expr);
                    }
                }
                Some(
                    flag
                    @ ("--monte-carlo" | "--runs" | "--tolerance" | "--seed" | "--upper-limit"),
                ) => {
                    let value = options
                        .next()
                        .and_then(|arg| arg.to_str())
                        .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                        .ok_or_else(|| format!("spicecraft: {flag} requires a value"))?;
                    trials
                        .get_or_insert_with(TrialOptions::default)
                        .set(flag, value)?;
                }
                Some("--workers") if workers.is_none() => {
                    let count = options.next().ok_or(HELP)?;
                    workers = Some(worker_count(count).ok_or_else(|| {
                        format!(
                            "spicecraft: --workers requires a decimal integer from 1 to {}",
                            SweepExecutor::MAX_WORKERS
                        )
                    })?);
                }
                _ => return Err(HELP.into()),
            }
        }
        if !strict && !includes.is_empty() {
            return Err("spicecraft: --include requires --strict".into());
        }
        if tran_min_step.is_some() && (!ac_probes.is_empty() || trials.is_some()) {
            return Err(
                "spicecraft: --tran-min-step cannot be combined with AC probes or Monte Carlo"
                    .into(),
            );
        }
        if tran_max_steps.is_some() && (!ac_probes.is_empty() || trials.is_some()) {
            return Err(
                "spicecraft: --tran-max-steps cannot be combined with AC probes or Monte Carlo"
                    .into(),
            );
        }
        if tran_stats && (!ac_probes.is_empty() || trials.is_some()) {
            return Err(
                "spicecraft: --tran-stats cannot be combined with AC probes or Monte Carlo".into(),
            );
        }
        if !ac_probes.is_empty() && !tran_probes.is_empty() {
            return Err("spicecraft: cannot combine --ac-probe and --tran-probe".into());
        }
        if trials.is_some() && (!ac_probes.is_empty() || !tran_probes.is_empty()) {
            return Err("spicecraft: Monte Carlo options cannot be combined with probes".into());
        }
        if raw.is_some()
            && (tran_stats || trials.is_some() || !ac_probes.is_empty() || !tran_probes.is_empty())
        {
            return Err(
                "spicecraft: --raw cannot be combined with probes, --tran-stats or Monte Carlo"
                    .into(),
            );
        }
        Ok(Self {
            study: trials.map(TrialOptions::finish).transpose()?,
            input,
            strict,
            includes,
            workers: workers.unwrap_or(1),
            ac_probes,
            tran_probes,
            tran_stats,
            tran_min_step,
            raw,
            tran_max_steps,
        })
    }
}

/// Name a problem on standard error. If that is closed too, the exit status
/// must still show the failure, so this does not panic as `eprintln!` would.
fn print_error(problem: impl std::fmt::Display) {
    let _ = writeln!(io::stderr(), "spicecraft: {problem}");
}

fn worker_count(arg: &OsStr) -> Option<usize> {
    let digits = arg.to_str()?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits
        .parse()
        .ok()
        .filter(|n| (1..=SweepExecutor::MAX_WORKERS).contains(n))
}

fn topology_error(session: &SimulationSession, problem: io::Error) -> io::Error {
    let Some(path) = voltage_source_loop(session.circuit()) else {
        return problem;
    };
    io::Error::other(format!(
        "{problem}. Ideal voltage-source loop {path} (+ follows positive to negative). \
         Check polarities, remove redundant sources or model the actual series impedance."
    ))
}

fn simulation_error(session: &SimulationSession, error: SpicError) -> io::Error {
    match error {
        SpicError::SingularMatrix => topology_error(session, io::Error::other(error)),
        SpicError::ConvergenceFailed { .. } => match convergence_failure(session.circuit()) {
            Some(report) => io::Error::other(format!("{error}. {report}")),
            None => io::Error::other(error),
        },
        _ => io::Error::other(error),
    }
}

/// Probe and step-count writers pass simulation errors through as I/O errors.
fn explain(session: &SimulationSession, error: io::Error) -> io::Error {
    match error.downcast::<SpicError>() {
        Ok(error) => simulation_error(session, error),
        Err(error) => error,
    }
}

fn read_text(path: &OsStr) -> io::Result<String> {
    fs::read_to_string(path).map_err(|error| {
        io::Error::new(error.kind(), format!("{}: {error}", path.to_string_lossy()))
    })
}

fn simulate(request: Request<'_>, writer: &mut impl Write) -> io::Result<()> {
    let (text, source_name) = if request.input == "-" {
        let mut text = String::new();
        io::stdin().lock().read_to_string(&mut text)?;
        (text, "<stdin>".into())
    } else {
        (read_text(request.input)?, request.input.to_string_lossy())
    };
    let mut session = if !request.includes.is_empty() {
        let mut includes = IncludeSources::new();
        for &(name, file) in &request.includes {
            includes
                .insert(name, read_text(OsStr::new(file))?)
                .map_err(io::Error::other)?;
        }
        SimulationSession::from_netlist_strict_with_includes(&text, &source_name, &includes)
    } else if request.strict {
        SimulationSession::from_netlist_strict(&text, &source_name)
    } else {
        let session = SimulationSession::from_netlist(&text);
        if session.is_ok() {
            for warning in netlist_warnings(&text, &source_name) {
                // A closed standard error must not stop the run.
                let _ = writeln!(io::stderr(), "spicecraft: warning: {warning}");
            }
        }
        session
    }
    .map_err(io::Error::other)?;
    if session.circuit().node_count() <= 1 {
        return Err(topology_error(
            &session,
            io::Error::other("netlist has no non-ground nodes"),
        ));
    }
    if session.control_block().is_some() {
        return Err(io::Error::other(
            "the command does not execute .CONTROL blocks",
        ));
    }
    session
        .set_sweep_workers(request.workers)
        .map_err(io::Error::other)?;
    if request.study.is_none() {
        let analyses = session.deck_analyses().map_err(io::Error::other)?;
        if let Some(target) = request.raw {
            return simulate_raw(&request, target, &analyses, &mut session);
        }
        if analyses.len() > 1 {
            return simulate_all(&request, &analyses, &mut session, writer);
        }
    }
    set_step_limits(&request, &mut session)?;
    if let Some(study) = request.study {
        if !matches!(session.analyses(), [] | [AnalysisSpec::OperatingPoint]) {
            return Err(io::Error::other(
                "Monte Carlo requires .OP or no analysis, with no reports or sweeps",
            ));
        }
        let result = session
            .run_seeded_monte_carlo(&study.analysis, study.node, study.limit, study.seed)
            .map_err(|error| simulation_error(&session, error))?;
        return write_seeded_trials_csv(writer, &result);
    }
    write_analysis(&request, None, &mut session, writer)
}

/// Apply `--tran-min-step` to a deck with one analysis.
fn set_step_limits(request: &Request<'_>, session: &mut SimulationSession) -> io::Result<()> {
    if request.tran_min_step.is_some() && !is_plain_transient(session.analyses()) {
        return Err(io::Error::other(
            "--tran-min-step requires one .TRAN analysis and no reports or sweeps",
        ));
    }
    let is_transient = session.analyses().iter().any(|analysis| {
        matches!(
            analysis,
            AnalysisSpec::Transient { .. }
                | AnalysisSpec::TransientWindow { .. }
                | AnalysisSpec::TransientUic { .. }
        )
    });
    if request.tran_max_steps.is_some() && !is_transient {
        return Err(io::Error::other(
            "--tran-max-steps requires a .TRAN analysis",
        ));
    }
    session
        .set_transient_min_step(request.tran_min_step)
        .and_then(|()| session.set_transient_max_steps(request.tran_max_steps))
        .map_err(io::Error::other)
}

fn is_plain_transient(cards: &[AnalysisSpec]) -> bool {
    matches!(
        cards,
        [AnalysisSpec::Transient { .. }
            | AnalysisSpec::TransientWindow { .. }
            | AnalysisSpec::TransientUic { .. }]
    )
}

/// Check the options of a deck that has several analyses. A misplaced one
/// fails before the first result.
fn apply_options(
    request: &Request<'_>,
    analyses: &[DeckAnalysis],
    session: &mut SimulationSession,
) -> io::Result<()> {
    for (option, is_set, directive) in [
        ("--ac-probe", !request.ac_probes.is_empty(), ".AC"),
        ("--tran-probe", !request.tran_probes.is_empty(), ".TRAN"),
        ("--tran-stats", request.tran_stats, ".TRAN"),
        ("--tran-min-step", request.tran_min_step.is_some(), ".TRAN"),
    ] {
        let mut selected = analyses.iter().filter(|a| a.directive() == directive);
        // The reports of a type belong to each of its analyses.
        if is_set && selected.next().is_none_or(|a| a.cards().len() > 1) {
            return Err(io::Error::other(format!(
                "{option} needs {directive} without reports in the deck"
            )));
        }
    }
    if request.tran_max_steps.is_some() && !analyses.iter().any(|a| a.directive() == ".TRAN") {
        return Err(io::Error::other(
            "--tran-max-steps requires a .TRAN analysis",
        ));
    }
    session
        .set_transient_min_step(request.tran_min_step)
        .and_then(|()| session.set_transient_max_steps(request.tran_max_steps))
        .map_err(io::Error::other)
}

/// Run every analysis into one RAW file, or leave no file behind. All of them
/// run even after a failure, so that one attempt names every problem.
fn simulate_raw(
    request: &Request<'_>,
    target: &OsStr,
    analyses: &[DeckAnalysis],
    session: &mut SimulationSession,
) -> io::Result<()> {
    let is_only = analyses.len() == 1;
    for analysis in analyses {
        check_raw_support(analysis.cards()).map_err(|error| {
            if is_only {
                return error;
            }
            io::Error::other(format!("{analysis}: {error}"))
        })?;
    }
    if is_only {
        set_step_limits(request, session)?;
    } else {
        apply_options(request, analyses, session)?;
    }
    let includes = request.includes.iter().map(|&(_, file)| OsStr::new(file));
    let inputs: Vec<_> = includes.chain([request.input]).collect();
    let mut file = RawFile::create(target, &inputs)?;
    let deck_title = session.circuit().name.clone();
    let mut failures = 0;
    let mut problem = None;
    let _ = session
        .visit_analyses(|analysis, session| {
            let title = if is_only {
                deck_title.clone()
            } else {
                format!("{analysis}: {deck_title}")
            };
            if let Err(error) = write_raw(&mut file, session, &title) {
                let error = explain(session, error);
                if is_only || file.is_broken() {
                    problem = Some(error);
                    return Ok(ControlFlow::Break(()));
                }
                failures += 1;
                print_error(format_args!("{analysis}: {error}"));
            }
            Ok(ControlFlow::Continue(()))
        })
        .map_err(io::Error::other)?;
    if failures > 0 {
        if let Some(error) = problem {
            print_error(error);
        }
        return Err(io::Error::other(format!(
            "{failures} of {} analyses failed, {} is not written",
            analyses.len(),
            target.to_string_lossy()
        )));
    }
    match problem {
        Some(error) => Err(error),
        None => file.finish(),
    }
}

/// Run each analysis of a deck that has several, one table after the other.
fn simulate_all(
    request: &Request<'_>,
    analyses: &[DeckAnalysis],
    session: &mut SimulationSession,
    writer: &mut impl Write,
) -> io::Result<()> {
    apply_options(request, analyses, session)?;
    let mut failures = 0;
    let mut has_table = false;
    let mut output = Ok(());
    let _ = session
        .visit_analyses(|analysis, session| {
            let mut table = Table {
                title: Some(analysis),
                follows: has_table,
                writer: &mut *writer,
                is_broken: false,
            };
            let result = write_analysis(request, Some(analysis), session, &mut table);
            has_table |= table.title.is_none();
            if let Err(error) = result {
                if table.is_broken {
                    output = Err(error);
                    return Ok(ControlFlow::Break(()));
                }
                failures += 1;
                print_error(format_args!("{analysis}: {error}"));
            }
            Ok(ControlFlow::Continue(()))
        })
        .map_err(io::Error::other)?;
    if failures == 0 {
        return output;
    }
    // A reader that closes the output early must not hide a failed analysis.
    // Any other output error is a second problem.
    if let Err(error) = output {
        if error.kind() != io::ErrorKind::BrokenPipe {
            print_error(error);
        }
    }
    let count = analyses.len();
    Err(io::Error::other(format!(
        "{failures} of {count} analyses failed"
    )))
}

/// Puts the title before the first byte of a table, so that an analysis that
/// fails before it leaves nothing. Tells a lost output from a failed analysis.
struct Table<'a, W> {
    title: Option<&'a DeckAnalysis>,
    follows: bool,
    writer: &'a mut W,
    is_broken: bool,
}

impl<W: Write> Write for Table<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let title = match self.title.take() {
            Some(title) if self.follows => writeln!(self.writer, "\n# {title}"),
            Some(title) => writeln!(self.writer, "# {title}"),
            None => Ok(()),
        };
        let result = title.and_then(|()| self.writer.write(bytes));
        self.is_broken |= result.is_err();
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        let result = self.writer.flush();
        self.is_broken |= result.is_err();
        result
    }
}

/// Write the only analysis of the session. The deck may have others, then
/// `analysis` names this one and options for another type do not apply.
fn write_analysis(
    request: &Request<'_>,
    analysis: Option<&DeckAnalysis>,
    session: &mut SimulationSession,
    writer: &mut impl Write,
) -> io::Result<()> {
    let applies = |directive| analysis.is_none_or(|a| a.directive() == directive);
    if !request.ac_probes.is_empty() && applies(".AC") {
        return write_ac_probe_csv(writer, session, &request.ac_probes)
            .map_err(|error| explain(session, error));
    }
    if request.tran_stats && applies(".TRAN") {
        let mut counts = TransientStepCounts::default();
        let result = if request.tran_probes.is_empty() {
            write_transient_csv_with_counts(writer, session, &mut counts)
        } else {
            write_transient_probe_csv_with_counts(
                writer,
                session,
                &request.tran_probes,
                &mut counts,
            )
        }
        .map_err(|error| explain(session, error));
        // Publish actual work even after a late failure. Invalid probes and
        // analyses fail before integration and have no step data to report.
        if result.is_ok() || counts.attempted != 0 {
            let mut stderr = io::stderr().lock();
            let report = match analysis {
                Some(analysis) => write!(stderr, "{analysis}: "),
                None => Ok(()),
            }
            .and_then(|()| write_step_counts(&mut stderr, &counts));
            result.and(report)
        } else {
            result
        }
    } else if !request.tran_probes.is_empty() && applies(".TRAN") {
        write_transient_probe_csv(writer, session, &request.tran_probes)
            .map_err(|error| explain(session, error))
    } else {
        let output = session
            .run(AnalysisRequest::Infer)
            .map_err(|error| simulation_error(session, error))?;
        write_csv(writer, &output)
    }
}

fn write_step_counts(writer: &mut impl Write, counts: &TransientStepCounts) -> io::Result<()> {
    writeln!(
        writer,
        "transient attempted={} accepted={} rejected={} startup_rejections={} \
         estimate_solves={} unavailable_estimates={} startup_at_minimum={} \
         corner_solves={}",
        counts.attempted,
        counts.accepted,
        counts.rejected(),
        counts.startup_rejections,
        counts.estimate_solves,
        counts.unavailable_estimates,
        counts.startup_at_minimum,
        counts.corner_solves,
    )
}
