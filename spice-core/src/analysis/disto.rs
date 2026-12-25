use super::ac::{ac_bias, ACAnalysis, ACSweepMode};
use crate::circuit::elements::{
    Bipolar, CurrentSource, Diode, ElementType, Mosfet, MosfetState, NonlinearMagneticCore,
    VoltageSource, JFET,
};
use crate::circuit::{Circuit, ElementState};
use crate::solver::MNAMatrixComplex;
use crate::stamping::ComplexEquationSystem;
use crate::{Result, SpicError};
use nalgebra::DVector;
use num_complex::Complex64;
use std::f64::consts::TAU;

#[derive(Debug, Clone)]
pub struct DistortionAnalysis {
    pub start_freq: f64,
    pub end_freq: f64,
    pub num_points: usize,
    pub reference_signal: String,
    /// The legacy default of 300.0 selects each device's operating
    /// temperature, as in DC and AC. Other overrides are rejected. Set the
    /// device temperature directly to change its bias and derivatives together.
    pub temperature: f64,
}

impl Default for DistortionAnalysis {
    fn default() -> Self {
        Self::new(1e3, 1e6, 10)
    }
}

impl DistortionAnalysis {
    pub fn new(start_freq: f64, end_freq: f64, num_points: usize) -> Self {
        Self {
            start_freq,
            end_freq,
            num_points,
            reference_signal: String::from("out"),
            temperature: 300.0,
        }
    }

    pub fn reference_signal(mut self, name: &str) -> Self {
        self.reference_signal = name.to_string();
        self
    }

    /// Single-tone weak-signal distortion about the DC operating point.
    /// AC source phasors and returned voltage magnitudes use peak units.
    /// H2 and H3 include only their leading orders in drive amplitude. The
    /// stimulus must be small enough to stay within the local device region.
    pub fn run(&self, circuit: &Circuit) -> Result<Vec<DistoResult>> {
        let frequencies =
            ACAnalysis::new(self.start_freq, self.end_freq, self.num_points).frequencies()?;
        self.solve(circuit, frequencies, None)
    }

    /// Single-tone .DISTO with dedicated DISTOF1 drives. LIN counts interior
    /// frequencies, DEC and OCT count steps in one decade or octave.
    pub fn run_sweep(&self, circuit: &Circuit, mode: ACSweepMode) -> Result<Vec<DistoResult>> {
        if self.start_freq <= 0.0 || self.num_points == 0 {
            return Err(SpicError::Analysis(
                ".DISTO requires positive frequencies and point count".into(),
            ));
        }
        let mut grid =
            ACAnalysis::new(self.start_freq, self.end_freq, self.num_points).with_sweep_mode(mode);
        let frequencies = match mode {
            ACSweepMode::Linear => {
                // ngspice includes both endpoints in addition to LIN's interior samples.
                grid.num_points = self
                    .num_points
                    .checked_add(2)
                    .ok_or_else(|| SpicError::Analysis(".DISTO point count overflow".into()))?;
                grid.frequencies()?
            }
            ACSweepMode::Decade | ACSweepMode::Octave => grid.interval_frequencies()?,
        };
        let drives = disto_drives(circuit)?;
        self.solve(circuit, frequencies, Some(&drives))
    }

