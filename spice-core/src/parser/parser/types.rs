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
    NestedDcSweep {
        inner: crate::netlist::DcSweepRange,
        outer: crate::netlist::DcSweepRange,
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
    /// Simulate from zero and retain samples from start through stop.
    TranWindow {
        step: f64,
        stop: f64,
        start: f64,
        max_step: Option<f64>,
    },
    /// A .TRAN card with UIC skips the initial DC operating point.
    TranUic {
        step: f64,
        stop: f64,
        start: f64,
        max_step: Option<f64>,
    },
    DifferentialTransfer {
        output_positive: String,
        output_negative: String,
        input_source: String,
    },
    /// Small-signal current into the positive terminal of a voltage source.
    CurrentTransfer {
        output_source: String,
        input_source: String,
    },
    TransferFunction {
        output_node: String,
        input_source: String,
    },
    Measure(String),
    Step(String),
    /// Legacy raw .NOISE line. New netlists use NoiseSweep.
    Noise(String),
    NoiseSweep(crate::netlist::VoltageNoiseSweep),
    Fourier(String),
    /// Legacy raw .DISTO line. New netlists use DistoSweep.
    Disto(String),
    DistoSweep(crate::netlist::DistortionSweep),
    Sens(String),
    Pz(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcSweep {
    /// LIN specifies a total sample count.
    Linear,
    /// DEC specifies samples per decade.
    Decade,
    /// OCT specifies samples per octave.
    Octave,
    /// Legacy mode-less .AC start stop points uses a total logarithmic count.
    Logarithmic,
}

pub(crate) type SourceSpec = crate::netlist::SourceSignal;

/// Flat resistor expressions retained by prepared parameter sweeps.
pub(crate) struct ResistorOperands {
    pub value: String,
    pub tc1: Option<String>,
    pub tc2: Option<String>,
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
