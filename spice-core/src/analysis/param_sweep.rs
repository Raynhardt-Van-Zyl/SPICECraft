use super::{
    dc::{solve_dc_node_voltages, solve_dc_sample, DCAnalysis},
    measure::BranchTraces,
    SweepExecutor,
};
use crate::{
    circuit::{elements::uses_nonlinear_bias, validate_temperature, Circuit},
    netlist::{assemble_document, NetlistDocument, ParameterStep, PreparedNetlist},
    solver::{mna::require_no_live_references, MNAMatrix},
    Result, SpicError,
};
use nalgebra::DVector;
use std::collections::HashMap;
#[cfg(test)]
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

// Attribute worker setup to the calling test even when other pools are active.
#[cfg(test)]
thread_local! {
    static TEMPERATURE_ASSEMBLIES: Arc<AtomicUsize> = Arc::default();
}

#[cfg(test)]
pub(crate) fn take_temperature_assemblies() -> usize {
    TEMPERATURE_ASSEMBLIES.with(|count| count.swap(0, Ordering::Relaxed))
}

#[derive(Debug, Clone)]
pub enum StepType {
    Source { name: String },
    Param { name: String },
    Temp,
}

#[derive(Debug, Clone)]
pub struct StepConfig {
    pub step_type: StepType,
    pub start: f64,
    pub end: f64,
    pub points: usize,
}

impl StepConfig {
    pub fn new_source(name: &str, start: f64, end: f64, points: usize) -> Self {
        Self {
            step_type: StepType::Source {
                name: name.to_string(),
            },
            start,
            end,
            points,
        }
    }

    pub fn new_param(name: &str, start: f64, end: f64, points: usize) -> Self {
        Self {
            step_type: StepType::Param {
                name: name.to_string(),
            },
            start,
            end,
            points,
        }
    }

    pub fn new_temp(start: f64, end: f64, points: usize) -> Self {
        Self {
            step_type: StepType::Temp,
            start,
            end,
            points,
        }
    }

