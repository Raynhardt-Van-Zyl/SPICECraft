use super::ac::{ac_bias, ACAnalysis, ACSweepMode};
use super::dc::DCSweepAnalysis;
use crate::circuit::elements::{Diode, ElementType, Mosfet, Resistor, BJT};
use crate::circuit::{Circuit, ElementState};
use crate::solver::MNAMatrixComplex;
use crate::{Result, SpicError};
use num_complex::Complex64;

pub use crate::constants::{KB, Q};
/// Default noise temperature in kelvin when no circuit temperature is selected.
pub const T: f64 = 300.0;

pub struct NoiseAnalysis {
    pub start_freq: f64,
    pub end_freq: f64,
    pub num_points: usize,
    pub output_node: String,
    pub ref_node: String,
}

/// Output-referred voltage noise at a single frequency in Hz.
#[derive(Debug, Clone)]
pub struct NoiseResult {
    pub frequency: f64,
    /// Root-sum-square amplitude of uncorrelated contributions, in V/√Hz.
    pub total_noise: f64,
    /// Alias of total_noise in V/√Hz.
    pub noise_spectral_density: f64,
    pub contributions: Vec<NoiseContribution>,
}

#[derive(Debug, Clone)]
pub struct NoiseContribution {
    pub source_name: String,
    pub noise_type: NoiseType,
    /// Output voltage amplitude density in V/√Hz from this source.
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NoiseType {
    Thermal,
    Shot,
    Flicker,
    Total,
}

impl NoiseAnalysis {
    pub fn new(start_freq: f64, end_freq: f64, num_points: usize) -> Self {
        Self {
            start_freq,
            end_freq,
            num_points,
            output_node: String::from("out"),
            ref_node: String::from("0"),
        }
    }

    pub fn output_node(mut self, node: &str) -> Self {
        self.output_node = node.to_string();
        self
    }

    pub fn ref_node(mut self, node: &str) -> Self {
        self.ref_node = node.to_string();
        self
    }

    /// Output-referred, uncorrelated white noise in V/√Hz between the two named nodes.
    /// The requested number of samples spans the full logarithmic range.
    /// Time-independent affine behavioral sources transfer noise through
    /// their small-signal gains and contribute no intrinsic noise.
    pub fn run(&self, circuit: &Circuit) -> Result<Vec<NoiseResult>> {
        let output = circuit
            .get_node_index(&self.output_node)
            .ok_or_else(|| SpicError::NodeNotFound(self.output_node.clone()))?;
        let reference = circuit
            .get_node_index(&self.ref_node)
            .ok_or_else(|| SpicError::NodeNotFound(self.ref_node.clone()))?;
        let frequencies =
            ACAnalysis::new(self.start_freq, self.end_freq, self.num_points).frequencies()?;
        Self::solve_frequencies(circuit, output, reference, frequencies)
    }

    /// .NOISE uses the .AC frequency grid. The named independent source is
    /// validated only. All signal drives are suppressed for output noise.
    pub(crate) fn run_sweep(
        &self,
        circuit: &Circuit,
        input_source: &str,
        mode: ACSweepMode,
    ) -> Result<Vec<NoiseResult>> {
        DCSweepAnalysis::find_source_index(circuit, input_source)?;
        // A constant B... DC card can be lowered to a VoltageSource too.
        let mut name = input_source;
        while name.starts_with(['x', 'X']) {
            let Some((_, local)) = name.split_once('.') else {
                break;
            };
            name = local;
        }
        if name.starts_with(['b', 'B']) {
            return Err(SpicError::Analysis(format!(
                ".NOISE requires an independent source, found '{input_source}'"
            )));
        }
        let output = noise_node(circuit, &self.output_node)?;
        let reference = noise_node(circuit, &self.ref_node)?;
        if output == reference {
            return Err(SpicError::Analysis(
                ".NOISE requires distinct output and reference nodes".into(),
            ));
        }
        let grid =
            ACAnalysis::new(self.start_freq, self.end_freq, self.num_points).with_sweep_mode(mode);
        let frequencies = match mode {
            ACSweepMode::Linear => grid.frequencies()?,
            ACSweepMode::Decade | ACSweepMode::Octave => grid.interval_frequencies()?,
        };
        Self::solve_frequencies(circuit, output, reference, frequencies)
    }

