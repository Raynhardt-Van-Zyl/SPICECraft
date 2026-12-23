use super::nodes;
use crate::{
    circuit::{
        elements::{BehavioralCurrentSource, BehavioralVoltageSource, VoltageSource},
        is_ground, Circuit,
    },
    expression::{parse_behavioral_checked, EvalContext, Expr},
    parser::NetlistParser,
    Result, SpicError,
};
use std::collections::HashMap;

pub(super) fn assemble_behavioral_source(
    parts: &[&str],
    params: &HashMap<String, f64>,
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
) -> Result<()> {
    let [name, positive, negative, spec @ ..] = parts else {
        return Err(SpicError::Parse(
            "behavioral source requires two nodes and a value".to_string(),
        ));
    };
    if let Some(signal) = BehavioralSignal::polynomial(parts, params) {
        let node_p = nodes::get_or_create_node(positive, node_map, circuit);
        let node_n = nodes::get_or_create_node(negative, node_map, circuit);
        let mut signal = signal?;
        signal.bind_references(str::to_string, str::to_string);
        signal.add_to_circuit(name, [node_p, node_n], params, circuit);
        return Ok(());
    }
    let mut signal = BehavioralSignal::parse(spec, params).map_err(|error| match error {
        SpicError::Parse(message) => {
            SpicError::Parse(format!("behavioral source '{name}': {message}"))
        }
        error => error,
    })?;
    signal.bind_references(str::to_string, str::to_string);
    let node_p = nodes::get_or_create_node(positive, node_map, circuit);
    let node_n = nodes::get_or_create_node(negative, node_map, circuit);
    signal.add_to_circuit(name, [node_p, node_n], params, circuit);
    Ok(())
}

#[derive(Clone, Debug)]
pub(in crate::netlist) enum BehavioralSignal {
    Dc(f64),
    Voltage(Expr),
    Current(Expr),
}

impl BehavioralSignal {
    /// Read a `POLY(n)` form of an E, F, G or H card.
    pub(in crate::netlist) fn polynomial(
        fields: &[&str],
        params: &HashMap<String, f64>,
    ) -> Option<Result<Self>> {
        let source = NetlistParser::polynomial_source(fields, params)?;
        Some(source.map(|(is_current, value)| {
            if is_current {
                Self::Current(value)
            } else {
                Self::Voltage(value)
            }
        }))
    }

    pub(in crate::netlist) fn parse(parts: &[&str], params: &HashMap<String, f64>) -> Result<Self> {
        let spec = parts.join(" ");
        let spec = spec
            .split_once(';')
            .map_or(spec.as_str(), |(value, _)| value)
            .trim();
        let mut fields = spec.splitn(2, char::is_whitespace);
        if fields
            .next()
            .is_some_and(|field| field.eq_ignore_ascii_case("DC"))
        {
            let value = fields.next().unwrap_or_default().trim();
            let context = EvalContext {
                params: params.clone(),
                ..EvalContext::default()
            };
            return parse_behavioral_checked(value)
                .map_err(|error| SpicError::Parse(error.to_string()))?
                .and_then(|expression| expression.evaluate(&context))
                .filter(|value| value.is_finite())
                .map(Self::Dc)
                .ok_or_else(|| {
                    SpicError::Parse(format!("invalid behavioral source DC value '{value}'"))
                });
        }

        let (is_current, expr_text) = Self::split_assignment(spec);
        let expression = parse_behavioral_checked(expr_text.trim())
            .map_err(|error| SpicError::Parse(error.to_string()))?
            .ok_or_else(|| {
                SpicError::Parse(format!(
                    "invalid behavioral source expression '{}'",
                    expr_text.trim()
                ))
            })?;
        expression.validate_behavioral(params).map_err(|reason| {
            SpicError::Parse(format!(
                "invalid behavioral source expression '{}': {reason}",
                expr_text.trim()
            ))
        })?;

        Ok(if is_current {
            Self::Current(expression)
        } else {
            Self::Voltage(expression)
        })
    }

    /// Return whether this card drives current and the expression text.
    /// Bare expressions and the legacy DC form both drive voltage.
    pub(super) fn split_assignment(spec: &str) -> (bool, &str) {
        match spec.split_once('=') {
            Some((kind, value)) if kind.trim().eq_ignore_ascii_case("I") => (true, value),
            Some((kind, value)) if kind.trim().eq_ignore_ascii_case("V") => (false, value),
            _ => (false, spec),
        }
    }

    pub(super) fn bind_references(
        &mut self,
        mut node: impl FnMut(&str) -> String,
        mut branch: impl FnMut(&str) -> String,
    ) {
        match self {
            Self::Voltage(expression) | Self::Current(expression) => {
                let mut node = |name: &str| {
                    let bound = node(name);
                    if is_ground(&bound) {
                        "0".to_string()
                    } else {
                        bound
                    }
                };
                expression.bind_circuit_references(&mut node, &mut branch);
            }
            Self::Dc(_) => {}
        }
    }

