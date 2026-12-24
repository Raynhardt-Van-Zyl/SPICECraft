pub(crate) mod assembler;
pub(crate) mod fault;
mod parameter_sweep;
pub(crate) mod subcircuit;

pub(crate) use assembler::analysis_specs_to_directives;
pub(crate) use assembler::assemble_checked;
pub use assembler::{assemble_document, assemble_document_with_source_fallback, AssemblyResult};
pub use parameter_sweep::{ParameterStep, PreparedNetlist};

use crate::circuit::elements::SourceWaveform;
use crate::parser::{AcSweep, AnalysisDirective, ControlBlock};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct NetlistDocument {
    pub title: String,
    pub components: Vec<ComponentSpec>,
    pub models: Vec<ModelSpec>,
    pub subcircuits: Vec<SubcircuitSpec>,
    pub analyses: Vec<AnalysisSpec>,
    pub control_block: Option<ControlBlock>,
    pub parameters: ParameterSet,
    /// Operating temperature in °C, applied after hierarchical expansion.
    pub temperature_c: Option<f64>,
    /// Ordered .IC node voltages, with the original spelling of each node.
    pub initial_voltages: Vec<(String, f64)>,
    pub source_text: String,
}

impl NetlistDocument {
    pub fn new(source_text: impl Into<String>) -> Self {
        Self {
            title: "untitled".to_string(),
            components: Vec::new(),
            models: Vec::new(),
            subcircuits: Vec::new(),
            analyses: Vec::new(),
            control_block: None,
            parameters: ParameterSet::default(),
            temperature_c: None,
            initial_voltages: Vec::new(),
            source_text: source_text.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComponentSpec {
    pub name: String,
    pub kind: ComponentKind,
    pub pins: Vec<String>,
    pub payload: ComponentPayload,
    pub raw_fields: Vec<String>,
    pub source_line: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ComponentKind {
    Resistor,
    Capacitor,
    Inductor,
    VoltageSource,
    CurrentSource,
    Diode,
    VoltageControlledVoltageSource,
    VoltageControlledCurrentSource,
    CurrentControlledCurrentSource,
    CurrentControlledVoltageSource,
    BehavioralSource,
    Mosfet,
    Bjt,
    Jfet,
    VoltageControlledSwitch,
    CurrentControlledSwitch,
    LosslessTransmissionLine,
    LossyTransmissionLine,
    MutualInductor,
    SubcircuitInstance,
    Unknown(char),
}

impl ComponentKind {
    pub fn from_designator(name: &str) -> Self {
        match name.chars().next().map(|value| value.to_ascii_uppercase()) {
            Some('R') => Self::Resistor,
            Some('C') => Self::Capacitor,
            Some('L') => Self::Inductor,
            Some('V') => Self::VoltageSource,
            Some('I') => Self::CurrentSource,
            Some('D') => Self::Diode,
            Some('E') => Self::VoltageControlledVoltageSource,
            Some('G') => Self::VoltageControlledCurrentSource,
            Some('F') => Self::CurrentControlledCurrentSource,
            Some('H') => Self::CurrentControlledVoltageSource,
            Some('B') => Self::BehavioralSource,
            Some('M') => Self::Mosfet,
            Some('Q') => Self::Bjt,
            Some('J') => Self::Jfet,
            Some('S') => Self::VoltageControlledSwitch,
            Some('W') => Self::CurrentControlledSwitch,
            Some('T') => Self::LosslessTransmissionLine,
            Some('O') => Self::LossyTransmissionLine,
            Some('K') => Self::MutualInductor,
            Some('X') => Self::SubcircuitInstance,
            Some(other) => Self::Unknown(other),
            None => Self::Unknown(' '),
        }
    }

    pub fn pin_count_hint(&self) -> usize {
        match self {
            Self::Resistor
            | Self::Capacitor
            | Self::Inductor
            | Self::VoltageSource
            | Self::CurrentSource
            | Self::Diode
            | Self::CurrentControlledCurrentSource
            | Self::CurrentControlledVoltageSource
            | Self::VoltageControlledSwitch
            | Self::CurrentControlledSwitch => 2,
            Self::VoltageControlledVoltageSource
            | Self::VoltageControlledCurrentSource
            | Self::Mosfet
            | Self::Bjt
            | Self::LosslessTransmissionLine
            | Self::LossyTransmissionLine => 4,
            Self::BehavioralSource => 2,
            Self::Jfet => 3,
            Self::MutualInductor => 0,
            Self::SubcircuitInstance | Self::Unknown(_) => usize::MAX,
        }
    }
}

/// Nominal resistance in ohms with an optional model and instance overrides.
/// An explicit zero coefficient overrides the corresponding model value.
#[derive(Debug, Clone, PartialEq)]
pub struct ResistorSpec {
    pub value: f64,
    pub model: Option<String>,
    pub tc1: Option<f64>,
    pub tc2: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ComponentPayload {
    Passive {
        value: f64,
    },
    TemperatureResistor(ResistorSpec),
    /// Capacitor voltage or inductor current, signed from the first pin to the second.
    InitializedPassive {
        value: f64,
        initial_condition: f64,
    },
    IndependentSource {
        signal: SourceSignal,
    },
    Diode {
        model: Option<String>,
    },
    Mosfet {
        model: String,
        parameters: HashMap<String, f64>,
    },
    Bjt {
        substrate: String,
        model: Option<String>,
    },
    Jfet {
        model: Option<String>,
    },
    /// Instance area and parallel device count, both positive. These scale
    /// the local channel and gate currents without changing the shared model.
    ScaledJfet {
        model: String,
        area: f64,
        multiplier: f64,
    },
    ControlledSource {
        control: ControlSpec,
        gain: f64,
    },
    Switch {
        model: String,
        control: SwitchControlSpec,
    },
    /// A switch with the ON instance flag. It starts closed if its control
    /// lies inside the model's hysteresis band.
    InitiallyOnSwitch {
        model: String,
        control: SwitchControlSpec,
    },
    TransmissionLine {
        characteristic_impedance: Option<f64>,
        delay: Option<f64>,
    },
    LossyTransmissionLine {
        resistance: f64,
        inductance: f64,
        conductance: f64,
        capacitance: f64,
        delay: f64,
        length: f64,
    },
    MutualInductor {
        primary: String,
        secondary: String,
        coupling: f64,
    },
    Raw,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct LossyLineParams {
    pub(crate) resistance: f64,
    pub(crate) inductance: f64,
    pub(crate) conductance: f64,
    pub(crate) capacitance: f64,
    pub(crate) delay: f64,
    pub(crate) length: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlSpec {
    Voltage { positive: String, negative: String },
    Current { source: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum SwitchControlSpec {
    Voltage { positive: String, negative: String },
    Current { source: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceSignal {
    pub dc_value: f64,
    pub ac_magnitude: f64,
    pub ac_phase: f64,
    /// Independent DISTOF1 excitation as (peak amplitude, phase in degrees).
    pub disto_f1: Option<(f64, f64)>,
    pub waveform: Option<SourceWaveform>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelSpec {
    pub name: String,
    pub kind: String,
    pub parameters: HashMap<String, f64>,
    pub source_line: String,
}

/// Shared by strict ingestion, typed assembly and model sweep replay.
/// Keep absence distinct from an explicit zero or an invalid coefficient.
pub(crate) struct DiodeBreakdown {
    pub bv: Option<f64>,
    pub ibv: Option<f64>,
    pub nbv: Option<f64>,
}

impl DiodeBreakdown {
    pub fn read(parameters: &HashMap<String, f64>) -> Result<Self, (String, String)> {
        let field = |name: &str, missing_bv: bool| {
            let mut entries = parameters
                .iter()
                .filter(|(key, _)| key.eq_ignore_ascii_case(name));
            let Some((token, &value)) = entries.next() else {
                return Ok(None);
            };
            let reason = if entries.next().is_some() {
                format!("repeated diode parameter {name}")
            } else if missing_bv {
                format!("diode parameter {name} requires BV")
            } else if !value.is_finite() || value <= 0.0 {
                format!("diode parameter {name} must be finite and positive")
            } else {
                return Ok(Some(value));
            };
            Err((token.clone(), reason))
        };
        let bv = field("BV", false)?;
        Ok(Self {
            bv,
            ibv: field("IBV", bv.is_none())?,
            nbv: field("NBV", bv.is_none())?,
        })
    }
}

/// The threshold of a depletion-mode MOSFET. The device only reads its
/// magnitude, so the channel would be off where it must conduct.
pub(crate) fn ignored_threshold_sign(
    kind: &str,
    parameters: &HashMap<String, f64>,
) -> Option<(&'static str, f64)> {
    let sign = match kind.to_ascii_uppercase().as_str() {
        "NMOS" => 1.,
        "PMOS" => -1.,
        _ => return None,
    };
    // Rounding may leave -5e-17 where an expression means zero.
    ["VTO", "VT0"]
        .iter()
        .filter_map(|&key| Some((key, *parameters.get(key)?)))
        .find(|(_, value)| sign * value < -1e-12)
}

/// Half-width of a switch's hold band, zero without `VH` or `IH`.
/// Shared by strict ingestion and typed assembly, like the diode breakdown.
pub(crate) fn switch_hysteresis(
    kind: &str,
    parameters: &HashMap<String, f64>,
) -> Result<f64, (String, String)> {
    let kind = kind.to_ascii_uppercase();
    let (own, thresholds) = match kind.as_str() {
        "CSW" => ("IH", ["IT", "ITH"]),
        _ => ("VH", ["VT", "VTH"]),
    };
    let find = |name: &str| {
        parameters
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .min_by_key(|(key, _)| *key)
    };
    let Some((token, &half_width)) = find(own) else {
        return Ok(0.);
    };
    let threshold = thresholds.iter().find_map(|name| find(name));
    let threshold = threshold.map_or(0., |(_, &value)| value);
    let reason = if !half_width.is_finite() || half_width < 0. {
        format!("{kind} model parameter '{token}' must be zero or positive, got {half_width}")
    } else if !(threshold - half_width).is_finite() || !(threshold + half_width).is_finite() {
        format!("{kind} model parameter '{token}' exceeds the range of the threshold")
    } else {
        return Ok(half_width);
    };
    Err((token.clone(), reason))
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubcircuitSpec {
    pub name: String,
    pub external_nodes: Vec<String>,
    /// Models declared here shadow globals within this definition only.
    /// An instance calling another definition passes its pins and the names
    /// of its parameters, but no models. A value that needs a parameter is
    /// missing here, and an inserted value replaces it in every instance.
    pub models: Vec<ModelSpec>,
    /// Devices, calls and parameter declarations. A `.SUBCKT` card holds
    /// the defaults from the header, which calls can replace.
    pub body: Vec<SubcircuitBodySpec>,
}

impl SubcircuitSpec {
    pub fn from_body_lines(
        name: impl Into<String>,
        external_nodes: Vec<String>,
        lines: Vec<String>,
    ) -> Self {
        let body = lines
            .iter()
            .filter_map(|line| SubcircuitBodySpec::parse(line))
            .collect();
        Self {
            name: name.into(),
            external_nodes,
            models: Vec::new(),
            body,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubcircuitBodySpec {
    pub name: String,
    pub kind: SubcircuitBodyKind,
    pub fields: Vec<String>,
    pub source_line: String,
}

impl SubcircuitBodySpec {
    pub fn parse(line: &str) -> Option<Self> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('*') {
            return None;
        }

        let fields = crate::parser::NetlistParser::split_card_before_comment(trimmed)
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>();
        let name = fields.first()?.clone();
        let designator = name
            .chars()
            .next()
            .map(|value| value.to_ascii_uppercase())?;
        let kind = match designator {
            'R' => SubcircuitBodyKind::Passive(SubcircuitPassiveKind::Resistor),
            'C' => SubcircuitBodyKind::Passive(SubcircuitPassiveKind::Capacitor),
            'L' => SubcircuitBodyKind::Passive(SubcircuitPassiveKind::Inductor),
            'V' => SubcircuitBodyKind::VoltageSource,
            'I' => SubcircuitBodyKind::CurrentSource,
            'E' => SubcircuitBodyKind::VoltageControlledVoltageSource,
            'G' => SubcircuitBodyKind::VoltageControlledCurrentSource,
            'F' => SubcircuitBodyKind::CurrentControlledCurrentSource,
            'H' => SubcircuitBodyKind::CurrentControlledVoltageSource,
            'B' => SubcircuitBodyKind::BehavioralSource,
            'D' => SubcircuitBodyKind::Diode,
            'Q' => SubcircuitBodyKind::Bjt,
            'M' => SubcircuitBodyKind::Mosfet,
            'J' => SubcircuitBodyKind::Jfet,
            'X' => SubcircuitBodyKind::SubcircuitInstance,
            _ => SubcircuitBodyKind::Unsupported { designator },
        };

        Some(Self {
            name,
            kind,
            fields,
            source_line: trimmed.to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SubcircuitBodyKind {
    Passive(SubcircuitPassiveKind),
    VoltageSource,
    CurrentSource,
    VoltageControlledVoltageSource,
    VoltageControlledCurrentSource,
    CurrentControlledCurrentSource,
    CurrentControlledVoltageSource,
    BehavioralSource,
    Diode,
    Bjt,
    Mosfet,
    Jfet,
    SubcircuitInstance,
    Unsupported { designator: char },
}

impl SubcircuitBodyKind {
    pub(crate) fn minimum_fields(&self) -> usize {
        match self {
            Self::Passive(_)
            | Self::VoltageSource
            | Self::CurrentSource
            | Self::BehavioralSource
            | Self::Jfet => 4,
            Self::Diode => 3,
            Self::Bjt
            | Self::CurrentControlledCurrentSource
            | Self::CurrentControlledVoltageSource => 5,
            Self::Mosfet
            | Self::VoltageControlledVoltageSource
            | Self::VoltageControlledCurrentSource => 6,
            Self::SubcircuitInstance => 2,
            Self::Unsupported { designator: 'S' } => 6,
            Self::Unsupported { designator: 'W' } => 5,
            Self::Unsupported { .. } => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubcircuitPassiveKind {
    Resistor,
    Capacitor,
    Inductor,
}

/// Single-tone .DISTO frequency grid with an optional .PRINT DISTO voltage.
#[derive(Debug, Clone, PartialEq)]
pub struct DistortionSweep {
    pub sweep: AcSweep,
    /// Interior samples for LIN, steps per decade or octave for DEC and OCT.
    pub points: usize,
    pub start: f64,
    pub stop: f64,
    pub reference_signal: Option<String>,
}

/// A .NOISE voltage measurement between two nodes and its input source.
#[derive(Debug, Clone, PartialEq)]
pub struct VoltageNoiseSweep {
    pub output_node: String,
    pub ref_node: String,
    pub input_source: String,
    /// .NOISE accepts LIN, DEC and OCT.
    pub sweep: AcSweep,
    /// Total samples for LIN, samples per decade for DEC or per octave for OCT.
    pub points: usize,
    pub start: f64,
    pub stop: f64,
}

/// One .DC target and its signed sweep increment.
#[derive(Debug, Clone, PartialEq)]
pub struct DcSweepRange {
    pub target: String,
    pub start: f64,
    pub stop: f64,
    pub step: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnalysisSpec {
    OperatingPoint,
    DcSweep {
        source: String,
        start: f64,
        stop: f64,
        step: f64,
    },
    /// The first target sweeps through its range at every value of the second.
    NestedDcSweep {
        inner: DcSweepRange,
        outer: DcSweepRange,
    },
    AcSweep {
        sweep: AcSweep,
        points: usize,
        start: f64,
        stop: f64,
    },
    Transient {
        step: f64,
        stop: f64,
    },
    /// Simulate from zero and retain samples from start through stop.
    TransientWindow {
        step: f64,
        stop: f64,
        start: f64,
        max_step: Option<f64>,
    },
    /// A .TRAN card with UIC skips the initial DC operating point.
    TransientUic {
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
    NoiseSweep(VoltageNoiseSweep),
    Fourier(String),
    /// Legacy raw .DISTO line. New netlists use DistortionSweep.
    Distortion(String),
    DistortionSweep(DistortionSweep),
    Sensitivity(String),
    PoleZero(String),
}

impl From<AnalysisDirective> for AnalysisSpec {
    fn from(directive: AnalysisDirective) -> Self {
        match directive {
            AnalysisDirective::Op => Self::OperatingPoint,
            AnalysisDirective::Dc {
                source,
                start,
                stop,
                step,
            } => Self::DcSweep {
                source,
                start,
                stop,
                step,
            },
            AnalysisDirective::NestedDcSweep { inner, outer } => {
                Self::NestedDcSweep { inner, outer }
            }
            AnalysisDirective::Ac {
                sweep,
                points,
                start,
                stop,
            } => Self::AcSweep {
                sweep,
                points,
                start,
                stop,
            },
            AnalysisDirective::Tran { step, stop } => Self::Transient { step, stop },
            AnalysisDirective::TranWindow {
                step,
                stop,
                start,
                max_step,
            } => Self::TransientWindow {
                step,
                stop,
                start,
                max_step,
            },
            AnalysisDirective::TranUic {
                step,
                stop,
                start,
                max_step,
            } => Self::TransientUic {
                step,
                stop,
                start,
                max_step,
            },
            AnalysisDirective::DifferentialTransfer {
                output_positive,
                output_negative,
                input_source,
            } => Self::DifferentialTransfer {
                output_positive,
                output_negative,
                input_source,
            },
            AnalysisDirective::CurrentTransfer {
                output_source,
                input_source,
            } => Self::CurrentTransfer {
                output_source,
                input_source,
            },
            AnalysisDirective::TransferFunction {
                output_node,
                input_source,
            } => Self::TransferFunction {
                output_node,
                input_source,
            },
            AnalysisDirective::Measure(line) => Self::Measure(line),
            AnalysisDirective::Step(line) => Self::Step(line),
            AnalysisDirective::Noise(line) => Self::Noise(line),
            AnalysisDirective::NoiseSweep(sweep) => Self::NoiseSweep(sweep),
            AnalysisDirective::Fourier(line) => Self::Fourier(line),
            AnalysisDirective::Disto(line) => Self::Distortion(line),
            AnalysisDirective::DistoSweep(sweep) => Self::DistortionSweep(sweep),
            AnalysisDirective::Sens(line) => Self::Sensitivity(line),
            AnalysisDirective::Pz(line) => Self::PoleZero(line),
        }
    }
}

impl From<AnalysisSpec> for AnalysisDirective {
    fn from(spec: AnalysisSpec) -> Self {
        match spec {
            AnalysisSpec::OperatingPoint => Self::Op,
            AnalysisSpec::DcSweep {
                source,
                start,
                stop,
                step,
            } => Self::Dc {
                source,
                start,
                stop,
                step,
            },
            AnalysisSpec::NestedDcSweep { inner, outer } => Self::NestedDcSweep { inner, outer },
            AnalysisSpec::AcSweep {
                sweep,
                points,
                start,
                stop,
            } => Self::Ac {
                sweep,
                points,
                start,
                stop,
            },
            AnalysisSpec::Transient { step, stop } => Self::Tran { step, stop },
            AnalysisSpec::TransientWindow {
                step,
                stop,
                start,
                max_step,
            } => Self::TranWindow {
                step,
                stop,
                start,
                max_step,
            },
            AnalysisSpec::TransientUic {
                step,
                stop,
                start,
                max_step,
            } => Self::TranUic {
                step,
                stop,
                start,
                max_step,
            },
            AnalysisSpec::DifferentialTransfer {
                output_positive,
                output_negative,
                input_source,
            } => Self::DifferentialTransfer {
                output_positive,
                output_negative,
                input_source,
            },
            AnalysisSpec::CurrentTransfer {
                output_source,
                input_source,
            } => Self::CurrentTransfer {
                output_source,
                input_source,
            },
            AnalysisSpec::TransferFunction {
                output_node,
                input_source,
            } => Self::TransferFunction {
                output_node,
                input_source,
            },
            AnalysisSpec::Measure(line) => Self::Measure(line),
            AnalysisSpec::Step(line) => Self::Step(line),
            AnalysisSpec::Noise(line) => Self::Noise(line),
            AnalysisSpec::NoiseSweep(sweep) => Self::NoiseSweep(sweep),
            AnalysisSpec::Fourier(line) => Self::Fourier(line),
            AnalysisSpec::Distortion(line) => Self::Disto(line),
            AnalysisSpec::DistortionSweep(sweep) => Self::DistoSweep(sweep),
            AnalysisSpec::Sensitivity(line) => Self::Sens(line),
            AnalysisSpec::PoleZero(line) => Self::Pz(line),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParameterSet {
    pub scalars: HashMap<String, f64>,
}
