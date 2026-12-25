use crate::{
    circuit::elements::{
        BJTModel, BJTPolarity, BaseCharge, Bipolar, Diode, Element, GummelPoon, JFETModel,
        JFETPolarity, MosfetModel, MosfetPolarity, Resistor, BJT, JFET, VT,
    },
    circuit::{CurrentControlledSwitch, HystereticSwitch, VoltageControlledSwitch},
    netlist::{
        fault::{Checked, Fault},
        switch_hysteresis, ComponentPayload, DiodeBreakdown, ModelSpec, ResistorSpec,
    },
    Result, SpicError,
};
use std::collections::HashMap;

type ModelIndex<'a> = HashMap<String, &'a ModelSpec>;

pub(super) struct ModelRegistry<'a> {
    models: ModelIndex<'a>,
    globals: Option<&'a ModelIndex<'a>>,
    // Validate each device at the requested ambient. A model can be valid
    // there even if its temperature law cannot extrapolate to 27 °C.
    temperature_c: Option<f64>,
}

impl<'a> ModelRegistry<'a> {
    pub(super) fn from_specs(models: &'a [ModelSpec], temperature_c: Option<f64>) -> Self {
        let models = models
            .iter()
            .map(|model| (model.name.to_uppercase(), model))
            .collect();
        Self {
            models,
            globals: None,
            temperature_c,
        }
    }

    /// Build one index per definition. Instances share the index and
    /// consult the global declarations directly, never their caller's.
    pub(super) fn with_locals<'b>(&'b self, models: &'b [ModelSpec]) -> ModelRegistry<'b> {
        let mut local = ModelRegistry::from_specs(models, self.temperature_c);
        local.globals = Some(self.globals.unwrap_or(&self.models));
        local
    }