    /// Names of the branches whose current sets the signal.
    pub(super) fn branches(&self) -> Vec<String> {
        let mut names = Vec::new();
        if let Self::Voltage(expression) | Self::Current(expression) = self {
            expression.clone().bind_circuit_references(
                &mut |node| node.to_string(),
                &mut |branch| {
                    names.push(branch.to_string());
                    branch.to_string()
                },
            );
        }
        names
    }

    pub(super) fn add_to_circuit(
        self,
        name: &str,
        [node_p, node_n]: [usize; 2],
        params: &HashMap<String, f64>,
        circuit: &mut Circuit,
    ) {
        circuit.add_element(match self {
            Self::Dc(value) => Box::new(VoltageSource::dc(name, node_p, node_n, value)),
            Self::Voltage(expression) => Box::new(
                BehavioralVoltageSource::new(name, node_p, node_n, expression)
                    .with_params(params.clone()),
            ),
            Self::Current(expression) => Box::new(
                BehavioralCurrentSource::new(name, node_p, node_n, expression)
                    .with_params(params.clone()),
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_legacy_dc_and_voltage_forms() {
        let params = HashMap::from([("LEVEL".to_string(), 3.0)]);
        assert!(matches!(
            BehavioralSignal::parse(&["dc", "{LEVEL}"], &params),
            Ok(BehavioralSignal::Dc(3.0))
        ));
        let Ok(BehavioralSignal::Voltage(expression)) =
            BehavioralSignal::parse(&["{LEVEL + 1}", ";", "load"], &params)
        else {
            panic!("expected an implicit voltage expression");
        };
        let ctx = EvalContext::new().with_param("LEVEL", 3.0);
        assert_eq!(expression.evaluate(&ctx), Some(4.0));
    }

    #[test]
    fn rejects_missing_or_invalid_dc_value() {
        for spec in ["DC", "DC @", "DC 1 garbage", "DC {UNKNOWN}", "DC 1e309"] {
            assert!(
                matches!(
                    BehavioralSignal::parse(&[spec], &HashMap::new()),
                    Err(SpicError::Parse(_))
                ),
                "{spec}"
            );
        }
    }

    #[test]
    fn validates_static_terms_with_or_without_live_references() {
        let params = HashMap::from([("LEVEL".to_string(), 3.0)]);
        for (spec, diagnostic) in [
            ("V={V(in) + MISSING}", "unknown global parameter 'MISSING'"),
            ("I={BOGUS(1)}", "unsupported function 'BOGUS'"),
            ("V={SIN(1,2)}", "'SIN' with two arguments"),
            ("V={4/0}", "constant expression has no finite value"),
            (
                "V={TIME + (4/0)}",
                "constant expression has no finite value",
            ),
            (
                "V={TIME(SQRT(-1))}",
                "constant expression has no finite value",
            ),
            (
                "I={IF(TIME, V(in), EXP(1000))}",
                "constant expression has no finite value",
            ),
            ("V={1e309}", "numeric literal has no finite value"),
        ] {
            assert!(
                matches!(BehavioralSignal::parse(&[spec], &params), Err(SpicError::Parse(message)) if message.contains(diagnostic)),
                "{spec}"
            );
        }

        assert!(BehavioralSignal::parse(&["V={IF(TIME, V(in), PI(LEVEL))}"], &params).is_ok());
        assert!(BehavioralSignal::parse(&["I={MAX(2, LEVEL)}"], &params).is_ok());
    }

    #[test]
    fn assembles_current_payload_with_bound_names_and_terminal_indices() {
        let mut circuit = Circuit::new("current expression");
        let connected = circuit.get_or_create_node("connected");
        let params = HashMap::from([("SCALE".to_string(), 2.0)]);
        let mut signal = BehavioralSignal::parse(&["i", "=", "{V(pin) * SCALE}"], &params)
            .expect("current expression should parse");
        signal.bind_references(|_| "connected".to_string(), str::to_string);
        signal.add_to_circuit("X1.B1", [connected, 0], &params, &mut circuit);
        let element = circuit.elements()[0]
            .as_any()
            .downcast_ref::<BehavioralCurrentSource>()
            .expect("current source should retain its type");

        assert_eq!(element.name, "X1.B1");
        assert_eq!([element.node_p, element.node_n], [connected, 0]);
        let ctx = EvalContext::new()
            .with_node_voltage("connected", 3.0)
            .with_param("SCALE", element.params["SCALE"]);
        assert_eq!(element.expression.evaluate(&ctx), Some(6.0));
    }

    #[test]
    fn invalid_source_is_rejected_before_nodes_are_created() {
        let mut circuit = Circuit::new("invalid expression");
        let result = assemble_behavioral_source(
            &["B1", "p", "0", "V={3", "words}"],
            &HashMap::new(),
            &mut circuit,
            &mut HashMap::new(),
        );

        assert!(
            matches!(result, Err(SpicError::Parse(message)) if message.contains("'B1'") && message.contains("{3 words}"))
        );
        assert_eq!(circuit.get_node_index("p"), None);
        assert!(circuit.elements().is_empty());
    }
}
