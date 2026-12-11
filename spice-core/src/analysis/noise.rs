use crate::circuit::elements::{Diode, Element, ElementType, Resistor, BJT};
use crate::circuit::Circuit;
use crate::solver::MNAMatrixComplex;
use crate::Result;

pub const KB: f64 = 1.38e-23;
pub const T: f64 = 300.0;
pub const Q: f64 = 1.6e-19;

pub struct NoiseAnalysis {
    pub start_freq: f64,
    pub end_freq: f64,
    pub num_points: usize,
    pub output_node: String,
    pub ref_node: String,
}

#[derive(Debug, Clone)]
pub struct NoiseResult {
    pub frequency: f64,
    pub total_noise: f64,
    pub noise_spectral_density: f64,
    pub contributions: Vec<NoiseContribution>,
}

#[derive(Debug, Clone)]
pub struct NoiseContribution {
    pub source_name: String,
    pub noise_type: NoiseType,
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

    pub fn run(&self, circuit: &Circuit) -> Result<Vec<NoiseResult>> {
        crate::solver::mna::require_no_live_references(circuit, "noise")?;
        let mut results = Vec::with_capacity(self.num_points);

        let output_idx = circuit
            .get_node_index(&self.output_node)
            .ok_or(crate::SpicError::NodeNotFound(self.output_node.clone()))?;
        let ref_idx = circuit
            .get_node_index(&self.ref_node)
            .ok_or(crate::SpicError::NodeNotFound(self.ref_node.clone()))?;

        let decades = (self.end_freq / self.start_freq).log10();
        let points_per_decade = self.num_points as f64 / decades;

        for i in 0..self.num_points {
            let decade = i as f64 / points_per_decade;
            let freq = self.start_freq * 10.0_f64.powf(decade);
            let omega = 2.0 * std::f64::consts::PI * freq;

            let mut total_noise = 0.0;
            let mut contributions = Vec::new();

            for elem in circuit.elements() {
                let noise =
                    self.compute_noise_source(elem.as_ref(), circuit, omega, output_idx, ref_idx);
                if noise > 0.0 {
                    contributions.push(NoiseContribution {
                        source_name: elem.get_name().to_string(),
                        noise_type: self.get_noise_type(elem.as_ref()),
                        value: noise,
                    });
                    total_noise += noise * noise;
                }
            }

            let total_noise = total_noise.sqrt();
            let noise_spectral_density = total_noise;

            results.push(NoiseResult {
                frequency: freq,
                total_noise,
                noise_spectral_density,
                contributions,
            });
        }

        Ok(results)
    }

    fn compute_noise_source(
        &self,
        element: &dyn Element,
        circuit: &Circuit,
        _omega: f64,
        _output_idx: usize,
        _ref_idx: usize,
    ) -> f64 {
        let kt = KB * T;

        match element.element_type() {
            ElementType::Resistor => {
                let resistor = element.as_any().downcast_ref::<Resistor>().unwrap();
                let r = resistor.value;
                if r > 0.0 {
                    4.0 * kt / r
                } else {
                    0.0
                }
            }
            ElementType::Diode => {
                let diode = element.as_any().downcast_ref::<Diode>().unwrap();
                let is = diode.is;
                2.0 * Q * is
            }
            ElementType::BJT => {
                let bjt = element.as_any().downcast_ref::<BJT>().unwrap();
                let is = bjt.model.is;
                let bf = bjt.model.bf;
                let noise = 2.0 * Q * is * (1.0 + 1.0 / bf);
                noise
            }
            ElementType::Mosfet => {
                let gm = self.estimate_mosfet_gm(element, circuit);
                let noise = 4.0 * kt * gm;
                noise
            }
            ElementType::BSIM3 => {
                let gm = self.estimate_mosfet_gm(element, circuit);
                let noise = 4.0 * kt * gm;
                noise
            }
            ElementType::VoltageSource => {
                let _vs = element
                    .as_any()
                    .downcast_ref::<crate::circuit::elements::VoltageSource>()
                    .unwrap();
                let r = 1e-6;
                4.0 * kt / r
            }
            _ => 0.0,
        }
    }

    fn estimate_mosfet_gm(&self, element: &dyn Element, circuit: &Circuit) -> f64 {
        let nodes = element.get_nodes();
        if nodes.len() < 4 {
            return 1e-6;
        }

        let mut mna = MNAMatrixComplex::stamp_ac(circuit, 1.0);

        match mna.solve_ac() {
            Ok(voltages) => {
                let _vg_idx = nodes[1];
                let vd_idx = nodes[0];
                let vs_idx = nodes[2];

                if vd_idx > 0 && vs_idx > 0 && vd_idx <= voltages.len() && vs_idx <= voltages.len()
                {
                    let vd = voltages[vd_idx - 1].re;
                    let vs = voltages[vs_idx - 1].re;
                    let vds = vd - vs;

                    if vds > 0.1 {
                        return 1e-3;
                    }
                }
                1e-6
            }
            Err(_) => 1e-6,
        }
    }

    fn get_noise_type(&self, element: &dyn Element) -> NoiseType {
        match element.element_type() {
            ElementType::Resistor => NoiseType::Thermal,
            ElementType::Diode => NoiseType::Shot,
            ElementType::BJT => NoiseType::Shot,
            ElementType::Mosfet => NoiseType::Flicker,
            ElementType::BSIM3 => NoiseType::Flicker,
            ElementType::VoltageSource => NoiseType::Thermal,
            _ => NoiseType::Total,
        }
    }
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

        let avg_noise = (n1 + n2) / 2.0;
        let df = f2 - f1;
        total += avg_noise * avg_noise * df;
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
