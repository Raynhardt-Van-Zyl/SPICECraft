use crate::{
    circuit::elements::{CurrentSource, VoltageSource},
    netlist::SourceSignal,
    Result, SpicError,
};

// Typed documents, scoped instances and the legacy flat assembler must
// preserve the same source data regardless of the requested analysis.
impl SourceSignal {
    pub(super) fn into_voltage_source(
        self,
        name: &str,
        p: usize,
        n: usize,
    ) -> Result<VoltageSource> {
        self.validate_distortion(name)?;
        let mut source = VoltageSource::dc(name, p, n, self.dc_value);
        source.ac_magnitude = self.ac_magnitude;
        source.ac_phase = self.ac_phase;
        source.disto_f1 = self.disto_f1;
        source.waveform = self.waveform;
        Ok(source)
    }

    pub(super) fn into_current_source(
        self,
        name: &str,
        p: usize,
        n: usize,
    ) -> Result<CurrentSource> {
        self.validate_distortion(name)?;
        let mut source = CurrentSource::new(name, p, n, self.dc_value);
        source.ac_magnitude = self.ac_magnitude;
        source.ac_phase = self.ac_phase;
        source.disto_f1 = self.disto_f1;
        source.waveform = self.waveform;
        Ok(source)
    }

    fn validate_distortion(&self, name: &str) -> Result<()> {
        if let Some((amplitude, phase)) = self.disto_f1 {
            if !amplitude.is_finite() || !phase.is_finite() {
                return Err(SpicError::Circuit(format!(
                    "source '{name}' requires a finite DISTOF1 magnitude and phase"
                )));
            }
        }
        Ok(())
    }
}
