use crate::analysis::{ACAnalysis, ACResult};
use crate::circuit::Circuit;
use crate::{Result, SpicError};
use num_complex::Complex64;

#[derive(Debug, Clone)]
pub struct DistortionAnalysis {
    pub start_freq: f64,
    pub end_freq: f64,
    pub num_points: usize,
    pub reference_signal: String,
    pub temperature: f64,
}

impl Default for DistortionAnalysis {
    fn default() -> Self {
        Self {
            start_freq: 1e3,
            end_freq: 1e6,
            num_points: 10,
            reference_signal: String::from("out"),
            temperature: 300.0,
        }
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

    /// Normalizes the harmonic estimates to the reference node's AC magnitude
    /// at each frequency. Device harmonic amplitudes are heuristic estimates
    /// using fixed model parameters and bias assumptions.
    pub fn run(&self, circuit: &Circuit) -> Result<Vec<DistoResult>> {
        let node = circuit
            .get_node_index(&self.reference_signal)
            .ok_or_else(|| SpicError::NodeNotFound(self.reference_signal.clone()))?;
        let column = node.checked_sub(1).ok_or_else(|| {
            SpicError::Analysis("distortion reference must be a non-ground node".into())
        })?;
        if !self.temperature.is_finite() || self.temperature <= 0.0 {
            return Err(SpicError::Analysis(
                "distortion temperature must be positive and finite in kelvin".into(),
            ));
        }
        ACAnalysis::new(self.start_freq, self.end_freq, self.num_points)
            .run(circuit)?
            .into_iter()
            .map(|sample| self.compute_distortion_at_frequency(circuit, &sample, column))
            .collect()
    }

    fn compute_distortion_at_frequency(
        &self,
        circuit: &Circuit,
        sample: &ACResult,
        column: usize,
    ) -> Result<DistoResult> {
        let freq = sample.frequency;
        let fundamental = sample
            .voltages
            .get(column)
            .ok_or_else(|| SpicError::NodeNotFound(self.reference_signal.clone()))?
            .norm();
        if !fundamental.is_finite() || fundamental == 0.0 {
            return Err(SpicError::Analysis(format!(
                "distortion reference '{}' has zero or non-finite AC amplitude at {freq} Hz",
                self.reference_signal
            )));
        }

        let mut second_harmonic = Complex64::new(0.0, 0.0);
        let mut third_harmonic = Complex64::new(0.0, 0.0);
        for element in circuit.elements() {
            let (second, third) = self.compute_device_distortion(element.as_ref(), freq);
            second_harmonic += second;
            third_harmonic += third;
        }

        let second = second_harmonic.norm();
        let third = third_harmonic.norm();
        let total = second.hypot(third);
        let total_distortion_percent = total / fundamental * 100.0;
        if !total_distortion_percent.is_finite() {
            return Err(SpicError::Analysis(format!(
                "non-finite distortion estimate at {freq} Hz"
            )));
        }
        // Zero harmonic content corresponds to -infinity dB.
        let relative_db = |magnitude: f64| 20.0 * (magnitude.log10() - fundamental.log10());
        Ok(DistoResult {
            frequency: freq,
            omega: sample.omega,
            second_harmonic_amplitude: second,
            second_harmonic_dB: relative_db(second),
            third_harmonic_amplitude: third,
            third_harmonic_dB: relative_db(third),
            total_distortion_percent,
            total_distortion_dB: relative_db(total),
        })
    }

    fn compute_device_distortion(
        &self,
        element: &dyn crate::circuit::elements::Element,
        freq: f64,
    ) -> (Complex64, Complex64) {
        let k = 1.38e-23;
        let t = self.temperature;
        let q = 1.6e-19;

        let kt = k * t / q;

        match element.element_type() {
            crate::circuit::elements::ElementType::Diode => {
                let is = 1e-14_f64;
                let id = is * ((0.7 / kt).exp() - 1.0);
                let gm = id / kt;

                let second_harm = Complex64::new(0.0, gm / (8.0 * freq));
                let third_harm = Complex64::new(0.0, 0.0);
                (second_harm, third_harm)
            }
            crate::circuit::elements::ElementType::Mosfet => {
                let vgs = 2.5;
                let vds: f64 = 5.0;
                let beta: f64 = 1e-4;
                let vth: f64 = 0.7;

                let vgs_eff: f64 = (vgs - vth).max(0.0);
                let _ids = if vds < vgs_eff {
                    beta * (vgs_eff - vth - vds / 2.0) * vds
                } else {
                    beta / 2.0 * vgs_eff.powi(2)
                };

                let gm = if vds < vgs_eff {
                    beta * vds
                } else {
                    beta * vgs_eff
                };

                let second_harm = Complex64::new(0.0, gm / (16.0 * freq));
                let third_harm = Complex64::new(0.0, gm / (64.0 * freq));
                (second_harm, third_harm)
            }
            crate::circuit::elements::ElementType::BJT => {
                let is = 1e-15_f64;
                let vbe = 0.7;
                let ie = is * ((vbe / kt).exp() - 1.0);
                let gm = ie / kt;

                let second_harm = Complex64::new(0.0, gm / (8.0 * freq));
                let third_harm = Complex64::new(0.0, gm / (24.0 * freq));
                (second_harm, third_harm)
            }
            _ => (Complex64::new(0.0, 0.0), Complex64::new(0.0, 0.0)),
        }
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