    fn solve(
        &self,
        circuit: &Circuit,
        frequencies: Vec<f64>,
        drives: Option<&[Drive<'_>]>,
    ) -> Result<Vec<DistoResult>> {
        let node = circuit
            .get_node_index(&self.reference_signal)
            .ok_or_else(|| SpicError::NodeNotFound(self.reference_signal.clone()))?;
        let column = node.checked_sub(1).ok_or_else(|| {
            SpicError::Analysis("distortion reference must be a non-ground node".into())
        })?;
        if self.temperature != 300.0 {
            return Err(SpicError::Analysis(
                "distortion uses device temperatures; analysis-wide overrides are unsupported"
                    .into(),
            ));
        }
        for element in circuit.elements() {
            if matches!(
                element.element_type(),
                ElementType::VDMOS
                    | ElementType::BSIM3
                    | ElementType::VoltageControlledSwitch
                    | ElementType::CurrentControlledSwitch
            ) || element.as_any().is::<NonlinearMagneticCore>()
            {
                return Err(SpicError::Analysis(format!(
                    "distortion does not support nonlinear element '{}'",
                    element.get_name()
                )));
            }
        }
        let bias = ac_bias(circuit)?;
        let mut currents = None;
        frequencies
            .into_iter()
            .map(|frequency| {
                self.solve_frequency(
                    circuit,
                    frequency,
                    column,
                    bias.as_ref(),
                    &mut currents,
                    drives,
                )
            })
            .collect()
    }

    fn solve_frequency(
        &self,
        circuit: &Circuit,
        frequency: f64,
        column: usize,
        bias: Option<&ElementState>,
        currents: &mut Option<Vec<Current>>,
        drives: Option<&[Drive<'_>]>,
    ) -> Result<DistoResult> {
        let omega = TAU * frequency;
        let stamp = |w| match bias {
            Some(state) => MNAMatrixComplex::stamp_ac_operating_point(circuit, w, state),
            None => MNAMatrixComplex::stamp_ac(circuit, w),
        };
        let mut system = stamp(omega);
        // Use the same private junctions as the fundamental and harmonic
        // systems. Their indices are stable throughout the sweep.
        let currents: &[Current] = match (bias, currents) {
            (None, _) => &[],
            (Some(_), Some(terms)) => terms,
            (Some(state), slot) => slot.insert(nonlinear_currents(circuit, state, &system.eq)?),
        };
        if let Some(drives) = drives {
            system.eq.rhs.fill(Complex64::ZERO);
            for drive in drives {
                match *drive {
                    Drive::Voltage(name, value) => {
                        let row = system.eq.branch_current_index(name).ok_or_else(|| {
                            SpicError::Analysis(format!(
                                "missing DISTOF1 voltage source branch '{name}'"
                            ))
                        })?;
                        system.eq.add_rhs(row, value);
                    }
                    Drive::Current(port, value) => port.inject(&mut system.eq, value),
                }
            }
        }
        let first = system.solve_ac().map_err(|error| match error {
            SpicError::Analysis(reason) => SpicError::Analysis(format!(
                "distortion fundamental at {frequency} Hz: {reason}"
            )),
            other => {
                SpicError::Solver(format!("distortion fundamental at {frequency} Hz: {other}"))
            }
        })?;
        let fundamental = first[column].norm();
        if !fundamental.is_finite() || fundamental == 0.0 {
            return Err(SpicError::Analysis(format!(
                "distortion reference '{}' has zero or non-finite AC amplitude at {frequency} Hz",
                self.reference_signal
            )));
        }
        let harmonic = |order: f64, second: Option<&DVector<Complex64>>| {
            let w = order * omega;
            if !w.is_finite() {
                return Err(SpicError::Analysis(format!(
                    "non-finite harmonic frequency at {frequency} Hz"
                )));
            }
            let mut matrix = stamp(w);
            // Higher harmonics have no independent sources. Their drive
            // is the negative of the nonlinear terms on the KCL left side.
            matrix.eq.rhs.fill(Complex64::ZERO);
            for current in currents {
                current.inject(&mut matrix.eq, w, &first, second);
            }
            matrix.solve_ac().map_err(|e| {
                SpicError::Solver(format!(
                    "distortion harmonic {order} at fundamental {frequency} Hz: {e}"
                ))
            })
        };
        let (second, third) = if currents.is_empty() {
            (0.0, 0.0)
        } else {
            let v2 = harmonic(2.0, None)?;
            let v3 = harmonic(3.0, Some(&v2))?;
            (v2[column].norm(), v3[column].norm())
        };
        let total = second.hypot(third);
        let total_distortion_percent = total / fundamental * 100.0;
        if !total_distortion_percent.is_finite() {
            return Err(SpicError::Analysis(format!(
                "non-finite distortion estimate at {frequency} Hz"
            )));
        }
        // Zero harmonic content corresponds to -infinity dB.
        let relative_db = |magnitude: f64| 20.0 * (magnitude.log10() - fundamental.log10());
        Ok(DistoResult {
            frequency,
            omega,
            second_harmonic_amplitude: second,
            second_harmonic_dB: relative_db(second),
            third_harmonic_amplitude: third,
            third_harmonic_dB: relative_db(third),
            total_distortion_percent,
            total_distortion_dB: relative_db(total),
        })
    }
}

enum Drive<'a> {
    Voltage(&'a str, Complex64),
    Current(Port, Complex64),
}

fn disto_drives(circuit: &Circuit) -> Result<Vec<Drive<'_>>> {
    let mut drives = Vec::new();
    let mut active = false;
    for element in circuit.elements() {
        let mut phasor = |magnitude: f64, phase: f64| {
            if !magnitude.is_finite() || !phase.is_finite() {
                return Err(SpicError::Analysis(format!(
                    "non-finite DISTOF1 excitation on '{}'",
                    element.get_name()
                )));
            }
            active |= magnitude != 0.0;
            Ok(Complex64::from_polar(magnitude, phase.to_radians()))
        };
        if let Some(v) = element.as_any().downcast_ref::<VoltageSource>() {
            if let Some((m, p)) = v.disto_f1 {
                drives.push(Drive::Voltage(&v.name, phasor(m, p)?));
            }
        } else if let Some(i) = element.as_any().downcast_ref::<CurrentSource>() {
            if let Some((m, p)) = i.disto_f1 {
                drives.push(Drive::Current(Port(i.node_p, i.node_n), phasor(m, p)?));
            }
        }
    }
    if !active {
        return Err(SpicError::Analysis(
            ".DISTO requires a nonzero DISTOF1 excitation".into(),
        ));
    }
    Ok(drives)
}

#[derive(Clone, Copy)]
struct Port(usize, usize);

impl Port {
    fn inject(self, eq: &mut ComplexEquationSystem, current: Complex64) {
        if self.0 > 0 {
            eq.add_rhs(self.0 - 1, -current);
        }
        if self.1 > 0 {
            eq.add_rhs(self.1 - 1, current);
        }
    }

