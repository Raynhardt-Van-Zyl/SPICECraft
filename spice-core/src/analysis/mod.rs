pub mod ac;
pub mod control;
pub mod dc;
pub mod disto;
mod executor;
pub mod fourier;
pub mod measure;
pub mod monte_carlo;
pub mod noise;
pub mod param_sweep;
pub mod pz;
pub mod sens;
pub mod transient;

pub use ac::{ACAnalysis, ACSweepMode};
pub use control::{parse_control_block, ControlBlock, ControlCommand, NutmegParser};
pub use dc::{
    DCAnalysis, DCSweepAnalysis, DCSweepResult, NestedDCSweepResult, TFResult,
    TransferFunctionAnalysis,
};
pub use disto::{
    compute_intermodulation_distortion, parse_disto_directive, DistoResult, DistortionAnalysis,
    IMDResult,
};
pub use executor::SweepExecutor;
pub use fourier::{
    compute_thd, parse_fourierDirective, parse_fourier_directive, FourierAnalysis, FourierResult,
    Harmonic, WindowType,
};
pub use measure::{MeasureEvaluator, MeasureResult, MeasureType, Measurement};
pub use monte_carlo::{
    parse_monte_carlo_directive, parse_wcase_directive, MonteCarloAnalysis, MonteCarloResult,
    SeededMonteCarloResult, WorstCaseAnalysis, WorstCaseResult,
};
pub use noise::{
    InputNoiseResult, NoiseAnalysis, NoiseContribution, NoiseInputKind, NoiseResult, NoiseType,
};
pub use param_sweep::{ParamSweepAnalysis, StepConfig, StepResult, StepType};
pub use pz::{PZResult, PoleZeroAnalysis, PoleZeroInput, PoleZeroRoots, PoleZeroSweep};
pub use sens::{
    parse_sens_directive, CurrentSensResult, SensResult, SensValue, SensitivityAnalysis,
};
pub use transient::{
    TransientAnalysis, TransientSample, TransientStartup, TransientStepCounts, TransientStepError,
};

use crate::circuit::Circuit;
use crate::Result;
use nalgebra::DVector;
use std::collections::HashMap;

pub struct AnalysisOutput {
    pub dc_op: Option<DVector<f64>>,
    pub ac_results: Option<Vec<ACResult>>,
    pub transient_results: Option<TransientResult>,
}

#[derive(Debug, Clone)]
pub struct ACResult {
    pub frequency: f64,
    pub omega: f64,
    pub voltages: DVector<num_complex::Complex64>,
    pub branch_currents: HashMap<String, num_complex::Complex64>,
}

#[derive(Debug, Clone)]
pub struct TransientResult {
    pub time_points: Vec<f64>,
    pub voltages: Vec<DVector<f64>>,
}

pub fn run_analysis(circuit: &Circuit, analysis_type: AnalysisType) -> Result<AnalysisOutput> {
    match analysis_type {
        AnalysisType::DC => {
            let dc = DCAnalysis::new();
            let result = dc.run(circuit)?;
            Ok(AnalysisOutput {
                dc_op: Some(result),
                ac_results: None,
                transient_results: None,
            })
        }
        AnalysisType::AC { start, end, points } => {
            let ac = ACAnalysis::new(start, end, points);
            let results = ac.run(circuit)?;
            Ok(AnalysisOutput {
                dc_op: None,
                ac_results: Some(results),
                transient_results: None,
            })
        }
        AnalysisType::Transient {
            stop_time,
            time_step,
        } => {
            let trans = TransientAnalysis::new(stop_time, time_step);
            let results = trans.run(circuit)?;
            Ok(AnalysisOutput {
                dc_op: None,
                ac_results: None,
                transient_results: Some(results),
            })
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum AnalysisType {
    DC,
    AC { start: f64, end: f64, points: usize },
    Transient { stop_time: f64, time_step: f64 },
}
