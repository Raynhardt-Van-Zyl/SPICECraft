use crate::{expression::spice_scale, Result, SpicError};
use num_bigint::BigInt;
use num_traits::{ToPrimitive, Zero};

const MAX_LITERAL_BYTES: usize = 1024;
const MAX_DECIMAL_EXPONENT: i32 = 2048;
const MAX_INCREMENT_SAMPLES: usize = 1_000_000;

/// A linear parameter step whose operands retain their authored decimal values.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterStep {
    pub name: String,
    start: Decimal,
    stop: Decimal,
    increment: Decimal,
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
                    ".STEP PARAM {role} must be a finite, representable decimal literal with at most {MAX_LITERAL_BYTES} bytes"
                )
            })
        };
        Ok(Self {
            name: name.into(),
            start: parse("start", start)?,
            stop: parse("stop", stop)?,
            increment: parse("increment", increment)?,
        })
    }

    /// Reuse the exact suffix conversion when a .DC sweep mixes literals and expressions.
    pub(crate) fn literal_value(input: &str) -> Option<f64> {
        Decimal::parse(input).map(|literal| literal.value)
    }

    pub fn start(&self) -> f64 {
        self.start.value
    }

    pub fn stop(&self) -> f64 {
        self.stop.value
    }

    pub fn increment(&self) -> f64 {
        self.increment.value
    }

    pub(crate) fn increment_grid(&self) -> Result<Vec<f64>> {
        if self.increment.coefficient.is_zero() {
            return Err(SpicError::Analysis(
                "parameter sweep requires a nonzero increment".into(),
            ));
        }

        let exponent = self
            .start
            .exponent
            .min(self.stop.exponent)
            .min(self.increment.exponent);
        let start = self.start.at_exponent(exponent);
        let stop = self.stop.at_exponent(exponent);
        let increment = self.increment.at_exponent(exponent);
        if start == stop {
            return Ok(vec![self.start()]);
        }

        let ascending = stop > start;
        if ascending != (self.increment() > 0.0) {
            return Err(SpicError::Analysis(
                "parameter sweep increment must advance toward the stop value".into(),
            ));
        }
        if self.start() == self.stop() {
            return Err(grid_advance_error());
        }

        // Both differences have the same sign, so integer division floors the count.
        let intervals = (&stop - &start) / &increment;
        let count = intervals
            .to_usize()
            .filter(|&intervals| intervals < MAX_INCREMENT_SAMPLES)
            .map(|intervals| intervals + 1)
            .ok_or_else(|| {
                SpicError::Analysis(format!(
                    ".STEP PARAM grid exceeds {MAX_INCREMENT_SAMPLES} samples"
                ))
            })?;

        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| SpicError::Analysis("cannot allocate parameter sweep samples".into()))?;
        let mut previous = self.start();
        let mut current = start;
        values.push(previous);
        for _ in 1..count {
            current += &increment;
            let on_stop = current == stop;
            let value = if on_stop {
                self.stop()
            } else {
                decimal_value(&current, exponent).ok_or_else(grid_advance_error)?
            };
            if (ascending && value <= previous)
                || (!ascending && value >= previous)
                || (!on_stop && value == self.stop())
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
    SpicError::Analysis(
        "parameter sweep grid cannot advance within its representable bounds".into(),
    )
}

#[derive(Clone, Debug, PartialEq)]
struct Decimal {
    coefficient: BigInt,
    exponent: i32,
    value: f64,
}

impl Decimal {
    fn parse(input: &str) -> Option<Self> {
        if input.len() > MAX_LITERAL_BYTES {
            return None;
        }
        let input = input.trim();
        let negative = input.starts_with('-');
        let unsigned = input.strip_prefix(['+', '-']).unwrap_or(input);
        let mantissa_end = unsigned
            .bytes()
            .take_while(|byte| byte.is_ascii_digit() || *byte == b'.')
            .count();
        let (mantissa, tail) = unsigned.split_at(mantissa_end);
        let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let (exponent, suffix) = exponent_and_suffix(tail)?;

        let digits = format!("{integer}{fraction}");
        if digits.is_empty()
            || !digits.bytes().all(|byte| byte.is_ascii_digit())
            || !suffix.bytes().all(|byte| byte.is_ascii_alphabetic())
        {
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
        let scale = spice_scale(suffix.chars()).1;
        let exponent =
            exponent.checked_add(scale + trailing_zeros as i32 - fraction.len() as i32)?;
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

fn exponent_and_suffix(tail: &str) -> Option<(i32, &str)> {
    let Some(after_marker) = tail.strip_prefix(['e', 'E']) else {
        return Some((0, tail));
    };
    let digits = after_marker
        .strip_prefix(['+', '-'])
        .unwrap_or(after_marker);
    let mantissa_end =
        after_marker.len() - digits.len() + digits.bytes().take_while(u8::is_ascii_digit).count();
    let (exponent, suffix) = after_marker.split_at(mantissa_end);
    Some((exponent.parse().ok()?, suffix))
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
    fn exact_grid_handles_opposite_finite_extremes_and_scaled_subnormals() {
        let max = "1.7976931348623157e308";
        let step = ParameterStep::from_literals("G", &format!("-{max}"), max, max).unwrap();
        assert_eq!(step.increment_grid().unwrap(), [-f64::MAX, 0.0, f64::MAX]);

        let step = ParameterStep::from_literals("G", "1e-330T", "3e-318", "1e-318").unwrap();
        assert_eq!(step.increment_grid().unwrap(), [1e-318, 2e-318, 3e-318]);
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
        let error = step.increment_grid().unwrap_err();
        assert!(error.to_string().contains("cannot advance"));
    }
}
