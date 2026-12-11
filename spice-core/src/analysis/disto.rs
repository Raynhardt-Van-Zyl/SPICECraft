use crate::analysis::ACAnalysis;
use crate::circuit::Circuit;
use crate::Result;
use num_complex::Complex64;
use std::f64::consts::PI;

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

    pub fn run(&self, circuit: &Circuit) -> Result<Vec<DistoResult>> {
        let mut results = Vec::with_capacity(self.num_points);
        let decades = (self.end_freq / self.start_freq).log10();
        let points_per_decade = self.num_points as f64 / decades;

        for i in 0..self.num_points {
            let decade = i as f64 / points_per_decade;
            let freq = self.start_freq * 10.0_f64.powf(decade);

            let disto_result = self.compute_distortion_at_frequency(circuit, freq)?;
            results.push(disto_result);
        }

        Ok(results)
    }

    fn compute_distortion_at_frequency(&self, circuit: &Circuit, freq: f64) -> Result<DistoResult> {
        let omega = 2.0 * PI * freq;
        let ac = ACAnalysis::new(self.start_freq, self.end_freq, self.num_points);
        let ac_results = ac.run(circuit)?;

        let mut second_harmonic = Complex64::new(0.0, 0.0);
        let mut third_harmonic = Complex64::new(0.0, 0.0);
        let mut fundamental = Complex64::new(0.0, 0.0);

        if let Some(ref ac_result) = ac_results.first() {
            fundamental = ac_result
                .voltages
                .iter()
                .fold(Complex64::new(0.0, 0.0), |acc, &v| acc + v)
                / ac_result.voltages.len() as f64;
        }

        let _two_omega = 2.0 * omega;
        for elem in circuit.elements() {
            match elem.element_type() {
                crate::circuit::elements::ElementType::Diode
                | crate::circuit::elements::ElementType::Mosfet
                | crate::circuit::elements::ElementType::VDMOS
                | crate::circuit::elements::ElementType::BJT
                | crate::circuit::elements::ElementType::JFET
                | crate::circuit::elements::ElementType::BSIM3 => {
                    let distortion = self.compute_device_distortion(elem.as_ref(), circuit, freq);
                    second_harmonic = second_harmonic + distortion.0;
                    third_harmonic = third_harmonic + distortion.1;
                }
                _ => {}
            }
        }

        let second_harm_db =
            20.0 * (second_harmonic.norm() / fundamental.norm().max(1e-12)).log10();
        let third_harm_db = 20.0 * (third_harmonic.norm() / fundamental.norm().max(1e-12)).log10();
        let total_distortion = ((second_harmonic.norm().powi(2) + third_harmonic.norm().powi(2))
            .sqrt()
            / fundamental.norm().max(1e-12))
        .sqrt();
        let total_distortion_db = 20.0 * total_distortion.log10();

        Ok(DistoResult {
            frequency: freq,
            omega,
            second_harmonic_amplitude: second_harmonic.norm(),
            second_harmonic_dB: second_harm_db,
            third_harmonic_amplitude: third_harmonic.norm(),
            third_harmonic_dB: third_harm_db,
            total_distortion_percent: total_distortion * 100.0,
            total_distortion_dB: total_distortion_db,
        })
    }

    fn compute_device_distortion(
        &self,
        element: &dyn crate::circuit::elements::Element,
        _circuit: &Circuit,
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
