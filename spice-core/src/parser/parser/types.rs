use super::ControlBlock;
use crate::circuit::elements::SourceWaveform;
use crate::circuit::Circuit;

pub struct ParsedNetlist {
    pub circuit: Circuit,
    pub analyses: Vec<AnalysisDirective>,
    pub control_block: Option<ControlBlock>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnalysisDirective {
    Op,
    Dc {
        source: String,
        start: f64,
        stop: f64,
        step: f64,
    },
    Ac {
        sweep: AcSweep,
        points: usize,
        start: f64,
        stop: f64,
    },
    Tran {
        step: f64,
        stop: f64,
    },
    TransferFunction {
        output_node: String,
        input_source: String,
    },
    Measure(String),
    Step(String),
    Noise(String),
    Fourier(String),
    Disto(String),
    Sens(String),
    Pz(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcSweep {
    Linear,
    Decade,
    Octave,
}

#[derive(Debug, Clone)]
pub(crate) struct SourceSpec {
    pub(crate) dc_value: f64,
    pub(crate) ac_magnitude: f64,
    pub(crate) ac_phase: f64,
    pub(crate) waveform: Option<SourceWaveform>,
}

#[derive(Debug, Clone)]
pub(crate) struct SenseSourceSpec {
    pub(crate) node_p: usize,
    pub(crate) node_n: usize,
    pub(crate) dc_value: f64,
    pub(crate) waveform: Option<SourceWaveform>,
    pub(crate) resistance: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct VoltageSourceDefinition {
    pub(crate) node_p_name: String,
    pub(crate) node_n_name: String,
    pub(crate) source: SourceSpec,
}
