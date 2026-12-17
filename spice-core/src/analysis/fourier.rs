use crate::{analysis::TransientResult, Result, SpicError};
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

    /// Compatibility API. Use `try_run` to distinguish invalid input from an empty result.
    pub fn run(&self, transient: &TransientResult, node_idx: usize) -> FourierResult {
        self.try_run(transient, node_idx).unwrap_or_default()
    }

    /// The column index is zero-based in the transient voltage vector (ground omitted).
    pub fn try_run(&self, transient: &TransientResult, node_idx: usize) -> Result<FourierResult> {
        let signal = transient
            .voltages
            .iter()
            .map(|v| {
                v.get(node_idx).copied().ok_or_else(|| {
                    SpicError::Analysis(format!("Fourier voltage column {node_idx} is missing"))
                })
            })
            .collect::<Result<Vec<_>>>()?;
        self.try_run_with_signal(&transient.time_points, &signal)
    }

    /// Compatibility API. Use `try_run_with_signal` for diagnostics.
    pub fn run_with_signal(&self, time_points: &[f64], signal: &[f64]) -> FourierResult {
        self.try_run_with_signal(time_points, signal)
            .unwrap_or_default()
    }

    /// Analyse the latest complete cycles of a finite, strictly timed signal.
    /// Adaptive samples are linearly interpolated onto a uniform grid. Only
    /// harmonics strictly below its Nyquist frequency are reported. An
    /// untapered window is used if tapering would mix adjacent harmonic bins.
    pub fn try_run_with_signal(
        &self,
        time_points: &[f64],
        signal: &[f64],
    ) -> Result<FourierResult> {
        if signal.len() != time_points.len() || signal.len() < 3 {
            return Err(SpicError::Analysis(
                "Fourier analysis requires at least three matching times and samples".into(),
            ));
        }
        if !self.fundamental_frequency.is_finite()
            || self.fundamental_frequency <= 0.0
            || self.num_harmonics == 0
        {
            return Err(SpicError::Analysis(
                "Fourier analysis requires a finite positive frequency and at least one harmonic"
                    .into(),
            ));
        }
        if time_points.iter().chain(signal).any(|x| !x.is_finite())
            || time_points.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(SpicError::Analysis(
                "Fourier samples must be finite and times strictly increasing".into(),
            ));
        }
        let (mut samples, cycles) = self.uniform_cycles(time_points, signal)?;
        let n = samples.len();
        // Only strictly sub-Nyquist frequencies have distinct positive and negative bins.
        let count = self.num_harmonics.min((n - 1) / 2 / cycles);
        if count == 0 {
            return Err(SpicError::Analysis(
                "Fourier fundamental must be below the Nyquist frequency".into(),
            ));
        }

        // Normalize before transforming, so summing and squaring large finite
        // voltages doesn't overflow when their mean and RMS are representable.
        let peak = samples.iter().fold(0.0_f64, |max, x| max.max(x.abs()));
        if peak != 0.0 {
            for value in &mut samples {
                *value /= peak;
            }
        }
        let mean = samples.iter().sum::<f64>() / n as f64;
        let signal_rms = (samples.iter().map(|x| x * x).sum::<f64>() / n as f64).sqrt() * peak;
        let mut bins = Vec::with_capacity(n);
        let mut gain = 0.0;
        // A periodic taper spreads every line by one or two bins. When
        // harmonics or their negative-frequency images would overlap, use
        // the untapered complete cycles instead of creating spurious THD.
        let separation = cycles.min(n - 2 * (cycles * count));
        for (i, value) in samples.into_iter().enumerate() {
            let angle = 2.0 * PI * i as f64 / n as f64;
            let weight = match self.window_type {
                WindowType::Hanning if separation > 1 => 0.5 - 0.5 * angle.cos(),
                WindowType::Hamming if separation > 1 => 0.54 - 0.46 * angle.cos(),
                WindowType::Blackman if separation > 2 => {
                    0.42 - 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos()
                }
                _ => 1.0,
            };
            gain += weight;
            bins.push(Complex64::new((value - mean) * weight, 0.0));
        }
        fft(&mut bins);
        let mut harmonics = Vec::with_capacity(count);
        let mut total_rms = 0.0_f64;
        for harmonic in 1..=count {
            let bin = bins[harmonic * cycles];
            let amplitude = (2.0 * bin.norm() / gain) * peak;
            total_rms = total_rms.hypot(amplitude / std::f64::consts::SQRT_2);
            harmonics.push(Harmonic {
                harmonic,
                frequency: harmonic as f64 * self.fundamental_frequency,
                amplitude,
                phase_degrees: bin.arg().to_degrees(),
            });
        }
        let thd_percent = compute_thd(&harmonics, harmonics[0].amplitude);
        if !total_rms.is_finite()
            || !thd_percent.is_finite()
            || !signal_rms.is_finite()
            || !(count as f64 * self.fundamental_frequency).is_finite()
        {
            return Err(SpicError::Analysis(
                "Fourier result exceeds the finite range".into(),
            ));
        }
        Ok(FourierResult {
            fundamental_frequency: self.fundamental_frequency,
            dc_component: mean * peak,
            harmonics,
            thd: thd_percent / 100.0,
            thd_percent,
            total_rms,
            signal_rms,
        })
    }

    /// Use the latest whole periods to avoid rounding the requested frequency
    /// to a nearby bin. Uniform, coherent records often omit the final endpoint.
    /// Transient traces include it, so interpolate onto a half-open grid.
    fn uniform_cycles(&self, times: &[f64], signal: &[f64]) -> Result<(Vec<f64>, usize)> {
        let n = signal.len();
        let first = times[0];
        let last = times[n - 1];
        let span = last - first;
        let periods = span * self.fundamental_frequency;
        if !span.is_finite() || !periods.is_finite() {
            return Err(SpicError::Analysis(
                "Fourier time or frequency range is too large".into(),
            ));
        }
        let tolerance = 32.0 * f64::EPSILON;
        let uniform = times.iter().enumerate().all(|(i, &t)| {
            let fraction = i as f64 / (n - 1) as f64;
            ((t - first) - span * fraction).abs() <= tolerance * span
        });
        if uniform {
            let open_periods = periods * (n as f64 / (n - 1) as f64);
            if open_periods.is_finite()
                && open_periods >= 0.5
                && (open_periods - open_periods.round()).abs() <= tolerance * open_periods
            {
                return Ok((signal.to_vec(), open_periods.round() as usize));
            }
        }
        let exact_cycles = (periods - periods.round()).abs() <= tolerance * periods;
        let cycles = if exact_cycles {
            periods.round()
        } else {
            periods.floor()
        } as usize;
        if cycles == 0 {
            return Err(SpicError::Analysis(
                "Fourier analysis requires at least one complete fundamental cycle".into(),
            ));
        }
        if uniform && exact_cycles {
            return Ok((signal[..n - 1].to_vec(), cycles));
        }
        let start = if exact_cycles {
            first
        } else {
            last - cycles as f64 / self.fundamental_frequency
        };
        let mut j = times.partition_point(|&t| t <= start).saturating_sub(1);
        let intervals = n - 1 - j;
        if intervals < 3 || start < first {
            return Err(SpicError::Analysis(
                "Fourier analysis lacks samples in the selected cycles".into(),
            ));
        }
        let mut samples = Vec::with_capacity(intervals);
        for i in 0..intervals {
            let t = start + (last - start) * (i as f64 / intervals as f64);
            while j + 1 < n - 1 && times[j + 1] < t {
                j += 1;
            }
            let fraction = (t - times[j]) / (times[j + 1] - times[j]);
            samples.push(signal[j] * (1.0 - fraction) + signal[j + 1] * fraction);
        }
        Ok((samples, cycles))
    }
}

