use crate::{
    decimal::{literal_value, split_literal, MAX_LITERAL_BYTES},
    Result, SpicError,
};
use num_bigint::BigInt;
use num_traits::{ToPrimitive, Zero};

const MAX_DECIMAL_EXPONENT: i32 = 2048;
const MAX_STEP_SAMPLES: usize = 1_000_000;

/// A parameter sweep with a decimal increment or an ordered list of values.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterStep {
    pub name: String,
    grid: Grid,
}

#[derive(Clone, Debug, PartialEq)]
enum Grid {
    Linear {
        start: Decimal,
        stop: Decimal,
        increment: Decimal,
    },
    List(Vec<f64>),
}

impl ParameterStep {
    /// Parses signed decimal literals with optional scientific notation and SPICE suffixes.
    pub fn from_literals(
        name: impl Into<String>,
        start: &str,
        stop: &str,
        increment: &str,
    ) -> Result<Self> {
        Self::parse_literals(name, start, stop, increment).map_err(SpicError::Analysis)
    }

    pub(crate) fn parse_literals(
        name: impl Into<String>,
        start: &str,
        stop: &str,
        increment: &str,
    ) -> std::result::Result<Self, String> {
        let parse = |role, operand| {
            Decimal::parse(operand).ok_or_else(|| {
                format!(
                    ".STEP {role} must be a finite, representable decimal literal with at most {MAX_LITERAL_BYTES} bytes, got '{operand}'"
                )
            })
        };
        Ok(Self {
            name: name.into(),
            grid: Grid::Linear {
                start: parse("start", start)?,
                stop: parse("stop", stop)?,
                increment: parse("increment", increment)?,
            },
        })
    }

    /// Use 1 to 1,000,000 finite values in the supplied order, including repeats.
    pub fn from_list(name: impl Into<String>, values: &[f64]) -> Result<Self> {
        Self::collect_list(name, values, |&value| Some(value)).map_err(SpicError::Analysis)
    }

    pub(crate) fn parse_list(
        name: impl Into<String>,
        operands: &[String],
    ) -> std::result::Result<Self, String> {
        Self::collect_list(name, operands, |text| literal_value(text))
    }

    fn collect_list<T: std::fmt::Display>(
        name: impl Into<String>,
        operands: &[T],
        parse: impl Fn(&T) -> Option<f64>,
    ) -> std::result::Result<Self, String> {
        if !(1..=MAX_STEP_SAMPLES).contains(&operands.len()) {
            return Err(format!(
                ".STEP PARAM LIST requires 1 to {MAX_STEP_SAMPLES} values"
            ));
        }
        let mut values = Vec::new();
        values
            .try_reserve_exact(operands.len())
            .map_err(|_| "cannot allocate .STEP PARAM LIST samples")?;
        for (index, operand) in operands.iter().enumerate() {
            let value = parse(operand).filter(|v| v.is_finite()).ok_or_else(|| {
                format!(
                    ".STEP PARAM LIST item {} must be a finite, representable decimal literal, got '{operand}'",
                    index + 1
                )
            })?;
            values.push(value);
        }
        Ok(Self {
            name: name.into(),
            grid: Grid::List(values),
        })
    }

    /// Returns the ordered samples of a LIST sweep, or None for a linear sweep.
    pub fn list_values(&self) -> Option<&[f64]> {
        match &self.grid {
            Grid::Linear { .. } => None,
            Grid::List(values) => Some(values),
        }
    }

    /// The requested start of a range or the first LIST value.
    pub fn start(&self) -> f64 {
        match &self.grid {
            Grid::Linear { start, .. } => start.value,
            Grid::List(values) => values[0],
        }
    }

    /// The requested stop of a range or the last LIST value.
    pub fn stop(&self) -> f64 {
        match &self.grid {
            Grid::Linear { stop, .. } => stop.value,
            Grid::List(values) => values[values.len() - 1],
        }
    }

    /// The signed linear increment, or zero for a LIST sweep.
    pub fn increment(&self) -> f64 {
        match &self.grid {
            Grid::Linear { increment, .. } => increment.value,
            Grid::List(_) => 0.0,
        }
    }

    pub(crate) fn sample_values(&self) -> Result<Vec<f64>> {
        let (first, last, step) = match &self.grid {
            Grid::Linear {
                start,
                stop,
                increment,
            } => (start, stop, increment),
            Grid::List(values) => return Ok(values.clone()),
        };
        if step.coefficient.is_zero() {
            return Err(SpicError::Analysis(
                ".STEP requires a nonzero increment".into(),
            ));
        }

        let exponent = first.exponent.min(last.exponent).min(step.exponent);
        let start = first.at_exponent(exponent);
        let stop = last.at_exponent(exponent);
        let increment = step.at_exponent(exponent);
        if start == stop {
            return Ok(vec![first.value]);
        }

        let ascending = stop > start;
        if ascending != (step.value > 0.0) {
            return Err(SpicError::Analysis(
                ".STEP increment must advance toward the stop value".into(),
            ));
        }
        if first.value == last.value {
            return Err(grid_advance_error());
        }

        // Both differences have the same sign, so integer division floors the count.
        let intervals = (&stop - &start) / &increment;
        let count = intervals
            .to_usize()
            .filter(|&intervals| intervals < MAX_STEP_SAMPLES)
            .map(|intervals| intervals + 1)
            .ok_or_else(|| {
                SpicError::Analysis(format!(".STEP grid exceeds {MAX_STEP_SAMPLES} samples"))
            })?;

        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| SpicError::Analysis("cannot allocate .STEP samples".into()))?;
        let mut previous = first.value;
        let mut current = start;
        values.push(previous);
        for _ in 1..count {
            current += &increment;
            let on_stop = current == stop;
            let value = if on_stop {
                last.value
            } else {
                decimal_value(&current, exponent).ok_or_else(grid_advance_error)?
            };
            if (ascending && value <= previous)
                || (!ascending && value >= previous)
                || (!on_stop && value == last.value)
            {
                return Err(grid_advance_error());
            }
            values.push(value);
            previous = value;
        }
        Ok(values)
    }
}

