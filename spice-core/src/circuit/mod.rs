pub mod elements;
pub mod l_sources;
pub mod mesfet;
pub mod mixed_signal;
pub mod nodes;
pub mod switches;
pub mod urc;

pub use elements::{Element, ElementState, ElementType};
pub use l_sources::{parse_laplace, LaplaceSource, LaplaceTable, LaplaceTransferFunction};
pub use mesfet::{
    parse_mesfet, MESFETParseResult, TOM1Params, TOM2Params, TOM3Params, MESFET, MESFET2, MESFET3,
};
pub use mixed_signal::{
    AndGate, Buffer, DFlipFlop, DigitalEvent, DigitalGate, DigitalNode, EventQueue, JKFlipFlop,
    LogicLevel, MixedSignalCoupling, MixedSignalSimulator, NandGate, NorGate, NotGate, OrGate,
    PHSDetector, SRFlipFlop, SchmittTrigger, StateCondition, StateMachine, StateMachineState,
    StateTransition, VoltageComparator, XorGate, ADC, DAC,
};
pub(crate) use nodes::is_ground;
pub use nodes::NodeTable;
pub(crate) use switches::Latches;
pub use switches::{
    parse_switch, CurrentControlledSwitch, HystereticSwitch, SwitchState, VoltageControlledSwitch,
};
pub use urc::{URCLine, URCParameters};

use crate::{stamping::IntrinsicNodes, Result, SpicError};
use elements::{Bipolar, Diode, Mosfet, Resistor, JFET};
use std::collections::{BTreeMap, HashMap};

pub struct Circuit {
    pub name: String,
    nodes: NodeTable,
    elements: Vec<Box<dyn Element>>,
    ground_node: usize,
    ambient_temperature_c: Option<f64>,
    initial_voltages: BTreeMap<usize, f64>,
    parameters: HashMap<String, f64>,
}

impl Circuit {
    /// A programmatic circuit keeps node names case-sensitive. Circuits
    /// assembled from SPICE netlists use ASCII case-insensitive node lookup.
    pub fn new(name: impl Into<String>) -> Self {
        Self::with_nodes(name, NodeTable::new())
    }

    pub(crate) fn for_netlist(name: impl Into<String>) -> Self {
        Self::with_nodes(name, NodeTable::for_netlist())
    }

    fn with_nodes(name: impl Into<String>, nodes: NodeTable) -> Self {
        Self {
            name: name.into(),
            nodes,
            elements: Vec::new(),
            ground_node: 0,
            ambient_temperature_c: None,
            initial_voltages: BTreeMap::new(),
            parameters: HashMap::new(),
        }
    }

    /// Resolved global `.PARAM` values at assembly, keyed by uppercase name.
    /// These remain available to reports after the original netlist is dropped.
    pub fn parameters(&self) -> &HashMap<String, f64> {
        &self.parameters
    }

    pub(crate) fn set_parameters(&mut self, parameters: HashMap<String, f64>) {
        self.parameters = parameters;
    }

    /// Replace the node voltages requested by .IC. Repeated assignments use
    /// the last value. A failed update leaves the existing settings intact.
    /// This does not change the circuit's DC operating point.
    pub fn set_initial_voltages(&mut self, entries: &[(String, f64)]) -> Result<()> {
        if entries.is_empty() {
            self.initial_voltages.clear();
            return Ok(());
        }
        // Programmatic circuits can contain two names differing only by
        // case. Reject ambiguous .IC references without renaming either node.
        let mut nodes = HashMap::new();
        for index in 0..self.node_count() {
            if let Some(name) = self.node_name(index) {
                nodes
                    .entry(name.to_ascii_lowercase())
                    .and_modify(|index| *index = None)
                    .or_insert(Some(index));
            }
        }
        let mut settings = BTreeMap::new();
        for (name, voltage) in entries {
            let node = match nodes.get(&name.to_ascii_lowercase()) {
                Some(Some(index)) => *index,
                Some(None) => {
                    return Err(SpicError::Circuit(format!("ambiguous .IC node '{name}'")))
                }
                // A netlist has a second name for ground.
                None => self
                    .get_node_index(name)
                    .ok_or_else(|| SpicError::Circuit(format!("unknown .IC node '{name}'")))?,
            };
            if !voltage.is_finite() || (node == 0 && *voltage != 0.0) {
                return Err(SpicError::Circuit(format!(
                    "invalid .IC V({name})={voltage}"
                )));
            }
            settings.insert(node, *voltage);
        }
        self.initial_voltages = settings;
        Ok(())
    }

    /// The specified .IC voltage, in volts, before transient initialization.
    pub fn initial_voltage(&self, node: usize) -> Option<f64> {
        self.initial_voltages.get(&node).copied()
    }

    pub(crate) fn initial_voltages(&self) -> &BTreeMap<usize, f64> {
        &self.initial_voltages
    }

    pub(crate) fn initial_difference(&self, p: usize, n: usize) -> f64 {
        self.initial_voltage(p).unwrap_or_default() - self.initial_voltage(n).unwrap_or_default()
    }

    /// Explicit ambient temperature in degrees Celsius. When unset, device
    /// models retain their own defaults and resistor noise uses 300 K.
    pub fn ambient_temperature_c(&self) -> Option<f64> {
        self.ambient_temperature_c
    }