    fn voltage(self, v: &DVector<Complex64>) -> Complex64 {
        let node = |i: usize| if i == 0 { Complex64::ZERO } else { v[i - 1] };
        node(self.0) - node(self.1)
    }
}

// One homogeneous term of a branch current or charge Taylor polynomial.
// Each factor can be controlled by a different pair of nodes, e.g. Vgs * Vds.
#[derive(Clone, Copy)]
enum Product {
    Quadratic(Port, Port),
    Cubic(Port, Port, Port),
}

struct Current {
    output: Port,
    conduction: f64,
    charge: f64,
    product: Product,
}

impl Current {
    fn inject(
        &self,
        eq: &mut ComplexEquationSystem,
        harmonic_omega: f64,
        first: &DVector<Complex64>,
        second: Option<&DVector<Complex64>>,
    ) {
        // Re(V exp(jwt)) has positive-frequency coefficient V/2.
        // For H2 multiply two fundamental phasors. For H3 mix the solved
        // H2 with the fundamental in both orders and add the direct cubic.
        let voltage_product = match (self.product, second) {
            (Product::Quadratic(x, y), None) => x.voltage(first) * y.voltage(first) / 2.0,
            (Product::Quadratic(x, y), Some(v2)) => {
                (x.voltage(first) * y.voltage(v2) + x.voltage(v2) * y.voltage(first)) / 2.0
            }
            (Product::Cubic(_, _, _), None) => return,
            (Product::Cubic(x, y, z), Some(_)) => {
                x.voltage(first) * y.voltage(first) * z.voltage(first) / 4.0
            }
        };
        // Differentiate the charge product at its output frequency. This
        // includes the H1 × H2 mixing term at 3ω. The AC matrix already
        // contains the linear conductance and differential capacitance.
        let coefficient = Complex64::new(self.conduction, harmonic_omega * self.charge);
        self.output.inject(eq, coefficient * voltage_product);
    }
}

fn nonlinear_currents(
    circuit: &Circuit,
    bias: &ElementState,
    layout: &ComplexEquationSystem,
) -> Result<Vec<Current>> {
    let mut terms = Vec::new();
    for (id, element) in circuit.elements().iter().enumerate() {
        let device = element.as_any();
        if !matches!(
            element.element_type(),
            ElementType::Diode | ElementType::BJT | ElementType::Mosfet | ElementType::JFET
        ) {
            continue;
        }
        let invalid = || {
            SpicError::Analysis(format!(
                "unsupported or invalid distortion model or bias for '{}'",
                element.get_name()
            ))
        };
        if element
            .get_nodes()
            .iter()
            .any(|&node| node >= circuit.node_count())
        {
            return Err(invalid());
        }
        let mut add = |output, conduction, charge, product| {
            if conduction != 0.0 || charge != 0.0 {
                terms.push(Current {
                    output,
                    conduction,
                    charge,
                    product,
                });
            }
        };
        let mut junction = |output, input, (i2, i3): (f64, f64), (q2, q3): (f64, f64)| {
            add(output, i2 / 2.0, q2 / 2.0, Product::Quadratic(input, input));
            add(
                output,
                i3 / 6.0,
                q3 / 6.0,
                Product::Cubic(input, input, input),
            );
        };
        if let Some(d) = device.downcast_ref::<Diode>() {
            if !d.valid_temperature_model() || !d.rs.is_finite() || d.rs < 0.0 {
                return Err(invalid());
            }
            let v = bias.diode_state(id).ok_or_else(invalid)?.voltage;
            if !d.has_storage() {
                let port = Port(d.node_p, d.node_n);
                junction(port, port, d.current_derivatives(v), (0.0, 0.0));
                continue;
            }
            // With storage, both the drive voltage and the nonlinear
            // current belong to the junction behind RS. Its private anode
            // has the same index at every frequency and harmonic.
            let anode = layout.diode_anode(id).unwrap_or(d.node_p);
            let [current, charge] = d.storage_derivatives(v).ok_or_else(|| {
                SpicError::Analysis(format!(
                    "distortion bias for '{}' is on the depletion boundary (FC × VJ)",
                    d.name
                ))
            })?;
            let port = Port(anode, d.node_n);
            junction(port, port, current, charge);
        } else if let Some(q) = Bipolar::of(element.as_ref()) {
            let nodes = layout.intrinsic_nodes(id).unwrap_or_else(|| q.nodes());
            let q = q.plain().ok_or_else(|| {
                SpicError::Analysis(format!(
                    "distortion of '{}' does not support BJT knee currents or leakage",
                    element.get_name()
                ))
            })?;
            if !q.model.valid_temperature_model() {
                return Err(invalid());
            }
            let state = bias.bjt_state(id).ok_or_else(invalid)?;
            // Every nonlinear current and charge is behind the series
            // resistances, which are linear and already in the AC matrix.
            let [c, b, e] = nodes;
            let be = Port(b, e);
            let bc = Port(b, c);
            let [forward, reverse, base_emitter, base_collector] =
                q.current_derivatives(state.vbe, state.vbc);
            let [qbe, qbc] = q.charge_derivatives(nodes, state.vbe, state.vbc);
            let boundary = |junction: &str| {
                let transit = if junction == "BE" && q.model.tf > 0.0 {
                    " or the Early-modulated TF charge boundary (VBE = 0)"
                } else {
                    ""
                };
                SpicError::Analysis(format!(
                    "distortion bias for '{}' is on the {junction} depletion boundary (FC × VJ){transit}",
                    q.name
                ))
            };
            let qbe = qbe.ok_or_else(|| boundary("BE"))?;
            let qbc = qbc.ok_or_else(|| boundary("BC"))?;
            let ce = Port(c, e);
            let ec = Port(e, c);
            let zero = (0.0, 0.0);
            junction(ce, be, forward.pure, zero);
            junction(ec, bc, reverse.pure, zero);
            junction(be, be, base_emitter.pure, qbe.pure);
            junction(bc, bc, base_collector.pure, qbc.pure);

            // Early modulation multiplies each exponential by a linear
            // function of both junction voltages. In local coordinates x is
            // the exponential's drive. The mixed Taylor terms are f_xy·xy
            // and f_xxy·x²y/2, with x and y exchanged for reverse transport.
            for (output, x, y, (i_xy, i_xxy), (q_xy, q_xxy)) in [
                (ce, be, bc, forward.mixed, zero),
                (ec, bc, be, reverse.mixed, zero),
                (be, be, bc, base_emitter.mixed, qbe.mixed),
                (bc, bc, be, base_collector.mixed, qbc.mixed),
            ] {
                add(output, i_xy, q_xy, Product::Quadratic(x, y));
                add(output, i_xxy / 2.0, q_xxy / 2.0, Product::Cubic(x, x, y));
            }
        } else if let Some(j) = device.downcast_ref::<JFET>() {
            let model = &j.model;
            if !model.valid_temperature_model()
                || [model.rd, model.rs].into_iter().any(|v| v != 0.0)
            {
                return Err(invalid());
            }
            let voltage = |node| bias.node_voltages.get(&node).copied().ok_or_else(invalid);
            let vg = voltage(j.node_g)?;
            for branch in j.junction_capacitors(id) {
                if branch.p == branch.n {
                    continue;
                }
                let port = Port(branch.p, branch.n);
                let v = vg - voltage(branch.n)?;
                let derivatives = j.gate_derivatives(v).ok_or_else(invalid)?;
                let charge = branch.depletion_derivatives(v).ok_or_else(|| {
                    SpicError::Analysis(format!(
                        "distortion bias for '{}' is on the gate depletion boundary (FC × PB)",
                        j.name
                    ))
                })?;
                junction(port, port, derivatives, charge);
            }
            if j.node_d != j.node_s {
                let polarity = j.polarity();
                let (beta, threshold) = model.channel_parameters();
                let (mut d, mut s) = (j.node_d, j.node_s);
                let drain = polarity * (voltage(d)? - voltage(s)?);
                if drain < 0.0 {
                    std::mem::swap(&mut d, &mut s);
                }
                // The JFET defines saturation as βu². MOS1 uses βu²/2.
                let channel = FetChannel {
                    gate: Port(j.node_g, s),
                    output: Port(d, s),
                    overdrive: polarity * (vg - voltage(s)?) - threshold,
                    drain: drain.abs(),
                    polarity,
                    beta: 2.0 * beta,
                    lambda: model.lambda,
                };
                channel.expand(&j.name, false, &mut terms)?;
            }
        } else if let Some(m) = device.downcast_ref::<Mosfet>() {
            if !m.model.valid_temperature_model() {
                return Err(invalid());
            }
            let state = bias.mosfet_state(id).ok_or_else(invalid)?;
            // Body junctions use the physical pins, even if the channel below reverses.
            let voltages = bias.mosfet_body_bias(id, state);
            let diodes = m.body_diodes();
            for (index, branch) in m.body_capacitors(id).into_iter().enumerate() {
                if branch.p == branch.n || (!branch.active() && diodes.is_none()) {
                    continue;
                }
                let voltage = voltages[index];
                let conduction = match diodes {
                    Some(pair) => pair[index].derivatives(voltage).ok_or_else(invalid)?,
                    None => (0.0, 0.0),
                };
                let charge = branch.depletion_derivatives(voltage).ok_or_else(|| {
                    let name = ["BS", "BD"][index];
                    SpicError::Analysis(format!(
                        "distortion bias for '{}' is on the {name} depletion boundary (FC × PB)",
                        m.name
                    ))
                })?;
                let port = Port(branch.p, branch.n);
                junction(port, port, conduction, charge);
            }
            mosfet_currents(m, state, &mut terms)?;
        } else {
            return Err(invalid());
        }
    }
    Ok(terms)
}

// Expand Id = polarity * beta * F(overdrive, Vds) * (1 + lambda Vds)
// in polarity-adjusted voltages. Even powers retain the current orientation,
// while the third-order terms pick up one additional polarity factor.
fn mosfet_currents(m: &Mosfet, state: &MosfetState, terms: &mut Vec<Current>) -> Result<()> {
    let model = &m.model;
    let channel = m.channel_bias(state.vgs, state.vds, state.vbs);
    let (d, s) = if channel.reverse {
        (m.node_s, m.node_d)
    } else {
        (m.node_d, m.node_s)
    };
    if model.gamma != 0.0 && m.node_b != s {
        return Err(SpicError::Analysis(format!(
            "distortion does not support varying body effect for '{}'",
            m.name
        )));
    }
    FetChannel {
        gate: Port(m.node_g, s),
        output: Port(d, s),
        overdrive: channel.overdrive,
        drain: channel.drain,
        polarity: channel.polarity,
        beta: channel.beta,
        lambda: model.lambda,
    }
    .expand(&m.name, model.gamma != 0.0, terms)
}

// In local drain/source coordinates both devices have the same polynomial
// in gate overdrive and drain voltage. beta here uses the MOS1 convention.
struct FetChannel {
    gate: Port,
    output: Port,
    overdrive: f64,
    drain: f64,
    polarity: f64,
    beta: f64,
    lambda: f64,
}

impl FetChannel {
    fn expand(&self, name: &str, body_effect: bool, terms: &mut Vec<Current>) -> Result<()> {
        let Self {
            gate: x,
            output: y,
            overdrive,
            drain,
            polarity,
            beta,
            lambda,
        } = *self;
        // Within the DC voltage tolerance the active piece is ambiguous.
        if overdrive.abs() <= 1e-6
            || (overdrive > 0.0
                && ((drain - overdrive).abs() <= 1e-6
                    || (drain <= 1e-6 && (lambda != 0.0 || body_effect))))
        {
            return Err(SpicError::Analysis(format!(
                "distortion bias for '{name}' is on a FET region boundary"
            )));
        }
        if overdrive < 0.0 {
            return Ok(());
        }
        let scaled = polarity * beta;
        let modulation = 1.0 + lambda * drain;
        let mut add = |coefficient, product| {
            if coefficient != 0.0 {
                terms.push(Current {
                    output: y,
                    conduction: coefficient,
                    charge: 0.0,
                    product,
                });
            }
        };
        use Product::{Cubic, Quadratic};
        if drain < overdrive {
            // F(a,b) = a b - b²/2.
            add(scaled * (modulation + lambda * drain), Quadratic(x, y));
            add(
                scaled * (lambda * (overdrive - drain) - modulation * 0.5),
                Quadratic(y, y),
            );
            add(beta * lambda, Cubic(x, y, y));
            add(-beta * lambda * 0.5, Cubic(y, y, y));
        } else {
            // F(a,b) = a²/2.
            add(scaled * modulation * 0.5, Quadratic(x, x));
            add(scaled * lambda * overdrive, Quadratic(x, y));
            add(beta * lambda * 0.5, Cubic(x, x, y));
        }
        Ok(())
    }
}

#[allow(non_snake_case)]
#[derive(Debug, Clone)]
pub struct DistoResult {
    pub frequency: f64,
    pub omega: f64,
    pub second_harmonic_amplitude: f64,
    pub second_harmonic_dB: f64,
    pub third_harmonic_amplitude: f64,
    pub third_harmonic_dB: f64,
    pub total_distortion_percent: f64,
    pub total_distortion_dB: f64,
}

impl DistoResult {
    pub fn print_summary(&self) {
        println!("Distortion Analysis at {} Hz", self.frequency);
        println!("======================================");
        println!(
            "2nd Harmonic Amplitude: {:.6}",
            self.second_harmonic_amplitude
        );
        println!("2nd Harmonic: {:.4} dB", self.second_harmonic_dB);
        println!(
            "3rd Harmonic Amplitude: {:.6}",
            self.third_harmonic_amplitude
        );
        println!("3rd Harmonic: {:.4} dB", self.third_harmonic_dB);
        println!("Total Distortion: {:.6}%", self.total_distortion_percent);
        println!("Total Distortion: {:.4} dB", self.total_distortion_dB);
    }
}

pub fn compute_intermodulation_distortion(f1: f64, f2: f64, _results: &[DistoResult]) -> IMDResult {
    let third_order_products = vec![
        (2.0 * f1 - f2, "2f1-f2"),
        (2.0 * f2 - f1, "2f2-f1"),
        (2.0 * f1 + f2, "2f1+f2"),
        (2.0 * f2 + f1, "2f2+f1"),
    ];

    IMDResult {
        fundamental_f1: f1,
        fundamental_f2: f2,
        third_order_products,
    }
}

#[derive(Debug, Clone)]
pub struct IMDResult {
    pub fundamental_f1: f64,
    pub fundamental_f2: f64,
    pub third_order_products: Vec<(f64, &'static str)>,
}

pub fn parse_disto_directive(line: &str) -> Option<(f64, f64, usize)> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 4 {
        return None;
    }

    let start_freq: f64 = parts[1].parse().ok()?;
    let end_freq: f64 = parts[2].parse().ok()?;
    let num_points: usize = parts[3].parse().ok()?;

    Some((start_freq, end_freq, num_points))
}
