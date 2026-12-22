//! Run one SPICECraft netlist and stream its inferred analysis as CSV.
use spice_core::{
    analysis::{dc::voltage_source_loop, SweepExecutor},
    engine::{AnalysisRequest, SimulationSession},
    export::{write_ac_probe_csv, write_csv, write_transient_probe_csv},
    SpicError,
};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    io::{self, BufWriter, Read, Write},
    process::ExitCode,
};

const HELP: &str = "\
Usage: spicecraft [--strict] [--workers N] [--ac-probe EXPR | --tran-probe EXPR]... <netlist.cir | ->

Read a UTF-8 SPICE netlist from a file or use - for standard input.
Write the first inferred analysis as CSV to standard output.

Use --strict to reject unsupported directives, missing models and unsupported
model parameters with source line numbers. Strict mode stops at .END and
rejects .INCLUDE and .CONTROL without opening other files.

Use --workers N to run .AC and .STEP PARAM sweeps with up to N workers
(1 to 256, default 1). Other analyses run serially.

Repeat --ac-probe EXPR for AC columns such as V(out), VP(out) or IR(V1).
Repeat --tran-probe EXPR for transient V(out), V(in,out) or I(V1).
Use one probe mode with one matching analysis and no reports.
CSV rows stream in order. A late error can leave partial output.

Supported analyses: .OP (default), .DC, .AC, .TRAN, .TF, .NOISE, .PZ, .SENS, .DISTO,
.STEP PARAM and .STEP TEMP. Use .MEAS with .TRAN, .AC or a single-target .DC sweep.
Use .FOUR with .TRAN.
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
            eprintln!("spicecraft: {error}");
            ExitCode::FAILURE
        }
    }
}

struct Request<'a> {
    input: &'a OsStr,
    strict: bool,
    workers: usize,
    ac_probes: Vec<&'a str>,
    tran_probes: Vec<&'a str>,
}

impl<'a> Request<'a> {
    fn parse(args: &'a [OsString]) -> Result<Self, String> {
        let (input, options) = args.split_last().ok_or(HELP)?;
        // Keep accepting paths that happen to start with a dash.
        if matches!(
            input.to_str(),
            Some(
                "-h" | "--help"
                    | "--version"
                    | "--workers"
                    | "--strict"
                    | "--ac-probe"
                    | "--tran-probe"
            )
        ) || input.as_encoded_bytes().starts_with(b"--workers=")
            || input.as_encoded_bytes().starts_with(b"--strict=")
            || input.as_encoded_bytes().starts_with(b"--ac-probe=")
            || input.as_encoded_bytes().starts_with(b"--tran-probe=")
        {
            return Err(HELP.into());
        }
        let mut ac_probes = Vec::new();
        let mut tran_probes = Vec::new();
        let mut strict = false;
        let mut workers = None;
        let mut options = options.iter();
        while let Some(option) = options.next() {
            match option.to_str() {
                Some("--strict") if !strict => strict = true,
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
        if !ac_probes.is_empty() && !tran_probes.is_empty() {
            return Err("spicecraft: cannot combine --ac-probe and --tran-probe".into());
        }
        Ok(Self {
            input,
            strict,
            workers: workers.unwrap_or(1),
            ac_probes,
            tran_probes,
        })
    }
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

fn simulate(request: Request<'_>, writer: &mut impl Write) -> io::Result<()> {
    let (text, source_name) = if request.input == "-" {
        let mut text = String::new();
        io::stdin().lock().read_to_string(&mut text)?;
        (text, "<stdin>".into())
    } else {
        let name = request.input.to_string_lossy();
        let text = fs::read_to_string(request.input)
            .map_err(|error| io::Error::new(error.kind(), format!("{name}: {error}")))?;
        (text, name)
    };
    let mut session = if request.strict {
        SimulationSession::from_netlist_strict(&text, &source_name)
    } else {
        SimulationSession::from_netlist(&text)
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
    if !request.ac_probes.is_empty() {
        return write_ac_probe_csv(writer, &session, &request.ac_probes);
    }
    if !request.tran_probes.is_empty() {
        return write_transient_probe_csv(writer, &session, &request.tran_probes);
    }
    let output = session
        .run(AnalysisRequest::Infer)
        .map_err(|error| match error {
            SpicError::SingularMatrix => topology_error(&session, io::Error::other(error)),
            _ => io::Error::other(error),
        })?;
    write_csv(writer, &output)
}