// Bluestein's identity 2jk = j² + k² - (j-k)² rewrites the arbitrary-length
// DFT as a convolution. Zero padding applies only to that convolution, so
// harmonic bin spacing and the original samples are preserved.
fn fft(signal: &mut [Complex64]) {
    let n = signal.len();
    if n.is_power_of_two() {
        radix2_fft(signal);
        return;
    }
    let padded = (2 * n - 1).next_power_of_two();
    let mut x = vec![Complex64::default(); padded];
    let mut kernel = vec![Complex64::default(); padded];
    let chirp = |i: usize| {
        let phase = (i as u128 * i as u128) % (2 * n as u128);
        Complex64::from_polar(1.0, PI * phase as f64 / n as f64)
    };
    for (i, &value) in signal.iter().enumerate() {
        kernel[i] = chirp(i);
        if i > 0 {
            kernel[padded - i] = kernel[i];
        }
        x[i] = value * kernel[i].conj();
    }
    radix2_fft(&mut x);
    radix2_fft(&mut kernel);
    for (value, factor) in x.iter_mut().zip(kernel) {
        *value = (*value * factor).conj();
    }
    radix2_fft(&mut x);
    for (i, value) in signal.iter_mut().enumerate() {
        *value = (x[i] * chirp(i)).conj() / padded as f64;
    }
}

