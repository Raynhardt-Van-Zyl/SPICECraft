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
        /// Finite (time, value) pairs in nondecreasing time order. At
        /// repeated knots the first value is the left limit and the last
        /// value starts the following segment.
        points: Vec<(f64, f64)>,
    },
}

#[derive(Clone, Copy)]
struct PulseClock {
    delay: f64,
    period: f64,
}

impl PulseClock {
    fn new(delay: f64, period: f64) -> Self {
        let mut clock = Self { delay, period };
        if delay < 0.0 && period.is_finite() && period > 0.0 {
            // Move a pre-zero pulse train to the cycle straddling zero
            // before adding narrow widths. With more cycles than can be
            // indexed, only the phase of the original delay is meaningful.
            let cycle = clock.cycle_at(0.0);
            clock.delay = if cycle == usize::MAX || cycle as f64 >= (1_u64 << 53) as f64 {
                delay % period
            } else {
                delay + cycle as f64 * period
            };
        }
        clock
    }

    fn cycle_at(self, time: f64) -> usize {
        if time <= self.delay || !self.period.is_finite() || self.period <= 0.0 {
            return 0;
        }
        // Division can round across an integer in either direction. Compare
        // actual scheduled times, keeping even a single representable gap.
        let cycle = ((time - self.delay) / self.period) as usize;
        let next = cycle.saturating_add(1);
        if self.delay + cycle as f64 * self.period > time {
            cycle.saturating_sub(1)
        } else if self.delay + next as f64 * self.period <= time {
            next
        } else {
            cycle
        }
    }

    fn cycles_until(self, stop_time: f64) -> usize {
        if stop_time < self.delay {
            return 0;
        }
        self.cycle_at(stop_time).saturating_add(1)
    }

    fn edges(self, cycle: usize, rise: f64, width: f64, fall: f64) -> [f64; 4] {
        // A one-shot pulse uses an infinite period.
        let offset = if cycle == 0 {
            0.0
        } else {
            cycle as f64 * self.period
        };
        let high = self.delay + rise;
        let falling = high + width;
        [self.delay, high, falling, falling + fall].map(|edge| edge + offset)
    }
}

fn interpolate(time: f64, t0: f64, t1: f64, v0: f64, v1: f64) -> f64 {
    if time == t1 {
        return v1;
    }
    let span = t1 - t0;
    let fraction = if span.is_infinite() && t0.is_finite() && t1.is_finite() {
        (time * 0.5 - t0 * 0.5) / (t1 * 0.5 - t0 * 0.5)
    } else {
        (time - t0) / span
    };
    let delta = v1 - v0;
    if delta.is_finite() {
        delta.mul_add(fraction, v0)
    } else {
        v0 * (1.0 - fraction) + v1 * fraction
    }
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
                // Hold the phase-shifted initial value through TD. Both the
                // oscillation and the damping clock start at the delay.
                let elapsed = if time < delay { 0.0 } else { time - delay };
                // Discard complete turns before adding the phase. The fused
                // residual retains fractional turns lost by rounding f * t.
                let turns = frequency * elapsed;
                let fraction =
                    if turns.is_infinite() && frequency.is_finite() && elapsed.is_finite() {
                        // A product of two finite binary64 values this large is integral.
                        0.0
                    } else {
                        turns.fract() + frequency.mul_add(elapsed, -turns).fract()
                    };
                let phase_rad = (phase_deg % 360.0).to_radians();
                offset
                    + amplitude
                        * (-damping * elapsed).exp()
                        * (std::f64::consts::TAU * fraction + phase_rad).sin()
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

                let clock = if time < 0.0 {
                    PulseClock { delay, period }
                } else {
                    PulseClock::new(delay, period)
                };
                let [start, high, falling, end] =
                    clock.edges(clock.cycle_at(time), rise, width, fall);
                if time < high {
                    return interpolate(time, start, high, initial, pulsed);
                }
                if time < falling {
                    return pulsed;
                }
                if time < end {
                    return interpolate(time, falling, end, pulsed, initial);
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

                // A strict partition selects the first value at a repeated
                // knot, and the last value just after it. This lookup runs for
                // every trial step, including each Newton iteration.
                let right = points.partition_point(|&(t, _)| t < time);
                let Some(&(t1, v1)) = points.get(right) else {
                    return points[points.len() - 1].1;
                };
                if right == 0 || time == t1 {
                    return v1;
                }
                let (t0, v0) = points[right - 1];
                // Evaluate from the nearer endpoint. Otherwise a fraction
                // rounded to one can erase a short remaining interval.
                if time - t0 <= t1 - time {
                    interpolate(time, t0, t1, v0, v1)
                } else {
                    interpolate(time, t1, t0, v1, v0)
                }
            }
        }
    }

    /// Include the initial cycle, even if it starts at zero. Indexing
    /// cycles avoids drift and non-advancing additions of tiny periods.
    pub(crate) fn pulse_cycles_until(&self, stop_time: f64) -> usize {
        match *self {
            Self::Pulse { delay, period, .. } => {
                PulseClock::new(delay, period).cycles_until(stop_time)
            }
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
                let clock = PulseClock::new(delay, period);
                let mut breakpoints = Vec::new();

                for cycle in 0..clock.cycles_until(stop_time) {
                    for time in clock.edges(cycle, rise, width, fall) {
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
