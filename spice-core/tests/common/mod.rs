use spice_core::{
    circuit::elements::SourceWaveform,
    netlist::{ComponentKind, ComponentPayload, ComponentSpec, ModelSpec, SourceSignal},
};
use std::collections::HashMap;

pub fn dc_voltage_source<const N: usize>(
    name: &str,
    pins: [&str; N],
    dc_value: f64,
) -> ComponentSpec {
    component(
        name,
        ComponentKind::VoltageSource,
        pins,
        ComponentPayload::IndependentSource {
            signal: SourceSignal {
                dc_value,
                ac_magnitude: 0.0,
                ac_phase: 0.0,
                disto_f1: None,
                waveform: None,
            },
        },
    )
}

pub fn pulse_voltage_source<const N: usize>(
    name: &str,
    pins: [&str; N],
    low: f64,
    high: f64,
) -> ComponentSpec {
    component(
        name,
        ComponentKind::VoltageSource,
        pins,
        ComponentPayload::IndependentSource {
            signal: SourceSignal {
                dc_value: low,
                ac_magnitude: 0.0,
                ac_phase: 0.0,
                disto_f1: None,
                waveform: Some(SourceWaveform::Pulse {
                    initial: low,
                    pulsed: high,
                    delay: 1e-6,
                    rise: 0.0,
                    fall: 0.0,
                    width: 5e-6,
                    period: 10e-6,
                }),
            },
        },
    )
}

pub fn switch_model(name: &str, kind: &str, ron: f64, roff: f64, threshold: f64) -> ModelSpec {
    let mut parameters = HashMap::new();
    parameters.insert("RON".to_string(), ron);
    parameters.insert("ROFF".to_string(), roff);
    parameters.insert("VT".to_string(), threshold);
    ModelSpec {
        name: name.to_string(),
        kind: kind.to_string(),
        parameters,
        source_line: String::new(),
    }
}

pub fn model_spec<const N: usize>(name: &str, kind: &str, entries: [(&str, f64); N]) -> ModelSpec {
    ModelSpec {
        name: name.to_string(),
        kind: kind.to_string(),
        parameters: entries
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
        source_line: String::new(),
    }
}

pub fn component<const N: usize>(
    name: &str,
    kind: ComponentKind,
    pins: [&str; N],
    payload: ComponentPayload,
) -> ComponentSpec {
    ComponentSpec {
        name: name.to_string(),
        kind,
        pins: pins.iter().map(|pin| pin.to_string()).collect(),
        payload,
        raw_fields: Vec::new(),
        source_line: String::new(),
    }
}