    fn lookup(&self, name: &str) -> Option<&'a ModelSpec> {
        let key = name.to_uppercase();
        // Resolve the declaration before checking kind or parameters.
        // A wrong-kind local still shadows a same-named global.
        self.models
            .get(&key)
            .or_else(|| self.globals?.get(&key))
            .copied()
    }

    pub(super) fn contains_model(&self, name: &str) -> bool {
        self.lookup(name).is_some()
    }

    /// Build a device. If its model is at fault, name the wrong parameter:
    /// without that one the device is valid. Most checks of a model compare
    /// several values, so they cannot tell themselves.
    fn build<T>(
        &self,
        model: Option<&str>,
        device: impl Fn(&ModelRegistry<'_>) -> Result<T>,
    ) -> Checked<T> {
        let error = match device(self) {
            Ok(device) => return Ok(device),
            Err(error) => error,
        };
        let mut fault = Fault::from(error);
        let Some(model) = model.and_then(|name| self.lookup(name)) else {
            return Err(fault);
        };
        let is_valid_without = |wrong: &[&String]| {
            let mut trial = model.clone();
            trial.parameters.retain(|key, _| !wrong.contains(&key));
            device(&self.with_locals(std::slice::from_ref(&trial))).is_ok()
        };
        let mut all: Vec<_> = model.parameters.keys().collect();
        all.sort_unstable();
        let mut wrong = all.clone();
        wrong.retain(|key| is_valid_without(&[key]));
        let mut choice = " or ";
        if wrong.is_empty() && is_valid_without(&all) {
            // Several are wrong. Put back each one that does no harm.
            choice = " and ";
            wrong = all;
            let mut next = 0;
            while next < wrong.len() {
                let key = wrong.remove(next);
                if !is_valid_without(&wrong) {
                    wrong.insert(next, key);
                    next += 1;
                }
            }
        }
        if let SpicError::Circuit(message) = &mut fault.error {
            // The message may be about one of them.
            let named = message
                .split(|c: char| !c.is_alphanumeric())
                .find_map(|word| wrong.iter().find(|key| key.as_str() == word));
            if let Some(key) = named.or(wrong.first()) {
                fault.model = Some((model.name.clone(), key.to_string()));
                let values: Vec<_> = wrong
                    .iter()
                    .map(|key| format!("{key}={}", model.parameters[*key]))
                    .collect();
                message.push_str(&format!(", check {}", values.join(choice)));
            }
        }
        Err(fault)
    }

    pub(super) fn resistor(
        &self,
        name: &str,
        nodes: (usize, usize),
        spec: &ResistorSpec,
    ) -> Checked<Resistor> {
        self.build(spec.model.as_deref(), |models| {
            models.build_resistor(name, nodes, spec)
        })
    }

    pub(super) fn switch_model(&self, model_name: &str) -> Checked<SwitchModel> {
        self.build(Some(model_name), |models| {
            models.build_switch_model(model_name)
        })
    }

    pub(super) fn diode(
        &self,
        name: &str,
        node_p: usize,
        node_n: usize,
        model_name: Option<&str>,
    ) -> Checked<Diode> {
        self.build(model_name, |models| {
            models.build_diode(name, node_p, node_n, model_name)
        })
    }

    pub(super) fn mosfet_model(
        &self,
        name: &str,
        model_name: &str,
        instance: &HashMap<String, f64>,
    ) -> Checked<MosfetModel> {
        self.build(Some(model_name), |models| {
            models.build_mosfet_model(name, model_name, instance)
        })
    }

    /// Terminals in collector, base, emitter and substrate order.
    pub(super) fn bipolar(
        &self,
        name: &str,
        nodes: [usize; 4],
        model_name: Option<&str>,
    ) -> Checked<Box<dyn Element>> {
        self.build(model_name, |models| {
            models.build_bipolar(name, nodes, model_name)
        })
    }

    pub(super) fn jfet(
        &self,
        name: &str,
        nodes: [usize; 3],
        payload: &ComponentPayload,
    ) -> Checked<JFET> {
        let model_name = match payload {
            ComponentPayload::Jfet { model } => model.as_deref(),
            ComponentPayload::ScaledJfet { model, .. } => Some(model.as_str()),
            _ => None,
        };
        self.build(model_name, |models| models.build_jfet(name, nodes, payload))
    }

    fn build_resistor(
        &self,
        name: &str,
        (p, n): (usize, usize),
        spec: &ResistorSpec,
    ) -> Result<Resistor> {
        if !spec.value.is_finite() || spec.value == 0.0 {
            return Err(SpicError::Circuit(format!(
                "resistor '{name}' requires a finite, nonzero nominal resistance"
            )));
        }
        let mut resistor = Resistor::new(name, p, n, spec.value);
        let (mut tc1, mut tc2, mut tnom) = (None, None, None);
        if let Some(model_name) = &spec.model {
            let model = self.lookup(model_name).ok_or_else(|| {
                SpicError::Circuit(format!(
                    "resistor model '{model_name}' for '{name}' is not defined"
                ))
            })?;
            if !matches!(normalized_model_kind(model).as_str(), "R" | "RES") {
                return Err(SpicError::Circuit(format!(
                    "resistor model '{}' for '{name}' has unsupported kind '{}'",
                    model.name, model.kind
                )));
            }
            for (key, &value) in &model.parameters {
                let slot = match key.to_ascii_uppercase().as_str() {
                    "TC" | "TC1" => &mut tc1,
                    "TC2" => &mut tc2,
                    "TNOM" if value > -273.15 => &mut tnom,
                    _ => return Err(SpicError::Circuit(format!(
                        "invalid or unsupported resistor parameter {key}={value} in model '{}' for '{name}'",
                        model.name
                    ))),
                };
                if !value.is_finite() || slot.replace(value).is_some() {
                    return Err(SpicError::Circuit(format!(
                        "invalid or repeated resistor parameter {key} in model '{}' for '{name}'",
                        model.name
                    )));
                }
            }
        }
        // A zero override is distinct from an absent coefficient. Validate
        // the combined law only at the selected temperature, never at an
        // intermediate model default that may be outside its valid range.
        resistor.tc1 = spec.tc1.or(tc1).unwrap_or(resistor.tc1);
        resistor.tc2 = spec.tc2.or(tc2).unwrap_or(resistor.tc2);
        resistor.tnom = tnom.unwrap_or(resistor.tnom);
        resistor.temperature_c = self.temperature_c.unwrap_or(resistor.temperature_c);
        if let Some(message) = resistor.validate_resistance() {
            return Err(SpicError::Circuit(message));
        }
        Ok(resistor)
    }

    fn build_switch_model(&self, model_name: &str) -> Result<SwitchModel> {
        let model = self.model(model_name)?;
        require_model_kind(model, &["SW", "CSW"])?;
        Ok(SwitchModel {
            on_resistance: model_parameter(model, &["RON"]).unwrap_or(1.0),
            off_resistance: model_parameter(model, &["ROFF"]).unwrap_or(1e12),
            threshold: model_parameter(model, &["VT", "VTH", "IT", "ITH"]).unwrap_or(0.0),
            half_width: switch_hysteresis(&normalized_model_kind(model), &model.parameters)
                .map_err(|(_, message)| {
                    SpicError::Circuit(format!("{message} in model '{}'", model.name))
                })?,
        })
    }

    fn build_diode(
        &self,
        name: &str,
        node_p: usize,
        node_n: usize,
        model_name: Option<&str>,
    ) -> Result<Diode> {
        let mut diode = Diode::new(name, node_p, node_n);
        if let Some(celsius) = self.temperature_c {
            diode.set_temperature(celsius);
        }
        let Some(model) = model_name.and_then(|name| self.lookup(name)) else {
            // A card without a model declaration uses the generic diode.
            return Ok(diode);
        };
        require_model_kind(model, &["D", "DIODE"])?;
        diode.is = model_parameter(model, &["IS", "JS"]).unwrap_or(diode.is);
        diode.n = model_parameter(model, &["N"]).unwrap_or(diode.n);
        diode.rs = model_parameter(model, &["RS"]).unwrap_or(0.0);
        let reverse = DiodeBreakdown::read(&model.parameters).map_err(|(_, message)| {
            SpicError::Circuit(format!("{message} in model '{}' for '{name}'", model.name))
        })?;
        diode.bv = reverse.bv;
        diode.ibv = reverse.ibv.unwrap_or(diode.ibv);
        diode.nbv = reverse.nbv;
        diode.cjo = model_parameter(model, &["CJO", "CJ0", "CJ"]).unwrap_or(diode.cjo);
        diode.vj = model_parameter(model, &["VJ", "PB"]).unwrap_or(diode.vj);
        diode.m = model_parameter(model, &["M", "MJ"]).unwrap_or(diode.m);
        diode.fc = model_parameter(model, &["FC"]).unwrap_or(diode.fc);
        diode.tt = model_parameter(model, &["TT"]).unwrap_or(diode.tt);
        diode.tnom = model_parameter(model, &["TNOM"]).unwrap_or(diode.tnom);
        diode.eg = model_parameter(model, &["EG"]).unwrap_or(diode.eg);
        diode.xti = model_parameter(model, &["XTI"]).unwrap_or(diode.xti);
        // Scale the default thermal voltage from 27 °C to TNOM. The junction
        // potential VJ belongs to the capacitance model and cannot stand in for VT.
        diode.vt = model_parameter(model, &["VT"]).unwrap_or(VT * ((diode.tnom + 273.15) / 300.15));
        if !diode.valid_temperature_model()
            || diode.is <= 0.0
            || diode.n <= 0.0
            || diode.vt <= 0.0
            || !diode.rs.is_finite()
            || diode.rs < 0.0
        {
            let mut message = format!(
                "invalid diode parameters in model '{}' for '{name}'",
                model.name
            );
            if let Some(bv) = diode.bv {
                message.push_str(&format!(
                    " (BV={bv}, IBV={}, NBV={})",
                    diode.ibv,
                    diode.nbv.unwrap_or(diode.n)
                ));
            }
            return Err(SpicError::Circuit(message));
        }
        Ok(diode)
    }

    fn build_mosfet_model(
        &self,
        name: &str,
        model_name: &str,
        instance: &HashMap<String, f64>,
    ) -> Result<MosfetModel> {
        // Keep the generic NMOS for legacy decks with no declaration.
        // Never replace a declared but invalid model with that default.
        let mut mos = MosfetModel::default();
        let declaration = self.lookup(model_name);
        if let Some(model) = declaration {
            require_model_kind(model, &["NMOS", "PMOS"])?;
            if model_parameter(model, &["LEVEL"]).is_some_and(|level| level != 1.0) {
                return Err(SpicError::Circuit(format!(
                    "unsupported MOSFET model '{model_name}' for '{name}': only LEVEL=1 is available"
                )));
            }
            if normalized_model_kind(model) == "PMOS" {
                mos.polarity = MosfetPolarity::Pmos;
                mos.vt0 = -mos.vt0;
            }
            mos.vt0 = model_parameter(model, &["VTO", "VT0"]).unwrap_or(mos.vt0);
            mos.kp = model_parameter(model, &["KP"]).unwrap_or(mos.kp);
            mos.lambda = model_parameter(model, &["LAMBDA"]).unwrap_or(mos.lambda);
            mos.gamma = model_parameter(model, &["GAMMA"]).unwrap_or(mos.gamma);
            mos.phi = model_parameter(model, &["PHI"]).unwrap_or(mos.phi);
            mos.tnom = model_parameter(model, &["TNOM"]).unwrap_or(mos.tnom);
            mos.ld = model_parameter(model, &["LD"]).unwrap_or(mos.ld);
            mos.cgso = model_parameter(model, &["CGSO"]).unwrap_or(mos.cgso);
            mos.cgdo = model_parameter(model, &["CGDO"]).unwrap_or(mos.cgdo);
            mos.cgbo = model_parameter(model, &["CGBO"]).unwrap_or(mos.cgbo);
            mos.pb = model_parameter(model, &["PB"]).unwrap_or(mos.pb);
            mos.mj = model_parameter(model, &["MJ"]).unwrap_or(mos.mj);
            mos.mjsw = model_parameter(model, &["MJSW"]).unwrap_or(mos.mjsw);
            mos.fc = model_parameter(model, &["FC"]).unwrap_or(mos.fc);
            mos.width = model_parameter(model, &["W"]).unwrap_or(mos.width);
            mos.length = model_parameter(model, &["L"]).unwrap_or(mos.length);
        }
        let geometry = |key: &str| {
            instance
                .get(key)
                .or_else(|| instance.get(&key.to_ascii_lowercase()))
                .copied()
        };
        mos.width = geometry("W").unwrap_or(mos.width);
        mos.length = geometry("L").unwrap_or(mos.length);
        mos.multiplier = geometry("M").unwrap_or(mos.multiplier);
        mos.temperature_c = self.temperature_c.unwrap_or(mos.temperature_c);

        let parameter = |key: &str| declaration.and_then(|model| model_parameter(model, &[key]));
        let nonnegative = |key: &str, value: Option<f64>| {
            let value = value.unwrap_or_default();
            if value.is_finite() && value >= 0.0 {
                Ok(value)
            } else {
                Err(SpicError::Circuit(format!(
                    "MOSFET {key} must be finite and nonnegative in model '{model_name}' for '{name}'"
                )))
            }
        };
        mos.is = nonnegative("IS", parameter("IS"))?;
        mos.js = nonnegative("JS", parameter("JS"))?;
        mos.drain_area = nonnegative("AD", geometry("AD"))?;
        mos.source_area = nonnegative("AS", geometry("AS"))?;
        let cj = nonnegative("CJ", parameter("CJ"))?;
        let cjsw = nonnegative("CJSW", parameter("CJSW"))?;
        let capacitance = |key: &str, density: f64, extent: f64, absolute: Option<f64>| {
            // An explicit bottom capacitance (including zero) takes precedence
            // over area density on this pin only. Sidewalls always add.
            if let Some(capacitance) = absolute {
                return Ok(capacitance);
            }
            let value = density * extent;
            if !value.is_finite() || (value == 0.0 && density > 0.0 && extent > 0.0) {
                return Err(SpicError::Circuit(format!(
                    "unrepresentable MOSFET capacitance from {key} in model '{model_name}' for '{name}'"
                )));
            }
            Ok(value)
        };
        mos.cbd = capacitance("AD", cj, mos.drain_area, parameter("CBD"))?;
        mos.cbs = capacitance("AS", cj, mos.source_area, parameter("CBS"))?;
        mos.cbd_sidewall = capacitance("PD", cjsw, nonnegative("PD", geometry("PD"))?, None)?;
        mos.cbs_sidewall = capacitance("PS", cjsw, nonnegative("PS", geometry("PS"))?, None)?;

        if !mos.ld.is_finite() || mos.ld < 0.0 || mos.effective_length() <= 0.0 {
            return Err(SpicError::Circuit(format!(
                "invalid MOSFET geometry in model '{model_name}' for '{name}': LD must be nonnegative and L - 2*LD must be positive"
            )));
        }
        if !mos.valid_temperature_model() {
            return Err(SpicError::Circuit(format!(
                "invalid MOSFET channel, geometry, capacitance or temperature in model '{model_name}' for '{name}'"
            )));
        }
        Ok(mos)
    }

    fn build_bipolar(
        &self,
        name: &str,
        [c, b, e, substrate]: [usize; 4],
        model_name: Option<&str>,
    ) -> Result<Box<dyn Element>> {
        let mut bjt = BJT::new(name, c, b, e, substrate);
        let Some(model_name) = model_name else {
            return Ok(Box::new(bjt));
        };
        bjt.model = self.bjt_model(model_name)?;
        let Some(model) = self.lookup(model_name) else {
            return Ok(Box::new(bjt));
        };
        let value = |names: &[&str], default| model_parameter(model, names).unwrap_or(default);
        let base = BaseCharge {
            ikf: value(&["IKF", "IK"], 0.0),
            ikr: value(&["IKR"], 0.0),
            ise: value(&["ISE"], 0.0),
            ne: value(&["NE"], 1.5),
            isc: value(&["ISC"], 0.0),
            nc: value(&["NC"], 2.0),
        };
        for (field, current) in [
            ("IKF", base.ikf),
            ("IKR", base.ikr),
            ("ISE", base.ise),
            ("ISC", base.isc),
        ] {
            if !current.is_finite() || current < 0.0 {
                return Err(SpicError::Circuit(format!(
                    "BJT {field} must be finite and nonnegative in model '{model_name}'"
                )));
            }
        }
        for (field, emission, leakage) in [("NE", base.ne, base.ise), ("NC", base.nc, base.isc)] {
            if leakage > 0.0 && (!emission.is_finite() || emission <= 0.0) {
                return Err(SpicError::Circuit(format!(
                    "BJT {field} must be finite and positive in model '{model_name}'"
                )));
            }
        }
        if base.is_plain() {
            return Ok(Box::new(bjt));
        }
        let element = GummelPoon::new(bjt, base);
        if !Bipolar::from(&element).valid_temperature_model() {
            return Err(SpicError::Circuit(format!(
                "BJT knee currents or leakage out of range in model '{model_name}'"
            )));
        }
        Ok(Box::new(element))
    }

    fn bjt_model(&self, model_name: &str) -> Result<BJTModel> {
        // Legacy decks can name a model without defining it. Use the generic
        // NPN only in that case. A declared but invalid model must fail.
        let mut bjt_model = BJTModel::default();
        bjt_model.temperature_c = self.temperature_c.unwrap_or(bjt_model.temperature_c);
        let Some(model) = self.lookup(model_name) else {
            return Ok(bjt_model);
        };
        require_model_kind(model, &["NPN", "PNP"])?;
        bjt_model.polarity = match normalized_model_kind(model).as_str() {
            "PNP" => BJTPolarity::Pnp,
            _ => BJTPolarity::Npn,
        };

        if let Some(value) = model_parameter(model, &["IS", "JS"]) {
            bjt_model.is = value;
        }
        if let Some(value) = model_parameter(model, &["BF", "BETA"]) {
            bjt_model.bf = value;
        }
        if let Some(value) = model_parameter(model, &["BR"]) {
            bjt_model.br = value;
        }
        if let Some(value) = model_parameter(model, &["VJE", "PE"]) {
            bjt_model.vje = value;
        }
        if let Some(value) = model_parameter(model, &["VJC", "PC"]) {
            bjt_model.vjc = value;
        }
        bjt_model.mje = model_parameter(model, &["MJE", "ME"]).unwrap_or(bjt_model.mje);
        bjt_model.mjc = model_parameter(model, &["MJC", "MC"]).unwrap_or(bjt_model.mjc);
        bjt_model.fc = model_parameter(model, &["FC"]).unwrap_or(bjt_model.fc);
        // C2 and C4 are legacy leakage factors, not capacitances in farads.
        for name in ["C2", "C4"] {
            if model_parameter(model, &[name]).is_some_and(|v| v != 0.0) {
                return Err(SpicError::Circuit(format!(
                    "unsupported BJT leakage parameter {name} in model '{model_name}'"
                )));
            }
        }
        let nonnegative = |name: &str| {
            let value = model_parameter(model, &[name]).unwrap_or(0.0);
            if value.is_finite() && value >= 0.0 {
                Ok(value)
            } else {
                Err(SpicError::Circuit(format!(
                    "BJT {name} must be finite and nonnegative in model '{model_name}'"
                )))
            }
        };
        bjt_model.cje = nonnegative("CJE")?;
        bjt_model.cjc = nonnegative("CJC")?;
        bjt_model.tf = nonnegative("TF")?;
        bjt_model.tr = nonnegative("TR")?;
        // Zero disables each Early effect. Otherwise the signed reciprocal
        // enters the transport equations and must be representable.
        let early_voltage = |name: &str, alias: &str| {
            let value = model_parameter(model, &[name, alias]).unwrap_or(0.0);
            if !value.is_finite() || (value != 0.0 && !value.recip().is_finite()) {
                return Err(SpicError::Circuit(format!(
                    "BJT {name}/{alias} in model '{model_name}' must be zero or a finite voltage with a finite reciprocal"
                )));
            }
            Ok(value)
        };
        bjt_model.vaf = early_voltage("VAF", "VA")?;
        bjt_model.var = early_voltage("VAR", "VB")?;
        bjt_model.tnom = model_parameter(model, &["TNOM"]).unwrap_or(bjt_model.tnom);
        bjt_model.eg = model_parameter(model, &["EG"]).unwrap_or(bjt_model.eg);
        bjt_model.xti = model_parameter(model, &["XTI"]).unwrap_or(bjt_model.xti);
        bjt_model.xtb = model_parameter(model, &["XTB"]).unwrap_or(bjt_model.xtb);
        if !bjt_model.valid_temperature_model() {
            return Err(SpicError::Circuit(format!(
                "invalid BJT junction or temperature parameters in model '{model_name}'"
            )));
        }

        Ok(bjt_model)
    }

    fn build_jfet(
        &self,
        name: &str,
        [d, g, s]: [usize; 3],
        payload: &ComponentPayload,
    ) -> Result<JFET> {
        let (model_name, area, multiplier) = match payload {
            ComponentPayload::Jfet { model } => (model.as_deref(), 1.0, 1.0),
            ComponentPayload::ScaledJfet {
                model,
                area,
                multiplier,
            } => (Some(model.as_str()), *area, *multiplier),
            _ => {
                return Err(SpicError::Circuit(format!(
                    "invalid JFET payload for '{name}'"
                )))
            }
        };
        let mut model = self.jfet_model(name, model_name)?;
        // Each instance owns its model. Scale its channel and both junctions
        // here so all analysis methods use the same effective parameters.
        let scale = area * multiplier;
        let beta = model.beta * scale;
        let is = model.is * scale;
        let cgs = model.cgs * scale;
        let cgd = model.cgd * scale;
        if area <= 0.0
            || multiplier <= 0.0
            || !beta.is_finite()
            || beta <= 0.0
            || !is.is_finite()
            || (model.is > 0.0 && is == 0.0)
            || !cgs.is_finite()
            || (model.cgs > 0.0 && cgs == 0.0)
            || !cgd.is_finite()
            || (model.cgd > 0.0 && cgd == 0.0)
        {
            return Err(SpicError::Circuit(format!(
                "invalid JFET scaling AREA={area} M={multiplier} for '{name}'"
            )));
        }
        model.beta = beta;
        model.is = is;
        model.cgs = cgs;
        model.cgd = cgd;
        model.temperature_c = self.temperature_c.unwrap_or(model.temperature_c);
        if !model.valid_temperature_model() {
            return Err(SpicError::Circuit(format!(
                "invalid JFET temperature parameters in model '{}' for '{name}'",
                model_name.unwrap_or("NJF")
            )));
        }
        let mut jfet = JFET::new(name, d, g, s);
        jfet.model = model;
        Ok(jfet)
    }

    fn jfet_model(&self, name: &str, model_name: Option<&str>) -> Result<JFETModel> {
        let Some(model_name) = model_name else {
            return Ok(JFETModel::default());
        };
        let Some(spec) = self.lookup(model_name) else {
            let key = model_name.to_uppercase();
            // Only generic names may be used without a declaration. An
            // actual .MODEL must take precedence even when named NJF or PJF.
            let polarity = jfet_polarity(&key).ok_or_else(|| {
                SpicError::Circuit(format!(
                    "JFET model '{model_name}' for '{name}' is not defined"
                ))
            })?;
            return Ok(JFETModel {
                polarity,
                ..JFETModel::default()
            });
        };
        let polarity = jfet_polarity(&normalized_model_kind(spec)).ok_or_else(|| {
            SpicError::Circuit(format!(
                "JFET model '{}' for '{name}' has unsupported kind '{}'",
                spec.name, spec.kind
            ))
        })?;
        let mut model = JFETModel {
            polarity,
            ..JFETModel::default()
        };
        let mut parameters = spec.parameters.iter().collect::<Vec<_>>();
        parameters.sort_unstable_by_key(|(key, _)| *key);
        for (key, &value) in parameters {
            let invalid = || {
                SpicError::Circuit(format!(
                    "invalid JFET parameter {key}={value} in model '{}' for '{name}'",
                    spec.name
                ))
            };
            if !value.is_finite() {
                return Err(invalid());
            }
            match key.to_ascii_uppercase().as_str() {
                // Both NJF and PJF use the normalized pinch-off voltage.
                "VTO" | "VT0" => model.vto = value,
                "IS" if value >= 0.0 => model.is = value,
                "BETA" if value > 0.0 => model.beta = value,
                "LAMBDA" if value >= 0.0 => model.lambda = value,
                "PB" if value > 0.0 => model.pb = value,
                "CGS" if value >= 0.0 => model.cgs = value,
                "CGD" if value >= 0.0 => model.cgd = value,
                "FC" if (0.0..1.0).contains(&value) => model.fc = value,
                "TNOM" if value > -273.15 => model.tnom = value,
                "N" if value > 0.0 => model.n = value,
                "EG" if value >= 0.0 => model.eg = value,
                "XTI" => model.xti = value,
                "TCV" => model.tcv = value,
                "BEX" => model.bex = value,
                // An explicitly zero alternative coefficient still takes
                // precedence over the corresponding TCV or BEX value.
                "VTOTC" => model.vtotc = Some(value),
                "BETATCE" => model.betatce = Some(value),
                // Level-1 SPICE defaults are harmless when explicitly listed.
                "LEVEL" | "B" | "AF" | "GDSNOI" if value == 1.0 => {}
                "RD" | "RS" | "KF" if value == 0.0 => {}
                "NLEV" if value == 2.0 => {}
                _ => return Err(invalid()),
            }
        }
        Ok(model)
    }

    pub(super) fn contains_model_kind(&self, model_name: &str, kinds: &[&str]) -> bool {
        self.lookup(model_name).is_some_and(|model| {
            let model_kind = normalized_model_kind(model);
            kinds.iter().any(|kind| model_kind == *kind)
        })
    }

    pub(super) fn diode_instance_model_name(&self, parts: &[&str]) -> Option<String> {
        let normalized = |part: &&str| part.trim_matches(['(', ')']).to_uppercase();
        parts
            .iter()
            .map(normalized)
            .find(|part| self.contains_model_kind(part, &["D", "DIODE"]))
            .or_else(|| parts.first().map(normalized))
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
        self.lookup(model_name)
            .ok_or_else(|| SpicError::Circuit(format!("model '{model_name}' is not defined")))
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SwitchModel {
    pub(super) on_resistance: f64,
    pub(super) off_resistance: f64,
    pub(super) threshold: f64,
    half_width: f64,
}

impl SwitchModel {
    pub(super) fn voltage_controlled(
        &self,
        name: &str,
        [node_p, node_n, control_p, control_n]: [usize; 4],
        initially_on: bool,
    ) -> Result<Box<dyn Element>> {
        let switch = VoltageControlledSwitch::new(
            name,
            node_p,
            node_n,
            control_p,
            control_n,
            self.on_resistance,
            self.off_resistance,
            self.threshold,
        );
        self.voltage_switch(switch, initially_on)
    }

    pub(super) fn current_controlled(
        &self,
        name: &str,
        [node_p, node_n]: [usize; 2],
        source_name: &str,
        initially_on: bool,
    ) -> Result<Box<dyn Element>> {
        let switch = CurrentControlledSwitch::new(
            name,
            node_p,
            node_n,
            source_name,
            self.on_resistance,
            self.off_resistance,
            self.threshold,
        );
        self.current_switch(switch, initially_on)
    }

    // A switch without a band keeps its memoryless model.
    pub(super) fn voltage_switch(
        &self,
        switch: VoltageControlledSwitch,
        initially_on: bool,
    ) -> Result<Box<dyn Element>> {
        if self.half_width == 0. {
            return Ok(Box::new(switch));
        }
        HystereticSwitch::voltage(switch, self.half_width, initially_on)
            .map(|switch| Box::new(switch) as Box<dyn Element>)
    }

    pub(super) fn current_switch(
        &self,
        switch: CurrentControlledSwitch,
        initially_on: bool,
    ) -> Result<Box<dyn Element>> {
        if self.half_width == 0. {
            return Ok(Box::new(switch));
        }
        HystereticSwitch::current(switch, self.half_width, initially_on)
            .map(|switch| Box::new(switch) as Box<dyn Element>)
    }
}

fn jfet_polarity(kind: &str) -> Option<JFETPolarity> {
    match kind {
        "NJF" | "NJFET" | "JFET" => Some(JFETPolarity::NChannel),
        "PJF" | "PJFET" => Some(JFETPolarity::PChannel),
        _ => None,
    }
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
