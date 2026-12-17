use super::{interpolate_segment, measure_trace, validate_trace, MeasureType};
use crate::{Result, SpicError};

/// Operations that can be restricted to a transient FROM / TO interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowStatistic {
    Min,
    Max,
    PeakToPeak,
    Average,
    Rms,
    Integral,
}

impl From<WindowStatistic> for MeasureType {
    fn from(statistic: WindowStatistic) -> Self {
        match statistic {
            WindowStatistic::Min => Self::Min,
            WindowStatistic::Max => Self::Max,
            WindowStatistic::PeakToPeak => Self::Pp,
            WindowStatistic::Average => Self::Avg,
            WindowStatistic::Rms => Self::Rms,
            WindowStatistic::Integral => Self::Integr,
        }
    }
}

impl WindowStatistic {
    pub(super) fn measure(
        self,
        times: &[f64],
        values: &mut [f64],
        from: Option<f64>,
        to: Option<f64>,
    ) -> Result<f64> {
        validate_trace(Some(times), values)?;
        let first = times[0];
        let last = times[times.len() - 1];
        let start = from.unwrap_or(first);
        let end = to.unwrap_or(last);
        if from.is_some_and(|t| t < 0.0)
            || to.is_some_and(|t| t < 0.0)
            || !(first <= start && start < end && end <= last)
        {
            return Err(SpicError::Analysis(format!(
                "FROM={start} and TO={end} must define an increasing interval within the recorded interval [{first}, {last}] s"
            )));
        }

        // Keep all interior knots, replacing the two bracketing samples
        // only in this measurement's temporary voltage trace.
        let left = times.partition_point(|&t| t <= start) - 1;
        let right = times.partition_point(|&t| t < end);
        let times = &times[left..=right];
        let values = &mut values[left..=right];
        let last = times.len() - 1;
        let kind = self.into();
        if times[0] == start && times[last] == end {
            return measure_trace(&kind, Some(times), values);
        }
        // Both bounds may lie inside the same original linear segment.
        // Compute both before changing either sample.
        let a = interpolate_segment(times, values, 0, 1, start);
        let b = interpolate_segment(times, values, last - 1, last, end);
        let mut clipped = times.to_vec();
        clipped[0] = start;
        clipped[last] = end;
        values[0] = a;
        values[last] = b;
        measure_trace(&kind, Some(&clipped), values)
    }
}
