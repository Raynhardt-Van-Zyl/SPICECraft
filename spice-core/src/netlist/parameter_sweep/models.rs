//! Compile the live model assignments once. The registry resolves model
//! names case-insensitively, with the last declaration taking precedence.
use super::{
    finite_value, parameter_names, ComponentPayload, EvalContext, Expr, NetlistDocument,
    NetlistParser,
};
use crate::{
    netlist::{ignored_threshold_sign, ModelSpec},
    SpicError,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub(super) struct ModelBindings {
    assignments: Vec<(usize, String, Expr)>,
}

impl ModelBindings {
    pub(super) fn compile(
        document: &NetlistDocument,
        context: &EvalContext,
        targets: &mut HashSet<String>,
    ) -> Result<Self, String> {
        let mut users: HashMap<String, Vec<&ComponentPayload>> = HashMap::new();
        for component in &document.components {
            let name = match &component.payload {
                ComponentPayload::TemperatureResistor(spec) => spec.model.as_ref(),
                ComponentPayload::Diode { model }
                | ComponentPayload::Bjt { model, .. }
                | ComponentPayload::Jfet { model } => model.as_ref(),
                ComponentPayload::Mosfet { model, .. }
                | ComponentPayload::ScaledJfet { model, .. }
                | ComponentPayload::Switch { model, .. }
                | ComponentPayload::InitiallyOnSwitch { model, .. } => Some(model),
                _ => None,
            };
            if let Some(name) = name {
                users
                    .entry(name.to_uppercase())
                    .or_default()
                    .push(&component.payload);
            }
        }

        let mut assignments = Vec::new();
        for (index, model) in document.models.iter().enumerate().rev() {
            let Some(instances) = users.remove(&model.name.to_uppercase()) else {
                continue;
            };
            let expressions = NetlistParser::model_expressions(&model.source_line, context)
                .map_err(|error| error.to_string())?;
            for (key, expression) in expressions {
                let mut names = HashSet::new();
                parameter_names(&expression, &mut names);
                if names.is_empty() {
                    continue;
                }
                if finite_value(&expression, context).as_ref() != model.parameters.get(&key) {
                    return Err(format!(
                        "parameter sweep cannot reproduce .MODEL '{}' parameter '{key}'",
                        model.name
                    ));
                }
                if active_parameter(model, &key, &instances)? {
                    targets.extend(names);
                }
                assignments.push((index, key, expression));
            }
        }
        if let Some(name) = users.keys().min() {
            return Err(format!(
                "parameter sweep requires a declared .MODEL for '{name}'"
            ));
        }
        Ok(Self { assignments })
    }

    /// Reuse the nominal model slice when no live assignment depends on a global.
    pub(super) fn evaluate(
        &self,
        nominal: &[ModelSpec],
        context: &EvalContext,
    ) -> crate::Result<Option<Vec<ModelSpec>>> {
        if self.assignments.is_empty() {
            return Ok(None);
        }
        let mut models = nominal.to_vec();
        for (index, key, expression) in &self.assignments {
            let model = &mut models[*index];
            let value = finite_value(expression, context).ok_or_else(|| {
                SpicError::Analysis(format!(
                    "parameter sweep .MODEL '{}' parameter '{key}' has no finite result",
                    model.name
                ))
            })?;
            let switch = ["SW", "CSW"]
                .iter()
                .any(|kind| model.kind.eq_ignore_ascii_case(kind));
            if switch && value < 0. && matches!(key.as_str(), "RON" | "ROFF") {
                return Err(SpicError::Analysis(format!(
                    "parameter sweep .MODEL '{}' {key} must not be negative, got {value}",
                    model.name
                )));
            }
            model.parameters.insert(key.clone(), value);
        }
        // The nominal model shows that the author expects enhancement mode.
        for (model, nominal) in models.iter().zip(nominal) {
            if ignored_threshold_sign(&nominal.kind, &nominal.parameters).is_some() {
                continue;
            }
            if let Some((key, value)) = ignored_threshold_sign(&model.kind, &model.parameters) {
                return Err(SpicError::Analysis(format!(
                    "parameter sweep .MODEL '{}' {key}={value} makes the {} a depletion device, \
                     which is not supported",
                    model.name, model.kind
                )));
            }
        }
        Ok(Some(models))
    }
}

// A dependency on an ignored key, a shadowed alias or a field overridden by
// every instance must not qualify an otherwise unused parameter as a target.
fn active_parameter(
    model: &ModelSpec,
    key: &str,
    instances: &[&ComponentPayload],
) -> Result<bool, String> {
    let has = |name: &str| model.parameters.contains_key(name);
    let kind = model.kind.to_ascii_uppercase();
    let supported = match (kind.as_str(), key) {
        ("R" | "RES", "TC" | "TC1") => instances.iter().any(|instance| {
            matches!(instance, ComponentPayload::TemperatureResistor(spec) if spec.tc1.is_none())
        }),
        ("R" | "RES", "TC2") => instances.iter().any(|instance| {
            matches!(instance, ComponentPayload::TemperatureResistor(spec) if spec.tc2.is_none())
        }),
        ("NMOS" | "PMOS", "W" | "L") => instances.iter().any(|instance| {
            matches!(instance, ComponentPayload::Mosfet { parameters, .. } if !parameters.contains_key(key))
        }),
        ("NMOS" | "PMOS", "CJ") => !has("CBD") || !has("CBS"),
        ("D" | "DIODE" | "NPN" | "PNP", "JS") => !has("IS"),
        ("D" | "DIODE", "CJ0") => !has("CJO"),
        ("D" | "DIODE", "CJ") => !has("CJO") && !has("CJ0"),
        ("D" | "DIODE", "PB") => !has("VJ"),
        ("D" | "DIODE", "MJ") => !has("M"),
        ("NPN" | "PNP", "BETA") => !has("BF"),
        ("NPN" | "PNP", "PE") => !has("VJE"),
        ("NPN" | "PNP", "PC") => !has("VJC"),
        ("NPN" | "PNP", "ME") => !has("MJE"),
        ("NPN" | "PNP", "MC") => !has("MJC"),
        ("NPN" | "PNP", "IK") => !has("IKF"),
        ("NPN" | "PNP", "NE") => has("ISE") || has("C2"),
        ("NPN" | "PNP", "NC") => has("ISC") || has("C4"),
        ("NPN" | "PNP", "C2") => !has("ISE"),
        ("NPN" | "PNP", "C4") => !has("ISC"),
        ("NPN" | "PNP", "XTF") => has("TF"),
        ("NPN" | "PNP", "ITF" | "VTF") => has("TF") && has("XTF"),
        ("NMOS" | "PMOS" | "NJF" | "NJFET" | "JFET" | "PJF" | "PJFET", "VT0") => !has("VTO"),
        ("NJF" | "NJFET" | "JFET" | "PJF" | "PJFET", "TCV") => !has("VTOTC"),
        ("NJF" | "NJFET" | "JFET" | "PJF" | "PJFET", "BEX") => !has("BETATCE"),
        ("SW", "VTH") => !has("VT"),
        // The registry also reads a voltage threshold on CSW, and first.
        ("CSW", "IT") => !has("VT") && !has("VTH"),
        ("CSW", "ITH") => !has("VT") && !has("VTH") && !has("IT"),
        ("SW", "RON" | "ROFF" | "VT" | "VH") | ("CSW", "RON" | "ROFF" | "IH") => true,
        // The resistor and JFET registries reject unrecognized parameters.
        ("R" | "RES" | "NJF" | "NJFET" | "JFET" | "PJF" | "PJFET", _) => true,
        ("D" | "DIODE", "IS" | "N" | "RS" | "BV" | "IBV" | "NBV" | "CJO" | "VJ" | "M" | "FC" | "TT" | "TNOM" | "EG" | "XTI" | "VT") => true,
        ("NPN" | "PNP", "IS" | "BF" | "BR" | "VJE" | "VJC" | "MJE" | "MJC" | "FC" | "CJE" | "CJC" | "TF" | "TR" | "VAF" | "VA" | "VAR" | "VB" | "TNOM" | "EG" | "XTI" | "XTB" | "IKF" | "IKR" | "ISE" | "ISC" | "RB" | "RC" | "RE") => true,
        ("NMOS" | "PMOS", "IS" | "JS" | "VTO" | "KP" | "LAMBDA" | "GAMMA" | "PHI" | "TNOM" | "LD" | "CGSO" | "CGDO" | "CGBO" | "CBS" | "CBD" | "CJSW" | "PB" | "MJ" | "MJSW" | "FC") => true,
        _ => return Err(format!("parameter sweep does not support .MODEL '{}' parameter '{key}'", model.name)),
    };
    Ok(supported)
}
