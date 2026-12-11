use crate::{Result, SpicError};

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

pub fn compute_measurement_value(
    measurement_kind: TransientMeasurementKind,
    trace_values: &[f64],
) -> Result<f64> {
    if trace_values.is_empty() {
        return Err(SpicError::Analysis(
            "measurement trace has no values".to_string(),
        ));
    }

    match measurement_kind {
        TransientMeasurementKind::Rms => {
            let mean_square = trace_values.iter().map(|value| value * value).sum::<f64>()
                / trace_values.len() as f64;
            Ok(mean_square.sqrt())
        }
        TransientMeasurementKind::Average => {
            Ok(trace_values.iter().sum::<f64>() / trace_values.len() as f64)
        }
        TransientMeasurementKind::PeakToPeak => {
            let min_value = trace_values.iter().copied().fold(f64::INFINITY, f64::min);
            let max_value = trace_values
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max);
            Ok(max_value - min_value)
        }
        TransientMeasurementKind::Max => Ok(trace_values
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)),
        TransientMeasurementKind::Min => {
            Ok(trace_values.iter().copied().fold(f64::INFINITY, f64::min))
        }
    }
}
