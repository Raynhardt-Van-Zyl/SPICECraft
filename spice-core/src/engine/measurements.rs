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
    /// Time of the last sample at the maximum value.
    MaxAt,
    /// Time of the last sample at the minimum value.
    MinAt,
}

impl TransientMeasurementKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rms => "rms",
            Self::Average => "avg",
            Self::PeakToPeak => "pp",
            Self::Max => "max",
            Self::Min => "min",
            Self::MaxAt => "max_at",
            Self::MinAt => "min_at",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.to_lowercase().as_str() {
            "rms" => Some(Self::Rms),
            "avg" | "average" => Some(Self::Average),
            "pp" | "peak_to_peak" => Some(Self::PeakToPeak),
            "max" => Some(Self::Max),
            "min" => Some(Self::Min),
            "max_at" => Some(Self::MaxAt),
            "min_at" => Some(Self::MinAt),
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
            TransientMeasurementKind::MaxAt => Self::MaxAt,
            TransientMeasurementKind::MinAt => Self::MinAt,
        }
    }
}

/// Measure discrete samples with equal weight, independent of timestamps.
/// For MaxAt and MinAt, use [`compute_transient_measurement_value`] with timestamps.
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

#[cfg(test)]
mod tests {
    use super::*;
    use TransientMeasurementKind::{MaxAt, MinAt};

    #[test]
    fn extremum_time_tokens_round_trip_and_require_timestamps() {
        for (token, kind) in [("max_at", MaxAt), ("min_at", MinAt)] {
            assert_eq!(kind.as_str(), token);
            assert_eq!(TransientMeasurementKind::parse(token), Some(kind));
            assert_eq!(
                TransientMeasurementKind::parse(&token.to_ascii_uppercase()),
                Some(kind)
            );
            assert!(compute_measurement_value(kind, &[2., 3.]).is_err());
        }
    }

    #[test]
    fn extremum_times_choose_the_last_tied_sample_on_an_irregular_grid() {
        let times = [0., 0.25, 0.5, 1.5, 2.75, 4.];
        let values = [-3., 7., 1., -3., 7., 7.];
        for (kind, expected) in [(MaxAt, 4.), (MinAt, 1.5)] {
            assert_eq!(
                compute_transient_measurement_value(kind, &times, &values).unwrap(),
                expected
            );
            assert_eq!(
                compute_transient_measurement_value(kind, &[0.25], &[9.]).unwrap(),
                0.25
            );
        }
    }
}
