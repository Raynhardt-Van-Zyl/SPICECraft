use super::ac::{ac_bias, ACAnalysis, ACSweepMode};
use super::dc::DCSweepAnalysis;
use crate::circuit::elements::{
    Bipolar, CurrentSource, Diode, ElementType, Mosfet, Resistor, VoltageSource, JFET,
};
use crate::circuit::{Circuit, ElementState};
use crate::solver::MNAMatrixComplex;
use crate::stamping::ComplexEquationSystem;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseInputKind {
    Voltage,
    Current,
}

/// Output and equivalent input noise at one frequency.
#[derive(Debug, Clone)]
pub struct InputNoiseResult {
    pub output: NoiseResult,
    pub input_kind: NoiseInputKind,
    /// Complex output voltage per unit input in the declared polarity (V/V or V/A).
    pub transfer: Complex64,
    /// Amplitude density in V/√Hz or A/√Hz. Undefined at zero gain.
    pub input_noise: Option<f64>,
}

impl InputNoiseResult {
    /// Magnitude of the small-signal transfer, in V/V or V/A.
    pub fn gain(&self) -> f64 {
        self.transfer.norm()
    }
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
        self.solve_frequencies(circuit, None, |output, _, _| Ok(output))
    }

    /// Use the same frequency grid as [Self::run] and refer output noise to
    /// one independent source. Its AC magnitude and phase are ignored. Its DC
    /// value still contributes to the operating point of nonlinear devices.
    pub fn run_with_input(
        &self,
        circuit: &Circuit,
        input_source: &str,
    ) -> Result<Vec<InputNoiseResult>> {
        self.run_input(circuit, input_source, None)
    }

    /// Refer noise to one independent source using .NOISE sweep semantics.
    /// LIN specifies the total point count, DEC and OCT use points per interval.
    pub fn run_sweep_with_input(
        &self,
        circuit: &Circuit,
        input_source: &str,
        mode: ACSweepMode,
    ) -> Result<Vec<InputNoiseResult>> {
        self.run_input(circuit, input_source, Some(mode))
    }

    fn run_input(
        &self,
        circuit: &Circuit,
        input_source: &str,
        mode: Option<ACSweepMode>,
    ) -> Result<Vec<InputNoiseResult>> {
        let index = input_source_index(circuit, input_source)?;
        let source = circuit.elements()[index].as_any();
        let (input_kind, p, n) = if let Some(v) = source.downcast_ref::<VoltageSource>() {
            (NoiseInputKind::Voltage, v.node_p, v.node_n)
        } else if let Some(i) = source.downcast_ref::<CurrentSource>() {
            (NoiseInputKind::Current, i.node_p, i.node_n)
        } else {
            return Err(SpicError::Analysis(format!(
                "invalid noise input '{input_source}'"
            )));
        };
        if p == n || p >= circuit.node_count() || n >= circuit.node_count() {
            return Err(SpicError::Analysis(format!(
                "invalid terminals on noise input '{input_source}'"
            )));
        }
        self.solve_frequencies(circuit, mode, |output, eq, z| {
            // The transfer is z^T b for a unit real source. The voltage
            // source drives its branch equation, and a positive current
            // source removes current from p and injects it at n.
            let transfer = match input_kind {
                NoiseInputKind::Voltage => {
                    let branch = eq.branch_current_index(input_source).ok_or_else(|| {
                        SpicError::Analysis(format!("missing noise input branch '{input_source}'"))
                    })?;
                    z[branch]
                }
                NoiseInputKind::Current => adjoint_node(z, n) - adjoint_node(z, p),
            };
            let gain = transfer.norm();
            let input_noise = (gain != 0.0).then(|| output.total_noise / gain);
            if !gain.is_finite()
                || input_noise
                    .is_some_and(|x| !x.is_finite() || (x == 0.0 && output.total_noise != 0.0))
            {
                return Err(SpicError::Analysis(format!(
                    "unrepresentable input noise for '{input_source}' at {} Hz",
                    output.frequency
                )));
            }
            Ok(InputNoiseResult {
                output,
                input_kind,
                transfer,
                input_noise,
            })
        })
    }

    /// .NOISE uses the .AC frequency grid. The named independent source is
    /// validated only. All signal drives are suppressed for output noise.
    pub(crate) fn run_sweep(
        &self,
        circuit: &Circuit,
        input_source: &str,
        mode: ACSweepMode,
    ) -> Result<Vec<NoiseResult>> {
        input_source_index(circuit, input_source)?;
        self.solve_frequencies(circuit, Some(mode), |output, _, _| Ok(output))
    }

    fn grid(
        &self,
        circuit: &Circuit,
        mode: Option<ACSweepMode>,
    ) -> Result<(usize, usize, Vec<f64>)> {
        let grid = ACAnalysis::new(self.start_freq, self.end_freq, self.num_points);
        let Some(mode) = mode else {
            let node = |name: &str| {
                circuit
                    .get_node_index(name)
                    .ok_or_else(|| SpicError::NodeNotFound(name.to_owned()))
            };
            return Ok((
                node(&self.output_node)?,
                node(&self.ref_node)?,
                grid.frequencies()?,
            ));
        };
        let output = noise_node(circuit, &self.output_node)?;
        let reference = noise_node(circuit, &self.ref_node)?;
        if output == reference {
            return Err(SpicError::Analysis(
                ".NOISE requires distinct output and reference nodes".into(),
            ));
        }
        let grid = grid.with_sweep_mode(mode);
        let frequencies = match mode {
            ACSweepMode::Linear => grid.frequencies()?,
            ACSweepMode::Decade | ACSweepMode::Octave => grid.interval_frequencies()?,
        };
        Ok((output, reference, frequencies))
    }

    fn solve_frequencies<R>(
        &self,
        circuit: &Circuit,
        mode: Option<ACSweepMode>,
        finish: impl Fn(NoiseResult, &ComplexEquationSystem, &[Complex64]) -> Result<R>,
    ) -> Result<Vec<R>> {
        let (output, reference, frequencies) = self.grid(circuit, mode)?;
        let bias = ac_bias(circuit)?;
        let mut sources = None;
        let mut results = Vec::with_capacity(frequencies.len());

        for frequency in frequencies {
            let omega = std::f64::consts::TAU * frequency;
            let mut mna = match &bias {
                Some(state) => MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, state),
                None => MNAMatrixComplex::stamp_ac(circuit, omega),
            };

            // Private junction indices are frequency-independent. Resolve
            // them from the first actual stamp, once per sweep.
            let sources = match &mut sources {
                Some(sources) => sources,
                None => sources.insert(noise_sources(circuit, bias.as_ref(), &mna.eq)?),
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
            let z = z.as_slice();
            let mut total = 0.0_f64;
            let mut contributions = Vec::new();
            for source in sources.iter() {
                let transfer = adjoint_node(z, source.p) - adjoint_node(z, source.n);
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
            let point = NoiseResult {
                frequency,
                total_noise: total,
                noise_spectral_density: total,
                contributions,
            };
            results.push(finish(point, &mna.eq, z)?);
        }
        Ok(results)
    }
}

