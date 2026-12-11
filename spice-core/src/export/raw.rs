use super::chrono_lite_date;
use nalgebra::DVector;
use num_complex::Complex64;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub struct RawFileWriter {
    filename: String,
}

impl RawFileWriter {
    pub fn new(filename: &str) -> Self {
        Self {
            filename: filename.to_string(),
        }
    }

    pub fn write_dc_results(
        &self,
        node_names: &[String],
        voltages: &DVector<f64>,
    ) -> std::io::Result<()> {
        let file = File::create(Path::new(&self.filename))?;
        let mut writer = BufWriter::new(file);

        writeln!(writer, "Title: DC Analysis Results")?;
        writeln!(writer, "Date: {}", chrono_lite_date())?;
        writeln!(writer, "Plotname: DC Operating Point")?;
        writeln!(writer, "Flags: real")?;
        writeln!(writer, "No. Variables: {}", voltages.len())?;
        writeln!(writer, "No. Points: 1")?;
        writeln!(writer, "")?;
        writeln!(writer, "Variables:")?;

        for (i, name) in node_names.iter().enumerate() {
            writeln!(writer, "\t{} {}", i, name)?;
        }

        writeln!(writer, "")?;
        writeln!(writer, "Values:")?;
        let _ = writeln!(writer, "#1");

        for i in 0..voltages.len() {
            writeln!(writer, "\t{:e}", voltages[i])?;
        }

        writer.flush()?;
        Ok(())
    }

    pub fn write_ac_results(
        &self,
        frequency: &[f64],
        node_names: &[String],
        voltages: &[DVector<Complex64>],
    ) -> std::io::Result<()> {
        let file = File::create(Path::new(&self.filename))?;
        let mut writer = BufWriter::new(file);

        let num_points = frequency.len();
        let num_vars = voltages.first().map(|v| v.len()).unwrap_or(0);

        writeln!(writer, "Title: AC Analysis Results")?;
        writeln!(writer, "Date: {}", chrono_lite_date())?;
        writeln!(writer, "Plotname: AC Analysis")?;
        writeln!(writer, "Flags: complex")?;
        writeln!(writer, "No. Variables: {}", num_vars)?;
        writeln!(writer, "No. Points: {}", num_points)?;
        writeln!(writer, "")?;
        writeln!(writer, "Variables:")?;

        for (i, name) in node_names.iter().enumerate() {
            writeln!(writer, "\t{} {}", i, name)?;
        }

        writeln!(writer, "")?;

        for (point_idx, freq) in frequency.iter().enumerate() {
            writeln!(writer, "Values: #{} {:.6e}", point_idx + 1, freq)?;
            if let Some(voltage_vec) = voltages.get(point_idx) {
                for val in voltage_vec.iter() {
                    writeln!(writer, "\t{:e}\t{:e}", val.re, val.im)?;
                }
            }
        }

        writer.flush()?;
        Ok(())
    }

    pub fn write_transient_results(
        &self,
        time_points: &[f64],
        node_names: &[String],
        voltages: &[DVector<f64>],
    ) -> std::io::Result<()> {
        let file = File::create(Path::new(&self.filename))?;
        let mut writer = BufWriter::new(file);

        let num_points = time_points.len();
        let num_vars = voltages.first().map(|v| v.len()).unwrap_or(0);

        writeln!(writer, "Title: Transient Analysis Results")?;
        writeln!(writer, "Date: {}", chrono_lite_date())?;
        writeln!(writer, "Plotname: Transient Analysis")?;
        writeln!(writer, "Flags: real")?;
        writeln!(writer, "No. Variables: {}", num_vars)?;
        writeln!(writer, "No. Points: {}", num_points)?;
        writeln!(writer, "")?;
        writeln!(writer, "Variables:")?;

        for (i, name) in node_names.iter().enumerate() {
            writeln!(writer, "\t{} {}", i, name)?;
        }

        writeln!(writer, "")?;

        for (point_idx, time) in time_points.iter().enumerate() {
            writeln!(writer, "Values: #{} {:.6e}", point_idx + 1, time)?;
            if let Some(voltage_vec) = voltages.get(point_idx) {
                for &val in voltage_vec.iter() {
                    writeln!(writer, "\t{:e}", val)?;
                }
            }
        }

        writer.flush()?;
        Ok(())
    }
}
