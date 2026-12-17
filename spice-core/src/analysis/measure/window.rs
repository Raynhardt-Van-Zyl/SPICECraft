use super::{interpolate_segment, measure_ordered_trace, validate_trace, MeasureType};
use crate::{Result, SpicError};

/// Operations that can be restricted to a FROM / TO interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowStatistic {
    Min,
    Max,
    /// Last coordinate at which the minimum occurs, in sweep order.
    MinAt,
    /// Last coordinate at which the maximum occurs, in sweep order.
    MaxAt,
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
            WindowStatistic::MinAt => Self::MinAt,
            WindowStatistic::MaxAt => Self::MaxAt,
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
        axis: &[f64],
        values: &mut [f64],
        from: Option<f64>,
        to: Option<f64>,
        descending: bool,
    ) -> Result<f64> {
        validate_trace(Some(axis), values)?;
        let first = axis[0];
        let last = axis[axis.len() - 1];
        let start = from.unwrap_or(first);
        let end = to.unwrap_or(last);
        if !(first <= start && start < end && end <= last) {
            return Err(SpicError::Analysis(format!(
                "FROM={start} and TO={end} must define an increasing interval within the recorded interval [{first}, {last}]"
            )));
        }

        // Keep all interior knots, replacing the two bracketing samples
        // only in this measurement's temporary voltage trace.
        let left = axis.partition_point(|&t| t <= start) - 1;
        let right = axis.partition_point(|&t| t < end);
        let axis = &axis[left..=right];
        let values = &mut values[left..=right];
        let last = axis.len() - 1;
        let kind = self.into();
        if axis[0] == start && axis[last] == end {
            return measure_ordered_trace(&kind, Some(axis), values, descending);
        }
        // Both bounds may lie inside the same original linear segment.
        // Compute both before changing either sample.
        let a = interpolate_segment(axis, values, 0, 1, start);
        let b = interpolate_segment(axis, values, last - 1, last, end);
        let mut clipped = axis.to_vec();
        clipped[0] = start;
        clipped[last] = end;
        values[0] = a;
        values[last] = b;
        measure_ordered_trace(&kind, Some(&clipped), values, descending)
    }
}