fn radix2_fft(signal: &mut [Complex64]) {
    let n = signal.len();
    debug_assert!(n.is_power_of_two());
    if n == 1 {
        return;
    }
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - n.trailing_zeros());
        if i < j {
            signal.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * PI / len as f64;
        for chunk in signal.chunks_exact_mut(len) {
            let (left, right) = chunk.split_at_mut(len / 2);
            for (k, (a, b)) in left.iter_mut().zip(right).enumerate() {
                let t = Complex64::from_polar(1.0, angle * k as f64) * *b;
                *b = *a - t;
                *a += t;
            }
        }
        len *= 2;
    }
}

#[derive(Debug, Clone)]
pub struct Harmonic {
    pub harmonic: usize,
    pub frequency: f64,
    /// Peak amplitude.
    pub amplitude: f64,
    /// Cosine phase relative to the start of the selected cycles.
    pub phase_degrees: f64,
}

#[derive(Debug, Clone)]
pub struct FourierResult {
    pub fundamental_frequency: f64,
    pub dc_component: f64,
    pub harmonics: Vec<Harmonic>,
    pub thd: f64,
    pub thd_percent: f64,
    /// RMS of the reported AC harmonics, excluding DC.
    pub total_rms: f64,
    /// RMS of the unwindowed uniform record, including DC.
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

/// Total harmonic distortion as a percentage of the fundamental peak amplitude.
pub fn compute_thd(harmonics: &[Harmonic], fundamental_amplitude: f64) -> f64 {
    if fundamental_amplitude <= 0.0 {
        return 0.0;
    }

    harmonics
        .iter()
        .filter(|h| h.harmonic > 1)
        .fold(0.0_f64, |magnitude, h| {
            magnitude.hypot(h.amplitude / fundamental_amplitude)
        })
        * 100.0
}

/// Parse a single voltage report, accepting standard frequency-first SPICE
/// syntax and the legacy SPICECraft signal-first form with optional count.
pub fn parse_fourier_directive(line: &str) -> Option<(String, f64, usize)> {
    use crate::{analysis::measure::voltage_probe, decimal::literal_value};
    let words = crate::parser::NetlistParser::split_line_before_comment(line);
    let [keyword, first, rest @ ..] = words.as_slice() else {
        return None;
    };
    if !keyword.eq_ignore_ascii_case(".FOUR") {
        return None;
    }
    if let Some(frequency) = literal_value(first) {
        let text = rest.join(" ");
        let (signal, extra) = voltage_probe(&text).ok()?;
        return (frequency > 0.0 && extra.is_empty()).then_some((signal, frequency, 10));
    }

    let (frequency, count) = match rest {
        [freq] => (literal_value(freq)?, 10),
        [freq, count] => (literal_value(freq)?, count.parse::<usize>().ok()?),
        _ => return None,
    };
    let (signal, extra) = voltage_probe(first).ok()?;
    (frequency > 0.0 && count > 0 && extra.is_empty()).then_some((signal, frequency, count))
}

#[allow(non_snake_case)]
pub fn parse_fourierDirective(line: &str) -> Option<(String, f64, usize)> {
    parse_fourier_directive(line)
}