    fn solve_frequencies(
        circuit: &Circuit,
        output: usize,
        reference: usize,
        frequencies: Vec<f64>,
    ) -> Result<Vec<NoiseResult>> {
        let bias = ac_bias(circuit)?;
        let sources = noise_sources(circuit, bias.as_ref())?;
        let mut results = Vec::with_capacity(frequencies.len());

        for frequency in frequencies {
            let omega = std::f64::consts::TAU * frequency;
            let mut mna = match &bias {
                Some(state) => MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, state),
                None => MNAMatrixComplex::stamp_ac(circuit, omega),
            };

            // For Ax=b and measurement c^T x, solve A^T z=c once. Each independent
            // current source contributes z^T b. This is the ordinary transpose,
            // not the conjugate transpose. Independent signal drives are suppressed.
            mna.eq.matrix_entries = mna
                .eq
                .matrix_entries
                .into_iter()
                .map(|((row, col), v)| ((col, row), v))
                .collect();
            mna.eq.rhs.fill(Complex64::ZERO);
            if output != 0 {
                mna.eq.add_rhs(output - 1, Complex64::ONE);
            }
            if reference != 0 {
                mna.eq.add_rhs(reference - 1, -Complex64::ONE);
            }
            let z = mna.solve_ac().map_err(|error| match error {
                SpicError::Analysis(reason) => {
                    SpicError::Analysis(format!("noise at {frequency} Hz: {reason}"))
                }
                other => {
                    SpicError::Solver(format!("noise solve failed at {frequency} Hz: {other}"))
                }
            })?;
            let voltage = |node| {
                if node == 0 {
                    Complex64::ZERO
                } else {
                    z[node - 1]
                }
            };
            let mut total = 0.0_f64;
            let mut contributions = Vec::new();
            for source in &sources {
                let transfer = voltage(source.p) - voltage(source.n);
                let value = transfer.norm() * source.amplitude;
                if value > 0.0 {
                    contributions.push(NoiseContribution {
                        source_name: source.name.to_string(),
                        noise_type: source.kind.clone(),
                        value,
                    });
                }
                total = total.hypot(value);
                if !total.is_finite() || !value.is_finite() {
                    return Err(SpicError::Analysis(format!(
                        "non-finite noise from '{}' at {frequency} Hz",
                        source.name
                    )));
                }
            }
            results.push(NoiseResult {
                frequency,
                total_noise: total,
                noise_spectral_density: total,
                contributions,
            });
        }
        Ok(results)
    }
}

fn noise_node(circuit: &Circuit, name: &str) -> Result<usize> {
    let mut nodes = (0..circuit.node_count()).filter(|&index| {
        circuit
            .node_name(index)
            .is_some_and(|node| node.eq_ignore_ascii_case(name))
    });
    let node = nodes
        .next()
        .ok_or_else(|| SpicError::NodeNotFound(name.to_owned()))?;
    if nodes.next().is_some() {
        return Err(SpicError::Analysis(format!(
            "Ambiguous .NOISE node '{name}'"
        )));
    }
    Ok(node)
}

struct NoiseSource<'a> {
    name: &'a str,
    kind: NoiseType,
    p: usize,
    n: usize,
    amplitude: f64,
}

