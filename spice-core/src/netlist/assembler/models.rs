use crate::{
    circuit::elements::{BJTModel, BJTPolarity, JFETModel, MosfetModel, MosfetPolarity, IS, N, VT},
    netlist::{ModelSpec, NetlistDocument},
    Result, SpicError,
};
use std::collections::HashMap;

pub(super) struct ModelRegistry<'a> {
    models: HashMap<String, &'a ModelSpec>,
}

impl<'a> ModelRegistry<'a> {
    pub(super) fn from_document(document: &'a NetlistDocument) -> Self {
        Self::from_specs(&document.models)
    }

    pub(super) fn from_specs(models: &'a [ModelSpec]) -> Self {
        let models = models
            .iter()
            .map(|model| (model.name.to_uppercase(), model))
            .collect();
        Self { models }
    }

    pub(super) fn switch_model(&self, model_name: &str) -> Result<SwitchModel> {
        let model = self.model(model_name)?;
        require_model_kind(model, &["SW", "CSW"])?;
        Ok(SwitchModel {
            on_resistance: model_parameter(model, &["RON"]).unwrap_or(1.0),
            off_resistance: model_parameter(model, &["ROFF"]).unwrap_or(1e9),
            threshold: model_parameter(model, &["VT", "VTH", "IT", "ITH"]).unwrap_or(0.0),
        })
    }

    pub(super) fn diode_model(&self, model_name: &str) -> Result<DiodeModel> {
        let model = self.model(model_name)?;
        require_model_kind(model, &["D", "DIODE"])?;
        Ok(DiodeModel {
            saturation_current: model_parameter(model, &["IS", "JS"]).unwrap_or(IS).abs(),
            thermal_voltage: model_parameter(model, &["VT", "VJ"])
                .unwrap_or(VT)
                .abs()
                .max(1e-12),
            emission_coefficient: model_parameter(model, &["N"]).unwrap_or(N).abs().max(1e-12),
            series_resistance: model_parameter(model, &["RS"]).unwrap_or(0.0).max(0.0),
        })
    }

    pub(super) fn mosfet_model(&self, model_name: &str) -> Result<MosfetModel> {
        let model = self.model(model_name)?;
        require_model_kind(model, &["NMOS", "PMOS"])?;
        let polarity = match normalized_model_kind(model).as_str() {
            "PMOS" => MosfetPolarity::Pmos,
            _ => MosfetPolarity::Nmos,
        };
        let mut mosfet_model = MosfetModel {
            polarity,
            vt0: if polarity == MosfetPolarity::Pmos {
                -0.7
            } else {
                0.7
            },
            ..MosfetModel::default()
        };

        if let Some(value) = model_parameter(model, &["VTO", "VT0"]) {
            mosfet_model.vt0 = value;
        }
        if let Some(value) = model_parameter(model, &["KP"]) {
            mosfet_model.kp = value;
        }
        if let Some(value) = model_parameter(model, &["LAMBDA"]) {
            mosfet_model.lambda = value;
        }
        if let Some(value) = model_parameter(model, &["GAMMA"]) {
            mosfet_model.gamma = value;
        }
        if let Some(value) = model_parameter(model, &["PHI"]) {
            mosfet_model.phi = value;
        }
        if let Some(value) = model_parameter(model, &["W"]) {
            mosfet_model.width = value;
        }
        if let Some(value) = model_parameter(model, &["L"]) {
            mosfet_model.length = value;
        }

        Ok(mosfet_model)
    }

