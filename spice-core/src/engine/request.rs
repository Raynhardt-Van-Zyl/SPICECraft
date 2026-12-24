use super::{ac_sweep_mode, ParameterSweepKind, SimulationSession, TransientMeasurementRequest};
use crate::{
    analysis::{ACSweepMode, TransientAnalysis, TransientStartup, WindowType},
    circuit::is_ground,
    netlist::{AnalysisSpec, DcSweepRange, DistortionSweep, VoltageNoiseSweep},
    parser::{AcSweep, NetlistParser},
};

#[derive(Debug, Clone)]
pub enum AnalysisRequest {
    /// The first analysis card with its reports or `.STEP`, or an operating
    /// point without one. Fails on a deck from strict import that has several,
    /// see [`SimulationSession::run_all`].
    Infer,
    OperatingPoint,
    /// Sweep an independent source, resistor or TEMP at a fixed sample count.
    DcSweep {
        source: String,
        start: f64,
        stop: f64,
        points: usize,
    },
    /// Sweep an independent source, resistor or TEMP with a signed .DC increment.
    DcSweepStep {
        source: String,
        start: f64,
        stop: f64,
        step: f64,
    },
    /// Repeat the first .DC range at each value in the second range.
    NestedDcSweep {
        inner: DcSweepRange,
        outer: DcSweepRange,
    },
    /// A fixed total number of frequencies, including both bounds for points > 1.
    Ac {
        start: f64,
        stop: f64,
        points: usize,
        sweep_mode: ACSweepMode,
    },
    /// Standard .AC DEC or OCT density. Stop is an upper bound on the grid.
    AcPerInterval {
        start: f64,
        stop: f64,
        points_per_interval: usize,
        sweep_mode: ACSweepMode,
    },
    Transient {
        time_step: f64,
        stop_time: f64,
    },
    /// Simulate from zero, reporting adaptive samples starting at start_time.
    TransientWindow {
        time_step: f64,
        stop_time: f64,
        start_time: f64,
        max_step: Option<f64>,
    },
    /// A netlist .TRAN analysis. UIC skips the initial DC operating point.
    TransientDeck {
        time_step: f64,
        stop_time: f64,
        start_time: f64,
        max_step: Option<f64>,
        uic: bool,
    },
    /// Output voltage noise in V/√Hz with a fixed total logarithmic sample count.
    Noise {
        start: f64,
        stop: f64,
        points: usize,
        output_node: String,
        ref_node: String,
    },
    /// Output voltage noise in V/√Hz on a .NOISE LIN, DEC or OCT grid.
    NoiseSweep(VoltageNoiseSweep),
    /// Compatibility path for a raw .NOISE line from an older AnalysisSpec.
    NoiseLine(String),
    /// An authored .PZ two-port transfer directive.
    PoleZeroLine(String),
    PoleZero {
        input_node: Option<String>,
        output_node: Option<String>,
        input_source: Option<String>,
    },
    DifferentialTransfer {
        output_positive: String,
        output_negative: String,
        input_source: String,
    },
    /// DC transfer to the branch current of an independent voltage source.
    /// Both fields take bare source names, for example `Vsense` and `Vin`.
    CurrentTransfer {
        output_source: String,
        input_source: String,
    },
    TransferFunction {
        input_source: String,
        output_node: String,
    },
    /// An authored DC .SENS request.
    SensitivityLine(String),
    Sensitivity {
        output_node: String,
    },
    /// DC sensitivities of V(positive) − V(negative).
    DifferentialSensitivity {
        output_positive: String,
        output_negative: String,
    },
    /// DC sensitivities of the current into an independent voltage source's
    /// positive terminal. Supply its bare name, for example `Vsense`.
    CurrentSensitivity {
        output_source: String,
    },
    Fourier {
        node: String,
        time_step: f64,
        stop_time: f64,
        fundamental_frequency: f64,
        num_harmonics: usize,
        window_type: WindowType,
    },
    /// Single-tone .DISTO sweep driven by independent DISTOF1 phasors.
    DistortionSweep(DistortionSweep),
    /// Legacy materialized .DISTO line.
    DistortionLine(String),
    /// Fixed total sample count with the circuit's AC source phasors.
    Distortion {
        start: f64,
        stop: f64,
        points: usize,
        reference_signal: String,
    },
    MonteCarlo {
        output_node: String,
        runs: usize,
        tolerance: f64,
        limit: Option<f64>,
    },
    WorstCase {
        output_node: String,
        tolerance: f64,
    },
    ParameterSweep {
        sweep: ParameterSweepKind,
        start: f64,
        stop: f64,
        points: usize,
    },
    TransientMeasurements {
        time_step: f64,
        stop_time: f64,
        measurements: Vec<TransientMeasurementRequest>,
    },
}

pub(super) struct TransientRun {
    pub analysis: TransientAnalysis,
    pub start: f64,
    pub max_step: Option<f64>,
    pub startup: TransientStartup,
    pub max_steps: usize,
}