    pub fn step_values(&self) -> Vec<f64> {
        if self.points == 0 {
            return vec![self.start];
        }
        if self.points == 1 {
            return vec![self.start];
        }
        let step = (self.end - self.start) / (self.points - 1) as f64;
        (0..self.points)
            .map(|i| self.start + step * i as f64)
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct StepResult {
    pub step_values: Vec<f64>,
    pub step_type: StepType,
    pub node_voltages: Vec<DVector<f64>>,
    pub measurements: HashMap<String, f64>,
}

pub(crate) enum TemperatureGrid<'a> {
    Fixed { start: f64, end: f64, points: usize },
    Values(&'a [f64]),
}

pub struct ParamSweepAnalysis {
    pub inner: crate::solver::NewtonRaphson,
}

impl Default for ParamSweepAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl ParamSweepAnalysis {
    pub fn new() -> Self {
        Self {
            inner: DCAnalysis::new().newton,
        }
    }

    pub fn sweep_source(
        &self,
        circuit: &mut Circuit,
        source_name: &str,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<StepResult> {
        // A StepType::Source always denotes an independent drive, even
        // though a general .DC sweep also accepts resistors and TEMP.
        super::dc::DCSweepAnalysis::find_source_index(circuit, source_name)?;
        let result = super::dc::DCSweepAnalysis { newton: self.inner }.sweep_1d(
            circuit,
            source_name,
            start,
            end,
            points,
        )?;
        Ok(StepResult {
            step_values: result.source_values,
            step_type: StepType::Source {
                name: result.source_name,
            },
            node_voltages: result.node_voltages,
            measurements: HashMap::new(),
        })
    }

    /// A materialized circuit lacks the expressions needed for parameter sweeps.
    /// Use [Self::sweep_prepared] with a prepared netlist.
    pub fn sweep_param(
        &self,
        circuit: &mut Circuit,
        _param_name: &str,
        _start: f64,
        _end: f64,
        _points: usize,
        _params: &mut HashMap<String, f64>,
    ) -> Result<StepResult> {
        require_no_live_references(circuit, "parameter sweep")?;
        Err(SpicError::Analysis(
            "parameter sweep requires a prepared netlist".into(),
        ))
    }

    /// Runs serial DC trials at evenly spaced points between the supplied bounds.
    pub fn sweep_prepared(
        &self,
        prepared: &PreparedNetlist,
        param_name: &str,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<StepResult> {
        self.sweep_prepared_with_executor(
            prepared,
            param_name,
            start,
            end,
            points,
            &SweepExecutor::default(),
        )
    }

    /// Runs evenly spaced parameter trials with the supplied executor.
    /// Each trial assembles its own circuit from the same prepared netlist.
    /// Results and the first error follow the requested sweep order.
    pub fn sweep_prepared_with_executor(
        &self,
        prepared: &PreparedNetlist,
        param_name: &str,
        start: f64,
        end: f64,
        points: usize,
        executor: &SweepExecutor,
    ) -> Result<StepResult> {
        prepared.validate_target(param_name)?;
        let values = fixed_sweep_grid(start, end, points)?;
        let mut currents = BranchTraces::default();
        self.solve_parameter_trials(prepared, param_name, values, executor, &mut currents)
    }

    /// Runs serial DC trials over a signed increment range or an explicit LIST,
    /// preserving the order and repetitions of list entries.
    pub fn sweep_step(
        &self,
        prepared: &PreparedNetlist,
        step: &ParameterStep,
    ) -> Result<StepResult> {
        self.sweep_step_with_executor(prepared, step, &SweepExecutor::default())
    }

    /// Runs a signed increment range or explicit LIST with the supplied
    /// executor. Repeated samples are retained. The first failing trial in
    /// the requested order determines the error.
    pub fn sweep_step_with_executor(
        &self,
        prepared: &PreparedNetlist,
        step: &ParameterStep,
        executor: &SweepExecutor,
    ) -> Result<StepResult> {
        self.sweep_step_recording(prepared, step, executor, &mut BranchTraces::default())
    }

    /// Record the branch currents of every trial in the requested order.
    pub(crate) fn sweep_step_recording(
        &self,
        prepared: &PreparedNetlist,
        step: &ParameterStep,
        executor: &SweepExecutor,
        currents: &mut BranchTraces,
    ) -> Result<StepResult> {
        prepared.validate_target(&step.name)?;
        let values = step.sample_values()?;
        self.solve_parameter_trials(prepared, &step.name, values, executor, currents)
    }

    fn solve_parameter_trials(
        &self,
        prepared: &PreparedNetlist,
        param_name: &str,
        step_values: Vec<f64>,
        executor: &SweepExecutor,
        currents: &mut BranchTraces,
    ) -> Result<StepResult> {
        let count = step_values.len();
        let assemble = |value| prepared.assemble_trial(param_name, value);
        let mut node_voltages = sweep_buffer(count)?;
        if currents.is_empty() {
            executor.fill_trials(&step_values, &mut node_voltages, |value| {
                self.solve_trial(&assemble(value)?.circuit)
            })?;
        } else {
            let mut trials = sweep_buffer(count)?;
            executor.fill_trials(&step_values, &mut trials, |value| {
                self.solve_trial_with_currents(&assemble(value)?.circuit)
            })?;
            record_trials(trials, &mut node_voltages, currents)?;
        }
        Ok(StepResult {
            step_values,
            step_type: StepType::Param {
                name: param_name.to_string(),
            },
            node_voltages,
            measurements: HashMap::new(),
        })
    }

    fn solve_trial(&self, circuit: &Circuit) -> Result<DVector<f64>> {
        if circuit
            .elements()
            .iter()
            .any(|element| uses_nonlinear_bias(element.as_ref()))
        {
            // Each trial needs its own bias, independent of sweep order.
            DCAnalysis { newton: self.inner }.run(circuit)
        } else {
            // One DC stamp suffices for linear circuits and custom probes.
            solve_dc_node_voltages(circuit)
        }
    }

    /// The same solve as [`Self::solve_trial`] with its branch currents.
    fn solve_trial_with_currents(&self, circuit: &Circuit) -> Result<TrialSample> {
        let mut elements = circuit.elements().iter();
        if !elements.any(|element| uses_nonlinear_bias(element.as_ref())) {
            return solve_dc_sample(circuit);
        }
        let mut currents = HashMap::new();
        let analysis = DCAnalysis { newton: self.inner };
        let voltages = analysis.run_recording(circuit, |state| {
            currents.clone_from(&state.branch_currents);
            Ok(())
        })?;
        Ok((voltages, currents))
    }

    /// DC operating points over a temperature grid in degrees Celsius.
    /// Diodes and BJTs use temperature-scaled junctions. Basic MOSFETs
    /// scale the channel mobility, surface potential and threshold.
    pub fn sweep_temp(
        &self,
        circuit: &mut Circuit,
        start: f64,
        end: f64,
        points: usize,
    ) -> Result<StepResult> {
        self.sweep_temperature_grid(
            circuit,
            TemperatureGrid::Fixed { start, end, points },
            None,
            &mut BranchTraces::default(),
        )
    }

    /// Solve DC operating points at the given temperatures in degrees Celsius.
    /// The list must contain 1 to 1,000,000 finite values above absolute zero.
    /// Each entry produces a sample in input order, including repetitions.
    /// Ambient and individual device temperatures are restored on return.
    pub fn sweep_temperatures(
        &self,
        circuit: &mut Circuit,
        temperatures_c: &[f64],
    ) -> Result<StepResult> {
        self.sweep_temperature_grid(
            circuit,
            TemperatureGrid::Values(temperatures_c),
            None,
            &mut BranchTraces::default(),
        )
    }

    pub(crate) fn sweep_temperature_grid(
        &self,
        circuit: &mut Circuit,
        grid: TemperatureGrid<'_>,
        parallel: Option<(&NetlistDocument, &SweepExecutor)>,
        currents: &mut BranchTraces,
    ) -> Result<StepResult> {
        // Validate the live circuit and the entire grid before any trial.
        let step_values = match grid {
            TemperatureGrid::Fixed { start, end, points } => {
                validate_temperature_sweep(circuit, points)?;
                validate_temperature(start)?;
                validate_temperature(end)?;
                fixed_sweep_grid(start, end, points)?
            }
            TemperatureGrid::Values(values) => {
                validate_temperature_sweep(circuit, values.len())?;
                for &temperature in values {
                    validate_temperature(temperature)?;
                }
                let mut step_values = sweep_buffer(values.len())?;
                step_values.extend_from_slice(values);
                step_values
            }
        };
        let count = step_values.len();
        let mut node_voltages = sweep_buffer(count)?;
        let Some((document, executor)) = parallel.filter(|_| count > 1) else {
            if currents.is_empty() {
                return self.solve_temperature_trials(circuit, step_values);
            }
            let mut trial = circuit.temperature_change()?;
            for &temperature in &step_values {
                let circuit = trial.apply(temperature)?;
                let (voltages, sample) = self.solve_trial_with_currents(circuit)?;
                currents.record(&sample)?;
                node_voltages.push(voltages);
            }
            return Ok(StepResult::temperatures(step_values, node_voltages));
        };

        #[cfg(test)]
        let assemblies = TEMPERATURE_ASSEMBLIES.with(Arc::clone);
        let assemble = || {
            let local = assemble_document(document)?.circuit;
            #[cfg(test)]
            assemblies.fetch_add(1, Ordering::Relaxed);
            Ok(local)
        };
        // A job owns one non-Send circuit. Restore its temperatures
        // after each point and start the next bias from scratch.
        if currents.is_empty() {
            node_voltages.resize_with(count, DVector::default);
            executor.fill_indexed_trials(&mut node_voltages, assemble, |local, i| {
                let mut trial = local.temperature_change()?;
                self.solve_trial(trial.apply(step_values[i])?)
            })?;
        } else {
            let mut trials = sweep_buffer(count)?;
            trials.resize_with(count, TrialSample::default);
            executor.fill_indexed_trials(&mut trials, assemble, |local, i| {
                let mut trial = local.temperature_change()?;
                self.solve_trial_with_currents(trial.apply(step_values[i])?)
            })?;
            record_trials(trials, &mut node_voltages, currents)?;
        }
        Ok(StepResult::temperatures(step_values, node_voltages))
    }

    pub(super) fn solve_temperature_trials(
        &self,
        circuit: &mut Circuit,
        step_values: Vec<f64>,
    ) -> Result<StepResult> {
        let mut node_voltages = sweep_buffer(step_values.len())?;
        let mut trial = circuit.temperature_change()?;
        for &temperature in &step_values {
            let circuit = trial.apply(temperature)?;
            node_voltages.push(self.solve_trial(circuit)?);
        }

        Ok(StepResult::temperatures(step_values, node_voltages))
    }
}

/// Node voltages and branch currents of one operating point.
type TrialSample = (DVector<f64>, HashMap<String, f64>);

fn record_trials(
    trials: Vec<TrialSample>,
    node_voltages: &mut Vec<DVector<f64>>,
    currents: &mut BranchTraces,
) -> Result<()> {
    for (voltages, sample) in trials {
        currents.record(&sample)?;
        node_voltages.push(voltages);
    }
    Ok(())
}

fn validate_temperature_sweep(circuit: &Circuit, points: usize) -> Result<()> {
    MNAMatrix::validate_dc_references(circuit)?;
    if !(1..=1_000_000).contains(&points) {
        return Err(SpicError::Analysis(
            "temperature sweep requires 1 to 1000000 samples".into(),
        ));
    }
    Ok(())
}

pub(super) fn fixed_sweep_grid(start: f64, end: f64, points: usize) -> Result<Vec<f64>> {
    if !start.is_finite() || !end.is_finite() {
        return Err(SpicError::Analysis(
            "parameter sweep bounds must be finite".into(),
        ));
    }
    let count = points.max(1);
    let mut values = sweep_buffer(count)?;
    values.push(start);
    if count > 1 {
        let span = end - start;
        for index in 1..count - 1 {
            let fraction = index as f64 / (count - 1) as f64;
            let value = if span.is_finite() {
                span.mul_add(fraction, start)
            } else {
                start * (1.0 - fraction) + end * fraction
            };
            push_grid_value(&mut values, value, start, end)?;
        }
        push_grid_value(&mut values, end, start, end)?;
    }
    Ok(values)
}

const MAX_EXACT_GRID_INDEX: u64 = 1 << f64::MANTISSA_DIGITS;

fn grid_size_error() -> SpicError {
    SpicError::Analysis("parameter sweep grid has too many representable points".into())
}

pub(super) fn sweep_buffer<T>(count: usize) -> Result<Vec<T>> {
    if count.saturating_sub(1) as u128 > u128::from(MAX_EXACT_GRID_INDEX) {
        return Err(grid_size_error());
    }
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(count)
        .map_err(|_| SpicError::Analysis("cannot allocate parameter sweep samples".into()))?;
    Ok(buffer)
}

fn push_grid_value(values: &mut Vec<f64>, value: f64, start: f64, stop: f64) -> Result<()> {
    let previous = *values
        .last()
        .expect("sweep grid starts with its first value");
    if !value.is_finite()
        || (start < stop && (value <= previous || value > stop))
        || (start > stop && (value >= previous || value < stop))
    {
        return Err(SpicError::Analysis(
            "parameter sweep grid cannot advance within its bounds".into(),
        ));
    }
    values.push(value);
    Ok(())
}

impl StepResult {
    fn temperatures(step_values: Vec<f64>, node_voltages: Vec<DVector<f64>>) -> Self {
        Self {
            step_values,
            step_type: StepType::Temp,
            node_voltages,
            measurements: HashMap::new(),
        }
    }

    pub fn num_points(&self) -> usize {
        self.step_values.len()
    }

    pub fn node_voltage_at(&self, point_idx: usize, node_idx: usize) -> Option<f64> {
        self.node_voltages
            .get(point_idx)
            .and_then(|v| v.get(node_idx).copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newton_limits_apply_only_to_nonlinear_trials() {
        let linear = crate::parser::parse_netlist("V1 x 0 1\nR1 x 0 1k\n").unwrap();
        let diode =
            crate::parser::parse_netlist("I1 0 x 1m\nD1 x 0 DM\n.MODEL DM D(IS=1e-14 N=1)\n")
                .unwrap();
        let mut sweep = ParamSweepAnalysis::new();
        let bias = sweep.solve_trial(&diode).unwrap();
        let expected = crate::circuit::elements::VT * (1e-3_f64 / 1e-14).ln_1p();
        assert!((bias[0] - expected).abs() < 2e-6);

        sweep.inner.max_iterations = 1;
        assert!(matches!(
            sweep.solve_trial(&diode),
            Err(SpicError::ConvergenceFailed { iterations: 1 })
        ));
        assert_eq!(sweep.solve_trial(&linear).unwrap().as_slice(), &[1.0]);
    }

    #[test]
    fn test_step_config_source() {
        let config = StepConfig::new_source("V1", 0.0, 10.0, 11);
        let values = config.step_values();
        assert_eq!(values.len(), 11);
        assert!((values[0] - 0.0).abs() < 1e-9);
        assert!((values[10] - 10.0).abs() < 1e-9);
    }

    #[test]
    fn test_step_config_param() {
        let config = StepConfig::new_param("R1", 1e3, 10e3, 10);
        let values = config.step_values();
        assert_eq!(values.len(), 10);
        assert!((values[0] - 1e3).abs() < 1e-9);
        assert!((values[9] - 10e3).abs() < 1e-9);
    }

    #[test]
    fn test_step_config_temp() {
        let config = StepConfig::new_temp(-40.0, 125.0, 5);
        let values = config.step_values();
        assert_eq!(values.len(), 5);
        assert!((values[0] - (-40.0)).abs() < 1e-9);
        assert!((values[4] - 125.0).abs() < 1e-9);
    }

    #[test]
    fn test_step_result() {
        let result = StepResult {
            step_values: vec![1.0, 2.0, 3.0],
            step_type: StepType::Temp,
            node_voltages: vec![
                DVector::from_vec(vec![1.0, 2.0]),
                DVector::from_vec(vec![3.0, 4.0]),
                DVector::from_vec(vec![5.0, 6.0]),
            ],
            measurements: HashMap::new(),
        };
        assert_eq!(result.num_points(), 3);
        assert_eq!(result.node_voltage_at(0, 0), Some(1.0));
        assert_eq!(result.node_voltage_at(1, 1), Some(4.0));
    }
}
