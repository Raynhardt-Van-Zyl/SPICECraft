#[derive(Debug, Clone, PartialEq)]
pub enum SourceWaveform {
    Sin {
        offset: f64,
        amplitude: f64,
        frequency: f64,
        delay: f64,
        damping: f64,
        phase_deg: f64,
    },
    Pulse {
        initial: f64,
        pulsed: f64,
        delay: f64,
        rise: f64,
        fall: f64,
        width: f64,
        period: f64,
    },
    Pwl {
        points: Vec<(f64, f64)>,
    },
}

impl SourceWaveform {
    pub fn value_at(&self, time: f64) -> f64 {
        match *self {
            Self::Sin {
                offset,
                amplitude,
                frequency,
                delay,
                damping,
                phase_deg,
            } => {
                if time < delay {
                    return offset;
                }

                let elapsed = time - delay;
                let phase_rad = phase_deg.to_radians();
                offset
                    + amplitude
                        * (-damping * elapsed).exp()
                        * (2.0 * std::f64::consts::PI * frequency * elapsed + phase_rad).sin()
            }
            Self::Pulse {
                initial,
                pulsed,
                delay,
                rise,
                fall,
                width,
                period,
            } => {
                if time < delay {
                    return initial;
                }

                let mut elapsed = time - delay;
                if period.is_finite() && period > 0.0 {
                    elapsed %= period;
                }

                if rise > 0.0 && elapsed < rise {
                    return initial + (pulsed - initial) * elapsed / rise;
                }

                let high_until = rise + width;
                if elapsed < high_until {
                    return pulsed;
                }

                let fall_elapsed = elapsed - high_until;
                if fall > 0.0 && fall_elapsed < fall {
                    return pulsed + (initial - pulsed) * fall_elapsed / fall;
                }

                initial
            }
            Self::Pwl { ref points } => {
                if points.is_empty() {
                    return 0.0;
                }
                if time <= points[0].0 {
                    return points[0].1;
                }

                for window in points.windows(2) {
                    let (t0, v0) = window[0];
                    let (t1, v1) = window[1];
                    if time <= t1 {
                        if (t1 - t0).abs() < f64::EPSILON {
                            return v1;
                        }
                        let ratio = (time - t0) / (t1 - t0);
                        return v0 + (v1 - v0) * ratio;
                    }
                }

                points.last().map(|(_, value)| *value).unwrap_or(0.0)
            }
        }
    }

    /// Include the initial cycle, even if it starts at zero. Indexing
    /// cycles avoids drift and non-advancing additions of tiny periods.
    pub(crate) fn pulse_cycles_until(&self, stop_time: f64) -> usize {
        match *self {
            Self::Pulse { delay, .. } if delay > stop_time => 0,
            Self::Pulse { delay, period, .. } if period.is_finite() && period > 0.0 => {
                (((stop_time - delay.max(0.0)) / period) as usize).saturating_add(1)
            }
            Self::Pulse { .. } => 1,
            _ => 0,
        }
    }

    pub fn breakpoints_until(&self, stop_time: f64) -> Vec<f64> {
        match *self {
            Self::Sin { delay, .. } => {
                if delay > 0.0 && delay <= stop_time {
                    vec![delay]
                } else {
                    Vec::new()
                }
            }
            Self::Pulse {
                delay,
                rise,
                fall,
                width,
                period,
                ..
            } => {
                let edges = [
                    delay,
                    delay + rise,
                    delay + rise + width,
                    delay + rise + width + fall,
                ];
                let mut breakpoints = Vec::new();

                for cycle in 0..self.pulse_cycles_until(stop_time) {
                    // Non-periodic pulses use infinity for their period.
                    let offset = if cycle == 0 {
                        0.0
                    } else {
                        cycle as f64 * period
                    };
                    for edge in edges {
                        let time = edge + offset;
                        if time > 0.0 && time <= stop_time {
                            breakpoints.push(time);
                        }
                    }
                }
                breakpoints
            }
            Self::Pwl { ref points } => points
                .iter()
                .filter_map(|(time, _)| {
                    if *time > 0.0 && *time <= stop_time {
                        Some(*time)
                    } else {
                        None
                    }
                })
                .collect(),
        }
    }
}
