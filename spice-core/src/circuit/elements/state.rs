use std::collections::HashMap;

/// Separate histories for branches of a single device, even when their
/// terminals coincide or their capacitances happen to be identical.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CapacitorKey {
    Discrete(usize),
    Diode(usize),
    BaseEmitter(usize),
    BaseCollector(usize),
    GateSource(usize),
    GateDrain(usize),
    GateBulk(usize),
    JfetGateSource(usize),
    JfetGateDrain(usize),
    BulkSource(usize),
    BulkDrain(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ElementStateKey {
    pub element_id: usize,
    pub slot: ElementStateSlot,
}

impl ElementStateKey {
    pub fn new(element_id: usize, slot: ElementStateSlot) -> Self {
        Self { element_id, slot }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ElementStateSlot {
    CapacitorVoltage,
    InductorCurrent,
    DiodeOperatingPoint,
    MosfetOperatingPoint,
    BjtOperatingPoint,
    Custom(&'static str),
}

#[derive(Clone)]
pub struct ElementState {
    pub time: f64,
    pub(crate) integration: crate::solver::integration::IntegrationHistory,
    pub node_voltages: HashMap<usize, f64>,
    pub branch_currents: HashMap<String, f64>,
    pub scalar_slots: HashMap<ElementStateKey, f64>,
    capacitor_voltages: HashMap<usize, f64>,
    inductor_currents: HashMap<usize, f64>,
    diode_states: HashMap<usize, DiodeState>,
    mosfet_states: HashMap<usize, MosfetState>,
    // Newton tangents in source, drain order. The common terminal
    // is the MOSFET bulk or the JFET gate.
    pub(crate) fet_junction_biases: HashMap<usize, [f64; 2]>,
    bjt_states: HashMap<usize, BJTState>,
    // Collector, base and emitter voltages behind the series resistances,
    // from the same solve as the node voltages. Only for transistors that
    // have such resistances.
    pub(crate) intrinsic_voltages: HashMap<usize, [f64; 3]>,
    // On states of hysteretic switches by element. Missing entries use
    // the initial state of the switch.
    pub(crate) switch_latches: HashMap<usize, bool>,
}

#[derive(Debug, Clone)]
pub struct DiodeState {
    pub voltage: f64,
    pub current: f64,
    pub conductance: f64,
}

#[derive(Debug, Clone)]
pub struct MosfetState {
    pub vgs: f64,
    pub vds: f64,
    pub vbs: f64,
    pub ids: f64,
    pub gm: f64,
    pub gds: f64,
}

impl MosfetState {
    pub fn zero() -> Self {
        Self {
            vgs: 0.0,
            vds: 0.0,
            vbs: 0.0,
            ids: 0.0,
            gm: 0.0,
            gds: 0.0,
        }
    }
}

/// Voltages at the junctions, behind any series resistances of the model,
/// and the currents into the terminals.
#[derive(Debug, Clone)]
pub struct BJTState {
    pub vbe: f64,
    pub vbc: f64,
    pub ic: f64,
    pub ib: f64,
    pub ie: f64,
}

impl BJTState {
    pub fn default_with_vbe(vbe: f64) -> Self {
        Self {
            vbe,
            vbc: 0.0,
            ic: 0.0,
            ib: 0.0,
            ie: 0.0,
        }
    }
}

impl ElementState {
    pub fn new() -> Self {
        Self {
            time: 0.0,
            integration: Default::default(),
            node_voltages: HashMap::new(),
            branch_currents: HashMap::new(),
            scalar_slots: HashMap::new(),
            capacitor_voltages: HashMap::new(),
            inductor_currents: HashMap::new(),
            diode_states: HashMap::new(),
            mosfet_states: HashMap::new(),
            fet_junction_biases: HashMap::new(),
            bjt_states: HashMap::new(),
            intrinsic_voltages: HashMap::new(),
            switch_latches: HashMap::new(),
        }
    }

    pub fn set_scalar_slot(&mut self, key: ElementStateKey, value: f64) {
        self.scalar_slots.insert(key, value);
    }

    pub fn scalar_slot(&self, key: ElementStateKey) -> Option<f64> {
        self.scalar_slots.get(&key).copied()
    }

    pub fn clear_dynamic_device_state(&mut self) {
        self.integration = Default::default();
        self.clear_reactive_sample();
        self.clear_semiconductor_states();
        self.intrinsic_voltages.clear();
    }

    // Clear the old reactive samples without discarding the nonlinear bias
    // or the integration method's multi-step history.
    pub(crate) fn clear_reactive_sample(&mut self) {
        self.scalar_slots.clear();
        self.capacitor_voltages.clear();
        self.inductor_currents.clear();
    }

    pub fn capacitor_voltage_by_node(&self, node_index: usize) -> Option<f64> {
        self.capacitor_voltages.get(&node_index).copied()
    }

    pub fn inductor_current_by_node(&self, node_index: usize) -> Option<f64> {
        self.inductor_currents.get(&node_index).copied()
    }

    pub fn clear_semiconductor_states(&mut self) {
        self.diode_states.clear();
        self.mosfet_states.clear();
        self.fet_junction_biases.clear();
        self.bjt_states.clear();
    }

    pub fn diode_state(&self, element_id: usize) -> Option<&DiodeState> {
        self.diode_states.get(&element_id)
    }

    pub fn mosfet_state(&self, element_id: usize) -> Option<&MosfetState> {
        self.mosfet_states.get(&element_id)
    }

    pub(crate) fn mosfet_body_bias(&self, id: usize, channel: &MosfetState) -> [f64; 2] {
        self.fet_junction_biases
            .get(&id)
            .copied()
            .unwrap_or([channel.vbs, channel.vbs - channel.vds])
    }

    pub fn bjt_state(&self, element_id: usize) -> Option<&BJTState> {
        self.bjt_states.get(&element_id)
    }

    pub fn set_diode_state(&mut self, element_id: usize, state: DiodeState) {
        self.diode_states.insert(element_id, state);
    }

    pub fn set_mosfet_state(&mut self, element_id: usize, state: MosfetState) {
        self.fet_junction_biases.remove(&element_id);
        self.mosfet_states.insert(element_id, state);
    }

    pub fn set_bjt_state(&mut self, element_id: usize, state: BJTState) {
        self.bjt_states.insert(element_id, state);
    }

    pub fn diode_state_snapshot(&self) -> HashMap<usize, DiodeState> {
        self.diode_states.clone()
    }

    pub fn mosfet_state_snapshot(&self) -> HashMap<usize, MosfetState> {
        self.mosfet_states.clone()
    }

    pub fn bjt_state_snapshot(&self) -> HashMap<usize, BJTState> {
        self.bjt_states.clone()
    }
}

impl Default for ElementState {
    fn default() -> Self {
        Self::new()
    }
}
