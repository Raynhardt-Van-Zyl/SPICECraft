//! Run one SPICECraft netlist and stream its inferred analysis as CSV.
use spice_core::{
    analysis::SweepExecutor,
    engine::{AnalysisRequest, SimulationSession},
    export::write_csv,
};
use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, BufWriter, Read, Write},
    path::Path,
    process::ExitCode,
};

const HELP: &str = "\
Usage: spicecraft [--workers N] <netlist.cir | ->

Read a UTF-8 SPICE netlist from a file or use - for standard input.
Write the first inferred analysis as CSV to standard output.

Use --workers N to run .AC and .STEP PARAM sweeps with up to N workers
(1 to 256, default 1). Other analyses run serially.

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
        [input] if is_input(input) => simulate(input, 1, &mut writer),
        [flag, count, input] if flag == "--workers" && is_input(input) => {
            let Some(workers) = worker_count(count) else {
                eprintln!(
                    "spicecraft: --workers requires a decimal integer from 1 to {}",
                    SweepExecutor::MAX_WORKERS
                );
                return ExitCode::from(2);
            };
            simulate(input, workers, &mut writer)
        }
        _ => {
            eprintln!("{HELP}");
            return ExitCode::from(2);
        }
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

fn is_input(arg: &OsStr) -> bool {
    // Keep accepting paths that happen to start with a dash.
    !matches!(
        arg.to_str(),
        Some("-h" | "--help" | "--version" | "--workers")
    ) && !arg.as_encoded_bytes().starts_with(b"--workers=")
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

fn simulate(input: &OsStr, workers: usize, writer: &mut impl Write) -> io::Result<()> {
    let text = if input == "-" {
        let mut text = String::new();
        io::stdin().lock().read_to_string(&mut text)?;
        text
    } else {
        fs::read_to_string(input).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("{}: {error}", Path::new(input).display()),
            )
        })?
    };
    let mut session = SimulationSession::from_netlist(&text).map_err(io::Error::other)?;
    if session.circuit().node_count() <= 1 {
        return Err(io::Error::other("netlist has no non-ground nodes"));
    }
    if session.control_block().is_some() {
        return Err(io::Error::other(
            "the command does not execute .CONTROL blocks",
        ));
    }
    session
        .set_sweep_workers(workers)
        .map_err(io::Error::other)?;
    let output = session
        .run(AnalysisRequest::Infer)
        .map_err(io::Error::other)?;
    write_csv(writer, &output)
}