fn grid_advance_error() -> SpicError {
    SpicError::Analysis(".STEP grid cannot advance within its representable bounds".into())
}

#[derive(Clone, Debug, PartialEq)]
struct Decimal {
    coefficient: BigInt,
    exponent: i32,
    value: f64,
}

impl Decimal {
    fn parse(input: &str) -> Option<Self> {
        let (mantissa, exponent) = split_literal(input)?;
        let negative = mantissa.starts_with('-');
        let mantissa = mantissa.strip_prefix(['+', '-']).unwrap_or(&mantissa);
        let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = format!("{integer}{fraction}");
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let significant = digits.trim_matches('0');
        if significant.is_empty() {
            return Some(Self {
                coefficient: BigInt::ZERO,
                exponent: 0,
                value: if negative { -0.0 } else { 0.0 },
            });
        }

        let trailing_zeros = digits.len() - digits.trim_end_matches('0').len();
        let exponent = exponent.checked_add(trailing_zeros as i32 - fraction.len() as i32)?;
        if !(-MAX_DECIMAL_EXPONENT..=MAX_DECIMAL_EXPONENT).contains(&exponent) {
            return None;
        }
        let mut coefficient = significant.parse::<BigInt>().ok()?;
        if negative {
            coefficient = -coefficient;
        }
        let value = decimal_value(&coefficient, exponent)?;
        Some(Self {
            coefficient,
            exponent,
            value,
        })
    }

    fn at_exponent(&self, exponent: i32) -> BigInt {
        &self.coefficient * BigInt::from(10u8).pow((self.exponent - exponent) as u32)
    }
}

fn decimal_value(coefficient: &BigInt, exponent: i32) -> Option<f64> {
    // Convert the exact scientific notation once to avoid rounding the multiplier separately.
    let value = format!("{coefficient}e{exponent}").parse::<f64>().ok()?;
    (value.is_finite() && (value != 0.0 || coefficient.is_zero())).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_literals_scale_before_rounding_and_keep_signed_zero() {
        let operands = ["-0m", "1e-330T", "1.7976931348623157e308", "1e-330T"].map(String::from);
        let step = ParameterStep::parse_list("bias", &operands).unwrap();
        let expected = [-0., 1e-318, f64::MAX, 1e-318];
        assert!(step.start().is_sign_negative());
        assert_eq!(step.stop(), 1e-318);
        assert_eq!(step.list_values(), Some(expected.as_slice()));
        assert_eq!(step.sample_values().unwrap(), expected);
        for bad in ["1e-330k".to_owned(), "1".repeat(MAX_LITERAL_BYTES + 1)] {
            let error = ParameterStep::parse_list("bias", &["0".into(), bad]).unwrap_err();
            assert!(error.contains("item 2"), "{error}");
        }
    }

    #[test]
    fn grids_in_mil_stay_exact() {
        let step = ParameterStep::from_literals("w", "-1mil", "1mil", "0.5mil").unwrap();
        let expected = [-25.4e-6, -12.7e-6, 0., 12.7e-6, 25.4e-6];
        assert_eq!(step.sample_values().unwrap(), expected);
        let operands = ["-2mil", "0mil", "500MILS"].map(String::from);
        let step = ParameterStep::parse_list("w", &operands).unwrap();
        assert_eq!(step.sample_values().unwrap(), [-50.8e-6, 0., 12.7e-3]);
    }

    #[test]
    fn list_limit_counts_repeats_and_allows_the_last_sample() {
        let values = vec![0.; MAX_STEP_SAMPLES + 1];
        let step = ParameterStep::from_list("bias", &values[..MAX_STEP_SAMPLES]).unwrap();
        assert_eq!(step.list_values().unwrap().len(), MAX_STEP_SAMPLES);
        assert!(ParameterStep::from_list("bias", &values).is_err());
    }

    #[test]
    fn exact_grid_handles_opposite_finite_extremes_and_scaled_subnormals() {
        let max = "1.7976931348623157e308";
        let step = ParameterStep::from_literals("G", &format!("-{max}"), max, max).unwrap();
        assert_eq!(step.sample_values().unwrap(), [-f64::MAX, 0.0, f64::MAX]);

        let step = ParameterStep::from_literals("G", "1e-330T", "3e-318", "1e-318").unwrap();
        assert_eq!(step.sample_values().unwrap(), [1e-318, 2e-318, 3e-318]);
    }

    #[test]
    fn exact_grid_refuses_nonzero_samples_rounded_to_zero() {
        let step = ParameterStep::from_literals(
            "G",
            "-1e-300",
            "1e-300",
            "1.000000000000000000000000000000001e-300",
        )
        .unwrap();
        let error = step.sample_values().unwrap_err();
        assert!(error.to_string().contains("cannot advance"));
    }
}