    /// Set the ambient temperature and apply it to all existing elements.
    /// Temperatures are in degrees Celsius and must be above absolute zero.
    /// On failure the previous ambient and individual temperatures are restored.
    ///
    /// Elements added later retain their own temperatures. Call this after
    /// assembling the circuit to set all devices together.
    pub fn set_temperature(&mut self, celsius: f64) -> Result<()> {
        let mut change = self.temperature_change()?;
        // Validate before committing. A temporary nested sweep instead
        // validates at each stamp after applying *both* trial coordinates.
        let circuit = change.apply(celsius)?;
        for element in circuit.elements() {
            if let Some(message) = element
                .as_any()
                .downcast_ref::<Resistor>()
                .and_then(Resistor::validate_resistance)
            {
                return Err(SpicError::Analysis(message));
            }
        }
        change.restore = false;
        Ok(())
    }

    /// Take a single snapshot for a sequence of temporary operating points.
    pub(crate) fn temperature_change(&mut self) -> Result<TemperatureChange<'_>> {
        let mut original = Vec::with_capacity(self.elements.len());
        for element in &self.elements {
            if matches!(
                element.element_type(),
                ElementType::Diode
                    | ElementType::Mosfet
                    | ElementType::VDMOS
                    | ElementType::BJT
                    | ElementType::JFET
                    | ElementType::BSIM3
            ) && !element.capabilities().supports_temperature
            {
                return Err(SpicError::Analysis(format!(
                    "temperature setting unsupported for {:?} '{}'",
                    element.element_type(),
                    element.get_name()
                )));
            }
            original.push(element.get_temperature());
        }
        Ok(TemperatureChange {
            original,
            ambient: self.ambient_temperature_c,
            circuit: self,
            restore: false,
        })
    }

    pub(crate) fn reserve_node_index(&mut self, name: &str) -> usize {
        self.nodes.reserve_index(name)
    }

    pub fn get_or_create_node(&mut self, name: &str) -> usize {
        self.nodes.get_or_create(name)
    }

    pub fn ground_node(&self) -> usize {
        self.ground_node
    }

    pub fn add_element(&mut self, element: Box<dyn Element>) -> usize {
        let id = self.elements.len();
        self.elements.push(element);
        id
    }

    pub fn elements(&self) -> &[Box<dyn Element>] {
        &self.elements
    }

    pub fn elements_mut(&mut self) -> &mut Vec<Box<dyn Element>> {
        &mut self.elements
    }

    /// Public nodes with ground. Private nodes inside a device do not count.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Number the private nodes of transistors with series resistances.
    pub(crate) fn intrinsic_nodes(&self) -> IntrinsicNodes {
        let mut nodes = IntrinsicNodes::new(self.node_count());
        for (id, element) in self.elements.iter().enumerate() {
            if let Some(q) = Bipolar::of(element.as_ref()).filter(|q| !q.series.is_zero()) {
                nodes.add(id, q.nodes(), q.series.resistive());
            }
        }
        nodes
    }

    /// The value of [`Self::set_node_voltage`], or zero. No analysis writes it.
    #[deprecated(
        note = "no analysis writes this value, use `engine::real_node_value` with the voltages of a result"
    )]
    pub fn get_node_voltage(&self, node_idx: usize) -> Option<f64> {
        self.nodes.get_voltage(node_idx)
    }

    pub fn set_node_voltage(&mut self, node_idx: usize, voltage: f64) {
        self.nodes.set_voltage(node_idx, voltage);
    }

    pub fn node_name(&self, idx: usize) -> Option<&str> {
        self.nodes.get_name(idx)
    }

    pub fn get_node_index(&self, name: &str) -> Option<usize> {
        self.nodes.get(name)
    }
}

impl Default for Circuit {
    fn default() -> Self {
        let mut circuit = Self::new("unnamed");
        circuit.get_or_create_node("0");
        circuit.ground_node = 0;
        circuit
    }
}

pub(crate) fn validate_temperature(celsius: f64) -> Result<()> {
    if !celsius.is_finite() || celsius <= -273.15 {
        return Err(SpicError::Analysis(
            "temperature must be finite and above absolute zero (-273.15 °C)".into(),
        ));
    }
    Ok(())
}

/// Keep the element list fixed while a temperature change is in progress.
/// A failed device update or solve unwinds to the same original snapshot.
pub(crate) struct TemperatureChange<'a> {
    circuit: &'a mut Circuit,
    original: Vec<f64>,
    ambient: Option<f64>,
    restore: bool,
}

impl TemperatureChange<'_> {
    /// A nested sweep may vary another element's value, but must leave
    /// the element list and its ordering intact for temperature restoration.
    pub(crate) fn apply(&mut self, celsius: f64) -> Result<&mut Circuit> {
        validate_temperature(celsius)?;
        self.restore = true;
        for element in &mut self.circuit.elements {
            // Custom elements may implement the temperature hooks even
            // when the default capability for their element type is false.
            element.set_temperature(celsius);
            let device = element.as_any();
            let invalid = device
                .downcast_ref::<Diode>()
                .is_some_and(|d| !d.valid_temperature_model())
                || Bipolar::of(element.as_ref()).is_some_and(|q| !q.valid_temperature_model())
                || device
                    .downcast_ref::<Mosfet>()
                    .is_some_and(|m| !m.model.valid_temperature_model())
                || device
                    .downcast_ref::<JFET>()
                    .is_some_and(|j| !j.model.valid_temperature_model());
            if invalid {
                return Err(SpicError::Analysis(format!(
                    "{:?} '{}' model out of range at {celsius} °C",
                    element.element_type(),
                    element.get_name()
                )));
            }
        }
        self.circuit.ambient_temperature_c = Some(celsius);
        Ok(self.circuit)
    }
}

impl Drop for TemperatureChange<'_> {
    fn drop(&mut self) {
        if self.restore {
            self.circuit.ambient_temperature_c = self.ambient;
            for (element, &original) in self.circuit.elements.iter_mut().zip(&self.original) {
                element.set_temperature(original);
            }
        }
    }
}
