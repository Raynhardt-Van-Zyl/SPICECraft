use super::{AnalysisRequest, TransientMeasurementResult};
use crate::analysis::{
    ACResult, ACSweepMode, CurrentSensResult, DCSweepResult, DistoResult, FourierResult,
    MonteCarloResult, NestedDCSweepResult, NoiseResult, PZResult, SensResult, StepResult, TFResult,
    TransientResult, WorstCaseResult,
};
use nalgebra::DVector;

#[derive(Debug, Clone)]
pub enum RunOutput {
    OperatingPoint {
        nodes: Vec<String>,
        voltages: DVector<f64>,
    },
    DcSweep {
        nodes: Vec<String>,
        result: DCSweepResult,
    },
    NestedDcSweep {
        nodes: Vec<String>,
        result: NestedDCSweepResult,
    },
    Ac {
        nodes: Vec<String>,
        start: f64,
        stop: f64,
        points: usize,
        sweep_mode: ACSweepMode,
        results: Vec<ACResult>,
    },
    Transient {
        nodes: Vec<String>,
        time_step: f64,
        stop_time: f64,
        result: TransientResult,
    },
    /// Output-referred voltage amplitude density in V/√Hz. The point count
    /// is the number of frequencies evaluated. Input noise is not computed.
    Noise {
        start: f64,
        stop: f64,
        points: usize,
        output_node: String,
        ref_node: String,
        results: Vec<NoiseResult>,
    },
    PoleZero {
        result: PZResult,
    },
    TransferFunction {
        result: TFResult,
    },
    Sensitivity {
        result: SensResult,
    },
    /// DC sensitivity of the current entering an independent voltage source.
    CurrentSensitivity {
        result: CurrentSensResult,
    },
    Fourier {
        node: String,
        time_step: f64,
        stop_time: f64,
        sample_count: usize,
        result: FourierResult,
    },
    Distortion {
        start: f64,
        stop: f64,
        points: usize,
        reference_signal: String,
        results: Vec<DistoResult>,
    },
    MonteCarlo {
        tolerance: f64,
        result: MonteCarloResult,
    },
    WorstCase {
        tolerance: f64,
        result: WorstCaseResult,
    },
    ParameterSweep {
        nodes: Vec<String>,
        start: f64,
        stop: f64,
        result: StepResult,
    },
    /// Named .MEAS results in the order requested by the netlist.
    Measurements {
        analysis: crate::analysis::measure::AnalysisKind,
        results: Vec<crate::analysis::MeasureResult>,
    },
    TransientMeasurements {
        time_step: f64,
        stop_time: f64,
        results: Vec<TransientMeasurementResult>,
    },
}

impl RunOutput {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::OperatingPoint { .. } => "dc",
            Self::DcSweep { .. } => "dc_sweep",
            Self::NestedDcSweep { .. } => "nested_dc_sweep",
            Self::Ac { .. } => "ac",
            Self::Transient { .. } => "tran",
            Self::Noise { .. } => "noise",
            Self::PoleZero { .. } => "pz",
            Self::TransferFunction { .. } => "tf",
            Self::Sensitivity { .. } | Self::CurrentSensitivity { .. } => "sens",
            Self::Fourier { .. } => "fourier",
            Self::Distortion { .. } => "disto",
            Self::MonteCarlo { .. } => "monte_carlo",
            Self::WorstCase { .. } => "worst_case",
            Self::ParameterSweep { .. } => "parameter_sweep",
            Self::Measurements { .. } | Self::TransientMeasurements { .. } => "measurements",
        }
    }

    pub fn nodes(&self) -> &[String] {
        match self {
            Self::OperatingPoint { nodes, .. }
            | Self::DcSweep { nodes, .. }
            | Self::NestedDcSweep { nodes, .. }
            | Self::Ac { nodes, .. }
            | Self::Transient { nodes, .. }
            | Self::ParameterSweep { nodes, .. } => nodes,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone)]
pub enum ParameterSweepKind {
    Source { target: String },
    Parameter { target: String },
    Temperature,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Raw,
}

impl ExportFormat {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "csv" => Some(Self::Csv),
            "raw" => Some(Self::Raw),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Raw => "raw",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportRequest {
    pub analysis: AnalysisRequest,
    pub format: ExportFormat,
    pub output_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSummary {
    pub analysis: String,
    pub format: ExportFormat,
    pub output_path: String,
    pub bytes: u64,
}