// Equivalent parallel current sources (A/√Hz) at the DC operating point.
// No 1/f noise, device correlations or gate noise.
fn noise_sources<'a>(
    circuit: &'a Circuit,
    bias: Option<&ElementState>,
) -> Result<Vec<NoiseSource<'a>>> {
    let kelvin = circuit.ambient_temperature_c().map_or(T, |c| c + 273.15);
    let four_kt = 4.0 * KB * kelvin;
    let mut sources = Vec::new();
    for (id, element) in circuit.elements().iter().enumerate() {
        let name = element.get_name();
        let device = element.as_any();
        let unavailable = || SpicError::Analysis(format!("unsupported noise model for '{name}'"));
        let mut add = |p, n, kind, power: f64| -> Result<()> {
            if p >= circuit.node_count()
                || n >= circuit.node_count()
                || !power.is_finite()
                || power < 0.0
            {
                return Err(SpicError::Analysis(format!(
                    "invalid noise source '{name}'"
                )));
            }
            sources.push(NoiseSource {
                name,
                kind,
                p,
                n,
                amplitude: power.sqrt(),
            });
            Ok(())
        };
        match element.element_type() {
            ElementType::Resistor => {
                let r = device.downcast_ref::<Resistor>().ok_or_else(unavailable)?;
                add(r.node_p, r.node_n, NoiseType::Thermal, four_kt / r.value)?;
            }
            ElementType::Diode => {
                let diode = device.downcast_ref::<Diode>().ok_or_else(unavailable)?;
                let state = bias
                    .and_then(|b| b.diode_state(id))
                    .ok_or_else(unavailable)?;
                // Convert junction shot noise and series resistance noise to
                // Norton equivalents at the external diode terminals.
                let attenuation = 1.0 - diode.rs * state.conductance;
                add(
                    diode.node_p,
                    diode.node_n,
                    NoiseType::Shot,
                    2.0 * Q * state.current.abs() * attenuation.powi(2),
                )?;
                if diode.rs > 0.0 {
                    add(
                        diode.node_p,
                        diode.node_n,
                        NoiseType::Thermal,
                        four_kt * diode.rs * state.conductance.powi(2),
                    )?;
                }
            }
            ElementType::BJT => {
                let bjt = device.downcast_ref::<BJT>().ok_or_else(unavailable)?;
                let state = bias.and_then(|b| b.bjt_state(id)).ok_or_else(unavailable)?;
                add(
                    bjt.node_c,
                    bjt.node_e,
                    NoiseType::Shot,
                    2.0 * Q * state.ic.abs(),
                )?;
                add(
                    bjt.node_b,
                    bjt.node_e,
                    NoiseType::Shot,
                    2.0 * Q * state.ib.abs(),
                )?;
            }
            ElementType::Mosfet => {
                let mos = device.downcast_ref::<Mosfet>().ok_or_else(unavailable)?;
                let state = bias
                    .and_then(|b| b.mosfet_state(id))
                    .ok_or_else(unavailable)?;
                // Long-channel saturation approximation, gamma = 2/3.
                add(
                    mos.node_d,
                    mos.node_s,
                    NoiseType::Thermal,
                    four_kt * (2.0 / 3.0) * state.gm.abs(),
                )?;
            }
            ElementType::BSIM3
            | ElementType::VDMOS
            | ElementType::JFET
            | ElementType::VoltageControlledSwitch
            | ElementType::CurrentControlledSwitch
            | ElementType::LossyTransmissionLine => return Err(unavailable()),
            _ => {} // Ideal sources and lossless elements have no intrinsic noise.
        }
    }
    Ok(sources)
}

pub fn total_integrated_noise(results: &[NoiseResult]) -> f64 {
    if results.len() < 2 {
        return 0.0;
    }

    let mut total = 0.0;
    for i in 0..results.len() - 1 {
        let f1 = results[i].frequency;
        let f2 = results[i + 1].frequency;
        let n1 = results[i].noise_spectral_density;
        let n2 = results[i + 1].noise_spectral_density;

        let avg_power = (n1 * n1 + n2 * n2) / 2.0;
        let df = f2 - f1;
        total += avg_power * df;
    }

    total.sqrt()
}

pub fn noise_figure(noise_output: f64, noise_input: f64, gain: f64) -> f64 {
    if noise_input > 0.0 && gain > 0.0 {
        let snr_input = gain * gain * noise_input / (4.0 * KB * T);
        let snr_output = gain * gain * noise_input / noise_output;
        10.0 * (snr_input / snr_output).log10()
    } else {
        0.0
    }
}