impl SimulationSession {
    pub(super) fn transient_run(&self, request: &AnalysisRequest) -> crate::Result<TransientRun> {
        use TransientStartup::{OperatingPoint, UseInitialConditions, Zero};
        let (step, stop, start, max_step, startup) = match *request {
            AnalysisRequest::Transient {
                time_step,
                stop_time,
            } => (time_step, stop_time, 0., None, Zero),
            AnalysisRequest::TransientWindow {
                time_step,
                stop_time,
                start_time,
                max_step,
            } => (time_step, stop_time, start_time, max_step, Zero),
            AnalysisRequest::TransientDeck {
                time_step,
                stop_time,
                start_time,
                max_step,
                uic,
            } => (
                time_step,
                stop_time,
                start_time,
                max_step,
                if uic {
                    UseInitialConditions
                } else {
                    OperatingPoint
                },
            ),
            _ => {
                return Err(crate::SpicError::Analysis(
                    "expected an explicit transient request".into(),
                ))
            }
        };
        Ok(TransientRun {
            analysis: self.transient_analysis(stop, step)?,
            start,
            max_step,
            startup,
            max_steps: self.transient_max_steps(),
        })
    }
}

impl AnalysisRequest {
    /// The request for the first analysis card. It ignores later analyses,
    /// reports and `.STEP` cards.
    pub fn infer_from_specs(specs: &[AnalysisSpec]) -> Self {
        for spec in specs {
            match spec {
                AnalysisSpec::AcSweep {
                    sweep,
                    points,
                    start,
                    stop,
                } => {
                    if matches!(sweep, AcSweep::Decade | AcSweep::Octave) {
                        return Self::AcPerInterval {
                            start: *start,
                            stop: *stop,
                            points_per_interval: *points,
                            sweep_mode: ac_sweep_mode(*sweep),
                        };
                    }
                    return Self::Ac {
                        start: *start,
                        stop: *stop,
                        points: *points,
                        sweep_mode: ac_sweep_mode(*sweep),
                    };
                }
                AnalysisSpec::Transient { step, stop } => {
                    return Self::TransientDeck {
                        time_step: *step,
                        stop_time: *stop,
                        start_time: 0.0,
                        max_step: None,
                        uic: false,
                    };
                }
                AnalysisSpec::TransientWindow {
                    step,
                    stop,
                    start,
                    max_step,
                }
                | AnalysisSpec::TransientUic {
                    step,
                    stop,
                    start,
                    max_step,
                } => {
                    return Self::TransientDeck {
                        time_step: *step,
                        stop_time: *stop,
                        start_time: *start,
                        max_step: *max_step,
                        uic: matches!(spec, AnalysisSpec::TransientUic { .. }),
                    };
                }
                AnalysisSpec::DcSweep {
                    source,
                    start,
                    stop,
                    step,
                } => {
                    return Self::DcSweepStep {
                        source: source.clone(),
                        start: *start,
                        stop: *stop,
                        step: *step,
                    };
                }
                AnalysisSpec::NestedDcSweep { inner, outer } => {
                    return Self::NestedDcSweep {
                        inner: inner.clone(),
                        outer: outer.clone(),
                    };
                }
                AnalysisSpec::DifferentialTransfer {
                    output_positive,
                    output_negative,
                    input_source,
                } => {
                    return Self::DifferentialTransfer {
                        output_positive: output_positive.clone(),
                        output_negative: output_negative.clone(),
                        input_source: input_source.clone(),
                    }
                }
                AnalysisSpec::CurrentTransfer {
                    output_source,
                    input_source,
                } => {
                    return Self::CurrentTransfer {
                        output_source: output_source.clone(),
                        input_source: input_source.clone(),
                    };
                }
                AnalysisSpec::TransferFunction {
                    output_node,
                    input_source,
                } => {
                    return Self::TransferFunction {
                        output_node: output_node.clone(),
                        input_source: input_source.clone(),
                    };
                }
                AnalysisSpec::OperatingPoint => return Self::OperatingPoint,
                AnalysisSpec::NoiseSweep(sweep) => return Self::NoiseSweep(sweep.clone()),
                AnalysisSpec::Noise(line) => return Self::NoiseLine(line.clone()),
                AnalysisSpec::DistortionSweep(sweep) => {
                    return Self::DistortionSweep(sweep.clone())
                }
                AnalysisSpec::Distortion(line) => return Self::DistortionLine(line.clone()),
                AnalysisSpec::PoleZero(line) => return Self::PoleZeroLine(line.clone()),
                AnalysisSpec::Sensitivity(line) => return Self::SensitivityLine(line.clone()),
                _ => {}
            }
        }
        Self::OperatingPoint
    }
}

pub(super) fn sensitivity_request(line: &str) -> crate::Result<AnalysisRequest> {
    let invalid = || {
        crate::SpicError::Parse(".SENS requires one DC output V(node), V(a,b) or I(Vsense)".into())
    };
    let line = line.trim();
    if line.contains(['\r', '\n']) {
        return Err(invalid());
    }
    let words = NetlistParser::split_line_before_comment(line);
    let [keyword, args @ ..] = words.as_slice() else {
        return Err(invalid());
    };
    if !keyword.eq_ignore_ascii_case(".SENS") {
        return Err(invalid());
    }
    let text = args.join(" ");
    if let Some(source) = NetlistParser::current_probe(&text) {
        return Ok(AnalysisRequest::CurrentSensitivity {
            output_source: source.to_owned(),
        });
    }
    match NetlistParser::voltage_probe(&text) {
        Some((node, reference, "")) if reference.is_none_or(is_ground) => {
            if is_ground(node) {
                return Err(invalid());
            }
            Ok(AnalysisRequest::Sensitivity {
                output_node: node.to_owned(),
            })
        }
        Some((positive, Some(negative), "")) => Ok(AnalysisRequest::DifferentialSensitivity {
            output_positive: positive.to_owned(),
            output_negative: negative.to_owned(),
        }),
        _ => Err(invalid()),
    }
}
