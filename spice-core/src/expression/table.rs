//! Piecewise linear functions `table(x, x1,y1, x2,y2, ...)` and `pwl(...)`.
//!
//! Both are straight between two points. Outside the points `table` keeps the
//! first or the last value, as in PSPICE, and `pwl` goes on with the slope of
//! the first or the last segment, as in the B sources of ngspice 44.2.
use super::{EvalContext, Expr};

/// Joins the values of a call. No text can produce a function of this name.
const LIST: &str = ",";
pub(crate) const TOO_FEW: &str = "the table needs at least two points";

pub(crate) fn is_table(name: &str) -> bool {
    name.eq_ignore_ascii_case("TABLE") || is_pwl(name)
}

fn is_pwl(name: &str) -> bool {
    name.eq_ignore_ascii_case("PWL")
}

/// Store a call as a function of the input and a balanced tree of its values.
/// The tree is shallow, and a call without values is a function of the input.
pub(crate) fn call(name: &str, input: Expr, mut values: Vec<Expr>) -> Expr {
    while values.len() > 1 {
        let mut pairs = values.into_iter();
        let mut next = Vec::new();
        while let Some(left) = pairs.next() {
            next.push(match pairs.next() {
                Some(right) => Expr::Func2(LIST.into(), Box::new(left), Box::new(right)),
                None => left,
            });
        }
        values = next;
    }
    let name = name.to_ascii_uppercase();
    match values.pop() {
        Some(list) => Expr::Func2(name, Box::new(input), Box::new(list)),
        None => Expr::Func(name, Box::new(input)),
    }
}

fn collect<'a>(list: &'a Expr, values: &mut Vec<&'a Expr>) {
    match list {
        Expr::Func2(name, left, right) if name == LIST => {
            collect(left, values);
            collect(right, values);
        }
        value => values.push(value),
    }
}

/// The value of one coordinate, which cannot change during a run.
pub(crate) fn coordinate(value: &Expr, context: &EvalContext) -> Result<f64, String> {
    // Most points are numbers, and every trial of a run reads them.
    match value {
        Expr::Number(number) if number.is_finite() => return Ok(*number),
        Expr::Neg(value) => return coordinate(value, context).map(|value| -value),
        _ => {}
    }
    if value.requires_runtime_values(context)? {
        return Err("the points of a table must be constant".into());
    }
    value
        .evaluate(context)
        .filter(|value| value.is_finite())
        .ok_or_else(|| "a point of the table has no finite value".into())
}

/// The points of one call with a slope for every segment.
pub(crate) struct Table {
    points: Vec<[f64; 2]>,
    extrapolates: bool,
}

impl Table {
    pub(crate) fn read(name: &str, list: &Expr, context: &EvalContext) -> Result<Self, String> {
        let mut leaves = Vec::new();
        collect(list, &mut leaves);
        let values = leaves.into_iter().map(|leaf| coordinate(leaf, context));
        let values = values.collect::<Result<Vec<_>, _>>()?;
        Self::new(name, &values).map_err(|(_, reason)| reason)
    }

    /// Check the coordinates. An error has the index of the value to blame.
    pub(crate) fn new(name: &str, values: &[f64]) -> Result<Self, (usize, String)> {
        let last = values.len().saturating_sub(1);
        if values.len() % 2 == 1 {
            let reason = format!("the table has {} values, write pairs", values.len());
            return Err((last, reason));
        }
        if values.len() < 4 {
            return Err((last, TOO_FEW.into()));
        }
        let points = values.as_chunks::<2>().0.to_vec();
        for (index, pair) in points.windows(2).enumerate() {
            let ([a, _], [b, _]) = (pair[0], pair[1]);
            let blamed = 2 * (index + 1);
            if b < a {
                let reason = format!("the table input {b:e} comes after {a:e}, sort the points");
                return Err((blamed, reason));
            }
            if b == a {
                if is_pwl(name) && (index == 0 || index + 2 == points.len()) {
                    let reason = "the table pwl() cannot start or end with a jump";
                    return Err((blamed, reason.into()));
                }
            } else if !((b - a).is_finite() && slope(pair[0], pair[1]).is_finite()) {
                let reason = format!("the table has no finite slope between {a:e} and {b:e}");
                return Err((blamed, reason));
            }
        }
        Ok(Self {
            points,
            extrapolates: is_pwl(name),
        })
    }

    /// Value and slope. A point belongs to the segment on its right, and the
    /// last of several points with the same input counts, as in ngspice 44.2.
    pub(crate) fn at(&self, x: f64) -> (f64, f64) {
        if x.is_nan() {
            return (x, x);
        }
        let last = self.points.len() - 1;
        let mut next = self.points.partition_point(|point| point[0] <= x);
        if self.extrapolates {
            next = next.clamp(1, last);
        }
        if next == 0 {
            return (self.points[0][1], 0.0);
        }
        if next > last {
            return (self.points[last][1], 0.0);
        }
        let (a, b) = (self.points[next - 1], self.points[next]);
        // A flat segment keeps its value exactly.
        let value = a[1] + (b[1] - a[1]) * ((x - a[0]) / (b[0] - a[0]));
        (value, slope(a, b))
    }

    /// For each jump of the table, whether the input has reached it.
    pub(crate) fn jumps(&self, x: f64) -> impl Iterator<Item = bool> + '_ {
        let pairs = self.points.windows(2);
        pairs
            .filter(|pair| pair[0][0] == pair[1][0])
            .map(move |pair| x >= pair[0][0])
    }
}

fn slope(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[1] - a[1]) / (b[0] - a[0])
}

#[cfg(test)]
mod tests;
