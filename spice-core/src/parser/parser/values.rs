use crate::expression::{evaluate_with_params, parse_behavioral_expr, Expr};
use std::collections::HashMap;

impl<'a> super::NetlistParser<'a> {
    pub(crate) fn finite_literal(operand: &str) -> Option<f64> {
        let value = match parse_behavioral_expr(operand)? {
            Expr::Number(value) => value,
            Expr::Neg(ref value) => match **value {
                Expr::Number(value) => -value,
                _ => return None,
            },
            _ => return None,
        };
        value.is_finite().then_some(value)
    }

    pub(crate) fn split_line(line: &str) -> Vec<&str> {
        line.split_whitespace().filter(|s| !s.is_empty()).collect()
    }

    pub(crate) fn split_line_before_comment(line: &str) -> Vec<&str> {
        Self::split_line(
            line.split_once(';')
                .map_or(line, |(statement, _)| statement),
        )
    }

    pub fn parse_value(s: &str) -> f64 {
        let s = s.trim();
        let upper = s.to_uppercase();

        if upper.ends_with("MEG") {
            let num_part = &s[..s.len() - 3];
            if let Ok(num) = num_part.parse::<f64>() {
                return num * 1e6;
            }
        }

        let mut multiplier = 1.0;
        let mut num_part = s;

        if let Some(last) = s.chars().last() {
            multiplier = match last {
                'T' | 't' => 1e12,
                'G' | 'g' => 1e9,
                'K' | 'k' => 1e3,
                'M' | 'm' => 1e-3,
                'U' | 'u' => 1e-6,
                'N' | 'n' => 1e-9,
                'P' | 'p' => 1e-12,
                'F' | 'f' => 1e-15,
                _ => 1.0,
            };

            if last.is_ascii_alphabetic() {
                num_part = &s[..s.len() - last.len_utf8()];
            }
        }

        num_part.parse::<f64>().unwrap_or(0.0) * multiplier
    }

    pub(crate) fn eval_param_value(s: &str, params: &HashMap<String, f64>) -> f64 {
        if Self::looks_like_spice_number(s) {
            return Self::parse_value(s);
        }
        if let Some(value) = evaluate_with_params(s, params) {
            return value;
        }
        Self::parse_value(s)
    }

    pub(crate) fn looks_like_spice_number(s: &str) -> bool {
        let trimmed = s.trim();
        trimmed
            .chars()
            .next()
            .map(|c| c.is_ascii_digit() || c == '.' || c == '+' || c == '-')
            .unwrap_or(false)
            && trimmed.chars().any(|c| c.is_ascii_alphabetic())
    }

    pub(crate) fn parse_param_line(line: &str, params: &mut HashMap<String, f64>) {
        let rest = line.strip_prefix(".PARAM").unwrap_or(line);
        let parts: Vec<&str> = Self::split_line(rest);

        for part in parts {
            if let Some((key, value_str)) = part.split_once('=') {
                let key = key.trim().to_uppercase();
                let value_str = value_str.trim();

                if let Some(value) = evaluate_with_params(value_str, params) {
                    params.insert(key, value);
                } else if let Ok(value) = value_str.parse::<f64>() {
                    params.insert(key, value);
                }
            }
        }
    }
}