    pub(super) fn bjt_model(&self, model_name: &str) -> Result<BJTModel> {
        let model = self.model(model_name)?;
        require_model_kind(model, &["NPN", "PNP"])?;
        let polarity = match normalized_model_kind(model).as_str() {
            "PNP" => BJTPolarity::Pnp,
            _ => BJTPolarity::Npn,
        };
        let mut bjt_model = BJTModel {
            polarity,
            ..BJTModel::default()
        };

        if let Some(value) = model_parameter(model, &["IS", "JS"]) {
            bjt_model.is = value.abs();
        }
        if let Some(value) = model_parameter(model, &["BF", "BETA"]) {
            bjt_model.bf = value.abs().max(1e-12);
        }
        if let Some(value) = model_parameter(model, &["BR"]) {
            bjt_model.br = value.abs().max(1e-12);
        }
        if let Some(value) = model_parameter(model, &["VJE", "PE"]) {
            bjt_model.vje = value.abs().max(1e-12);
        }
        if let Some(value) = model_parameter(model, &["VJC", "PC"]) {
            bjt_model.vjc = value.abs().max(1e-12);
        }
        if let Some(value) = model_parameter(model, &["CJE", "C2"]) {
            bjt_model.cje = value.abs();
        }
        if let Some(value) = model_parameter(model, &["CJC", "C4"]) {
            bjt_model.cjc = value.abs();
        }
        if let Some(value) = model_parameter(model, &["TF"]) {
            bjt_model.tf = value.abs();
        }
        if let Some(value) = model_parameter(model, &["TR"]) {
            bjt_model.tr = value.abs();
        }
        if let Some(value) = model_parameter(model, &["VAF", "VA"]) {
            bjt_model.vaf = value;
        }
        if let Some(value) = model_parameter(model, &["VAR", "VB"]) {
            bjt_model.var = value;
        }
        if let Some(value) = model_parameter(model, &["TNOM"]) {
            bjt_model.tnom = value;
        }

        Ok(bjt_model)
    }

    pub(super) fn jfet_model(&self, model_name: &str) -> Result<JFETModel> {
        let model = self.model(model_name)?;
        require_model_kind(model, &["NJF", "PJF", "JFET"])?;
        Ok(JFETModel::default())
    }

    pub(super) fn contains_model_kind(&self, model_name: &str, kinds: &[&str]) -> bool {
        self.models
            .get(&model_name.to_uppercase())
            .is_some_and(|model| {
                let model_kind = normalized_model_kind(model);
                kinds.iter().any(|kind| model_kind == *kind)
            })
    }

    pub(super) fn diode_instance_model_name(&self, parts: &[&str]) -> Option<String> {
        parts
            .iter()
            .map(|part| part.trim_matches(|c| c == '(' || c == ')').to_uppercase())
            .find(|part| self.contains_model_kind(part, &["D", "DIODE"]))
            .or_else(|| parts.first().map(|part| part.to_uppercase()))
    }

    pub(super) fn bjt_nodes_and_model<'b>(
        &self,
        parts: &'b [&'b str],
    ) -> (&'b str, Option<String>) {
        let model_idx = parts[4..]
            .iter()
            .position(|part| self.contains_model_kind(&part.to_uppercase(), &["NPN", "PNP"]))
            .map(|idx| idx + 4);

        match model_idx {
            Some(4) => ("0", Some(parts[4].to_uppercase())),
            Some(idx) => (parts[4], Some(parts[idx].to_uppercase())),
            None if parts.len() >= 6 => (parts[4], Some(parts[5].to_uppercase())),
            None => ("0", parts.get(4).map(|part| part.to_uppercase())),
        }
    }

    fn model(&self, model_name: &str) -> Result<&'a ModelSpec> {
        self.models
            .get(&model_name.to_uppercase())
            .copied()
            .ok_or_else(|| SpicError::Circuit(format!("model '{model_name}' is not defined")))
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SwitchModel {
    pub(super) on_resistance: f64,
    pub(super) off_resistance: f64,
    pub(super) threshold: f64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DiodeModel {
    pub(super) saturation_current: f64,
    pub(super) thermal_voltage: f64,
    pub(super) emission_coefficient: f64,
    pub(super) series_resistance: f64,
}

fn model_parameter(model: &ModelSpec, names: &[&str]) -> Option<f64> {
    names.iter().find_map(|name| {
        model
            .parameters
            .get(*name)
            .or_else(|| model.parameters.get(&name.to_ascii_lowercase()))
            .copied()
    })
}

fn normalized_model_kind(model: &ModelSpec) -> String {
    model
        .kind
        .split_once('(')
        .map(|(kind, _)| kind)
        .unwrap_or(&model.kind)
        .trim_matches(|value| value == '(' || value == ')')
        .to_uppercase()
}

fn require_model_kind(model: &ModelSpec, kinds: &[&str]) -> Result<()> {
    let model_kind = normalized_model_kind(model);
    if kinds.iter().any(|kind| model_kind == *kind) {
        return Ok(());
    }

    Err(SpicError::Circuit(format!(
        "model '{}' has unsupported kind '{}'",
        model.name, model.kind
    )))
}
