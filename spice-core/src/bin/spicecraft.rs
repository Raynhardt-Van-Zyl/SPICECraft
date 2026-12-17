//! Run one SPICECraft netlist and stream its inferred analysis as CSV.
use spice_core::{
    engine::{AnalysisRequest, SimulationSession},
    export::write_csv,
    netlist::AnalysisSpec,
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
Usage: spicecraft <netlist.cir | ->

Read a UTF-8 SPICE netlist from a file or use - for standard input.
Write the first inferred analysis as CSV to standard output.

Supported analyses: .OP (default), .DC, .AC, .TRAN, .TF, .NOISE, .STEP PARAM.
Use --help for this message or --version for the version.";

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(input) = args.next().filter(|_| args.next().is_none()) else {
        eprintln!("{HELP}");
        return ExitCode::from(2);
    };
    let stdout = io::stdout();
    let mut writer = BufWriter::new(stdout.lock());
    let result = if input == "--help" || input == "-h" {
        writeln!(writer, "{HELP}")
    } else if input == "--version" {
        writeln!(writer, "spicecraft {}", env!("CARGO_PKG_VERSION"))
    } else {
        simulate(&input, &mut writer)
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

fn simulate(input: &OsStr, writer: &mut impl Write) -> io::Result<()> {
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
    // The library retains some unimplemented directives for callers that
    // plan their own analyses. A CLI should never print an implicit DC
    // operating point as if it were the requested plot.
    for spec in session.analyses() {
        let statement = match spec {
            AnalysisSpec::Measure(line)
            | AnalysisSpec::Fourier(line)
            | AnalysisSpec::Distortion(line)
            | AnalysisSpec::Sensitivity(line)
            | AnalysisSpec::PoleZero(line) => line,
            AnalysisSpec::Step(line)
                if !line
                    .split_whitespace()
                    .nth(1)
                    .is_some_and(|s| s.eq_ignore_ascii_case("PARAM")) =>
            {
                line
            }
            _ => continue,
        };
        return Err(io::Error::other(format!(
            "unsupported directive: {statement}"
        )));
    }
    let output = session
        .run(AnalysisRequest::Infer)
        .map_err(io::Error::other)?;
    write_csv(writer, &output)
}
