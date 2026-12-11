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
pub use nodes::NodeTable;
pub use switches::{parse_switch, CurrentControlledSwitch, SwitchState, VoltageControlledSwitch};
pub use urc::{URCLine, URCParameters};

pub struct Circuit {
    pub name: String,
    nodes: NodeTable,
    elements: Vec<Box<dyn Element>>,
    ground_node: usize,
}

impl Circuit {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            nodes: NodeTable::new(),
            elements: Vec::new(),
            ground_node: 0,
        }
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

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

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
