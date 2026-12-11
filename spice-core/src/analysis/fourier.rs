use crate::analysis::TransientResult;
use num_complex::Complex64;
use std::f64::consts::PI;

#[derive(Debug, Clone)]
pub struct FourierAnalysis {
    pub fundamental_frequency: f64,
    pub num_harmonics: usize,
    pub window_type: WindowType,
    pub signal_name: String,
}

#[derive(Debug, Clone, Copy)]
pub enum WindowType {
    None,
    Hanning,
    Hamming,
    Blackman,
}

impl Default for FourierAnalysis {
    fn default() -> Self {
        Self {
            fundamental_frequency: 60.0,
            num_harmonics: 10,
            window_type: WindowType::Hanning,
            signal_name: String::from("V(out)"),
        }
    }
}

impl FourierAnalysis {
    pub fn new(fundamental_frequency: f64) -> Self {
        Self {
            fundamental_frequency,
            num_harmonics: 10,
            window_type: WindowType::Hanning,
            signal_name: String::from("V(out)"),
        }
    }

    pub fn num_harmonics(mut self, n: usize) -> Self {
        self.num_harmonics = n;
        self
    }

    pub fn window_type(mut self, w: WindowType) -> Self {
        self.window_type = w;
        self
    }

    pub fn signal_name(mut self, name: &str) -> Self {
        self.signal_name = name.to_string();
        self
    }

    pub fn run(&self, transient: &TransientResult, node_idx: usize) -> FourierResult {
        let signal: Vec<f64> = transient.voltages.iter().map(|v| v[node_idx]).collect();

        self.compute_fourier(&transient.time_points, &signal)
    }

    pub fn run_with_signal(&self, time_points: &[f64], signal: &[f64]) -> FourierResult {
        self.compute_fourier(time_points, signal)
    }

    fn compute_fourier(&self, time_points: &[f64], signal: &[f64]) -> FourierResult {
        if time_points.len() != signal.len() || time_points.is_empty() {
            return FourierResult::default();
        }

        let n = signal.len();
        let dt = if time_points.len() > 1 {
            (time_points.last().unwrap() - time_points.first().unwrap()) / (n as f64 - 1.0)
        } else {
            return FourierResult::default();
        };

        let mut windowed_signal = signal.to_vec();
        self.apply_window(&mut windowed_signal);

        let mut complex_signal: Vec<Complex64> = windowed_signal
            .iter()
            .map(|&s| Complex64::new(s, 0.0))
            .collect();

        self.fft(&mut complex_signal);

        let sample_rate = 1.0 / dt;
        let freq_resolution = sample_rate / n as f64;

        let mut harmonics = Vec::new();
        let mut total_rms = 0.0;
        let dc_component = complex_signal[0].norm() / n as f64;

        for k in 1..=self.num_harmonics.min(n / 2) {
            let harmonic_freq = k as f64 * self.fundamental_frequency;
            let bin_idx = (harmonic_freq / freq_resolution).round() as usize;

            if bin_idx < n / 2 {
                let amplitude = 2.0 * complex_signal[bin_idx].norm() / n as f64;
                let phase = complex_signal[bin_idx].arg();

                total_rms += amplitude * amplitude;

                harmonics.push(Harmonic {
                    harmonic: k,
                    frequency: harmonic_freq,
                    amplitude,
                    phase_degrees: phase * 180.0 / PI,
                });
            }
        }

        let fundamental_rms =
            harmonics.first().map(|h| h.amplitude).unwrap_or(0.0) / std::f64::consts::SQRT_2;
        let total_rms = total_rms.sqrt();
        let thd = if fundamental_rms > 0.0 {
            ((total_rms * total_rms - fundamental_rms * fundamental_rms) / fundamental_rms.powi(2))
                .sqrt()
        } else {
            0.0
        };

        FourierResult {
            fundamental_frequency: self.fundamental_frequency,
            dc_component,
            harmonics,
            thd,
            thd_percent: thd * 100.0,
            total_rms,
            signal_rms: (signal.iter().map(|&s| s * s).sum::<f64>() / n as f64).sqrt(),
        }
    }