fn adjoint_node(z: &[Complex64], node: usize) -> Complex64 {
    node.checked_sub(1).map_or(Complex64::ZERO, |i| z[i])
}

fn input_source_index(circuit: &Circuit, input_source: &str) -> Result<usize> {
    let index = DCSweepAnalysis::find_source_index(circuit, input_source)?;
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
    Ok(index)
}

fn noise_node(circuit: &Circuit, name: &str) -> Result<usize> {
    let mut nodes = (0..circuit.node_count()).filter(|&index| {
        circuit
            .node_name(index)
            .is_some_and(|node| node.eq_ignore_ascii_case(name))
    });
    let node = nodes
        .next()
        // A netlist has a second name for ground.
        .or_else(|| circuit.get_node_index(name))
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
    layout: &ComplexEquationSystem,
) -> Result<Vec<NoiseSource<'a>>> {
    let kelvin = circuit.ambient_temperature_c().map_or(T, |c| c + 273.15);
    let four_kt = 4.0 * KB * kelvin;
    let mut sources = Vec::new();
    for (id, element) in circuit.elements().iter().enumerate() {
        let name = element.get_name();
        let device = element.as_any();
        let unavailable = || SpicError::Analysis(format!("unsupported noise model for '{name}'"));
        let diode = device.downcast_ref::<Diode>();
        let anode = layout.diode_anode(id);
        let intrinsic = layout.intrinsic_nodes(id);
        let valid_port = |node| {
            node < circuit.node_count()
                || Some(node) == anode
                || intrinsic.is_some_and(|nodes| nodes.contains(&node))
        };
        let mut add = |p, n, kind, power: f64| -> Result<()> {
            if !valid_port(p) || !valid_port(n) || !power.is_finite() || power < 0.0 {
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
                if r.effective_resistance() < 0.0 {
                    return Err(SpicError::Analysis(format!(
                        "negative resistor '{}' has no thermal noise model, use a noiseless G source",
                        r.name
                    )));
                }
                add(
                    r.node_p,
                    r.node_n,
                    NoiseType::Thermal,
                    four_kt / r.effective_resistance(),
                )?;
            }
            ElementType::Diode => {
                let diode = diode.ok_or_else(unavailable)?;
                let state = bias
                    .and_then(|b| b.diode_state(id))
                    .ok_or_else(unavailable)?;
                if let Some(anode) = anode {
                    // Only the junction sees the storage admittance in parallel.
                    // Let the AC network transfer each physical current source.
                    add(
                        anode,
                        diode.node_n,
                        NoiseType::Shot,
                        2.0 * Q * state.current.abs(),
                    )?;
                    add(diode.node_p, anode, NoiseType::Thermal, four_kt / diode.rs)?;
                    continue;
                }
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
                let q = Bipolar::of(element.as_ref()).ok_or_else(unavailable)?;
                let state = bias.and_then(|b| b.bjt_state(id)).ok_or_else(unavailable)?;
                // Shot noise belongs to the junctions behind the series
                // resistances. Let the AC network transfer each source.
                let nodes = intrinsic.unwrap_or_else(|| q.nodes());
                let [c, b, e] = nodes;
                add(c, e, NoiseType::Shot, 2.0 * Q * state.ic.abs())?;
                add(b, e, NoiseType::Shot, 2.0 * Q * state.ib.abs())?;
                for ((terminal, node), r) in q.nodes().into_iter().zip(nodes).zip(q.series.0) {
                    if r != 0.0 {
                        add(terminal, node, NoiseType::Thermal, four_kt / r)?;
                    }
                }
            }
            ElementType::Mosfet => {
                let mos = device.downcast_ref::<Mosfet>().ok_or_else(unavailable)?;
                let bias = bias.ok_or_else(unavailable)?;
                let state = bias.mosfet_state(id).ok_or_else(unavailable)?;
                if let Some(diodes) = mos.body_diodes() {
                    let voltages = bias.mosfet_body_bias(id, state);
                    for (diode, voltage) in diodes.into_iter().zip(voltages) {
                        if mos.node_b != diode.pin {
                            let (current, _) = diode.current_and_slope(voltage);
                            add(
                                mos.node_b,
                                diode.pin,
                                NoiseType::Shot,
                                2.0 * Q * current.abs(),
                            )?;
                        }
                    }
                }
                // Long-channel saturation approximation, gamma = 2/3.
                add(
                    mos.node_d,
                    mos.node_s,
                    NoiseType::Thermal,
                    four_kt * (2.0 / 3.0) * state.gm.abs(),
                )?;
            }
            ElementType::JFET => {
                let jfet = device.downcast_ref::<JFET>().ok_or_else(unavailable)?;
                let model = &jfet.model;
                if model.rd != 0.0 || model.rs != 0.0 || !model.valid_temperature_model() {
                    return Err(unavailable());
                }
                let state = bias.ok_or_else(unavailable)?;
                let voltage = |node| {
                    state
                        .node_voltages
                        .get(&node)
                        .copied()
                        .ok_or_else(unavailable)
                };
                let vd = voltage(jfet.node_d)?;
                let vg = voltage(jfet.node_g)?;
                let vs = voltage(jfet.node_s)?;
                // LEVEL=1, NLEV=2 uses the local channel gm for both lead
                // orientations. The gate junctions affect bias and gain but
                // have no independent shot-noise source in this model.
                let (_, gm, _) = jfet.ids(vg - vs, vd - vs);
                add(
                    jfet.node_d,
                    jfet.node_s,
                    NoiseType::Thermal,
                    four_kt * (2.0 / 3.0) * gm.abs(),
                )?;
            }
            ElementType::BSIM3
            | ElementType::VDMOS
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
