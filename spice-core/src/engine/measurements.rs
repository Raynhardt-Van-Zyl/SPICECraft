use crate::analysis::measure::{measure_trace, MeasureType};
use crate::Result;

#[derive(Debug, Clone)]
pub struct TransientMeasurementRequest {
    pub name: String,
    pub kind: TransientMeasurementKind,
    pub node: String,
}

#[derive(Debug, Clone)]
pub struct TransientMeasurementResult {
    pub name: String,
    pub kind: TransientMeasurementKind,
    pub node: String,
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransientMeasurementKind {
    Rms,
    Average,
    PeakToPeak,
    Max,
    Min,
}

impl TransientMeasurementKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rms => "rms",
            Self::Average => "avg",
            Self::PeakToPeak => "pp",
            Self::Max => "max",
            Self::Min => "min",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.to_lowercase().as_str() {
            "rms" => Some(Self::Rms),
            "avg" | "average" => Some(Self::Average),
            "pp" | "peak_to_peak" => Some(Self::PeakToPeak),
            "max" => Some(Self::Max),
            "min" => Some(Self::Min),
            _ => None,
        }
    }
}

impl From<TransientMeasurementKind> for MeasureType {
    fn from(kind: TransientMeasurementKind) -> Self {
        match kind {
            TransientMeasurementKind::Rms => Self::Rms,
            TransientMeasurementKind::Average => Self::Avg,
            TransientMeasurementKind::PeakToPeak => Self::Pp,
            TransientMeasurementKind::Max => Self::Max,
            TransientMeasurementKind::Min => Self::Min,
        }
    }
}

/// Measure discrete samples with equal weight, independent of timestamps.
pub fn compute_measurement_value(
    measurement_kind: TransientMeasurementKind,
    trace_values: &[f64],
) -> Result<f64> {
    measure_trace(&measurement_kind.into(), None, trace_values)
}

/// Measure a piecewise-linear waveform over its full recorded time interval.
/// Average and RMS require at least two strictly increasing timestamps.
pub fn compute_transient_measurement_value(
    measurement_kind: TransientMeasurementKind,
    time_points: &[f64],
    trace_values: &[f64],
) -> Result<f64> {
    measure_trace(&measurement_kind.into(), Some(time_points), trace_values)
}