    fn apply_window(&self, signal: &mut [f64]) {
        let n = signal.len();
        match self.window_type {
            WindowType::None => {}
            WindowType::Hanning => {
                for i in 0..n {
                    let w = 0.5 * (1.0 - (2.0 * PI * i as f64 / (n - 1) as f64).cos());
                    signal[i] *= w;
                }
            }
            WindowType::Hamming => {
                for i in 0..n {
                    let w = 0.54 - 0.46 * (2.0 * PI * i as f64 / (n - 1) as f64).cos();
                    signal[i] *= w;
                }
            }
            WindowType::Blackman => {
                for i in 0..n {
                    let w = 0.42 - 0.5 * (2.0 * PI * i as f64 / (n - 1) as f64).cos()
                        + 0.08 * (4.0 * PI * i as f64 / (n - 1) as f64).cos();
                    signal[i] *= w;
                }
            }
        }
    }

    fn fft(&self, signal: &mut [Complex64]) {
        let n = signal.len();
        if n <= 1 {
            return;
        }

        let mut j = 0;
        for i in 0..n {
            if i < j {
                signal.swap(i, j);
            }
            let mut m = n / 2;
            while m > 0 && m <= j {
                j -= m;
                m /= 2;
            }
            j += m;
        }

        let mut len = 2;
        while len <= n {
            let half_len = len / 2;
            let angle = -2.0 * PI / len as f64;

            for i in (0..n).step_by(len) {
                for k in 0..half_len {
                    let w = Complex64::from_polar(1.0, angle * k as f64);
                    let even_idx = i + k;
                    let odd_idx = i + k + half_len;
                    let t = w * signal[odd_idx];
                    signal[odd_idx] = signal[even_idx] - t;
                    signal[even_idx] = signal[even_idx] + t;
                }
            }
            len *= 2;
        }
    }
}

#[derive(Debug, Clone)]
pub struct Harmonic {
    pub harmonic: usize,
    pub frequency: f64,
    pub amplitude: f64,
    pub phase_degrees: f64,
}

#[derive(Debug, Clone)]
pub struct FourierResult {
    pub fundamental_frequency: f64,
    pub dc_component: f64,
    pub harmonics: Vec<Harmonic>,
    pub thd: f64,
    pub thd_percent: f64,
    pub total_rms: f64,
    pub signal_rms: f64,
}

impl Default for FourierResult {
    fn default() -> Self {
        Self {
            fundamental_frequency: 60.0,
            dc_component: 0.0,
            harmonics: Vec::new(),
            thd: 0.0,
            thd_percent: 0.0,
            total_rms: 0.0,
            signal_rms: 0.0,
        }
    }
}

impl FourierResult {
    pub fn print_summary(&self) {
        println!("Fourier Analysis Results");
        println!("========================");
        println!("Fundamental Frequency: {} Hz", self.fundamental_frequency);
        println!("DC Component: {}", self.dc_component);
        println!("Total RMS: {}", self.total_rms);
        println!("Signal RMS: {}", self.signal_rms);
        println!("\nHarmonics:");
        println!("Harmonic  Frequency (Hz)  Amplitude      Phase (deg)");
        println!("--------------------------------------------------------");
        for h in &self.harmonics {
            println!(
                "{:8}  {:15.6}  {:13.6}  {:10.4}",
                h.harmonic, h.frequency, h.amplitude, h.phase_degrees
            );
        }
        println!("\nTHD: {}%", self.thd_percent);
    }
}

pub fn compute_thd(harmonics: &[Harmonic], fundamental_amplitude: f64) -> f64 {
    if fundamental_amplitude <= 0.0 {
        return 0.0;
    }

    let sum_squares: f64 = harmonics.iter().skip(1).map(|h| h.amplitude.powi(2)).sum();

    (sum_squares.sqrt() / fundamental_amplitude) * 100.0
}

pub fn parse_fourier_directive(line: &str) -> Option<(String, f64, usize)> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 3 {
        return None;
    }

    let signal_name = parts[1].to_string();
    let fundamental_freq: f64 = parts[2].parse().ok()?;
    let num_harmonics = if parts.len() > 3 {
        parts[3].parse().ok()?
    } else {
        10
    };

    Some((signal_name, fundamental_freq, num_harmonics))
}

#[allow(non_snake_case)]
pub fn parse_fourierDirective(line: &str) -> Option<(String, f64, usize)> {
    parse_fourier_directive(line)
}
