use super::chrono_lite_date;
use nalgebra::DVector;
use num_complex::Complex64;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub struct CsvExporter {
    filename: String,
}

impl CsvExporter {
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

        writeln!(writer, "{}", node_names.join(", "))?;
        for i in 0..voltages.len() {
            write!(writer, "{:.6}", voltages[i])?;
            if i < voltages.len() - 1 {
                write!(writer, ", ")?;
            }
        }
        writeln!(writer)?;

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

        let mut header = "Frequency (Hz), ".to_string();
        for name in node_names {
            header.push_str(&format!("{}_mag (V), {}_phase (deg), ", name, name));
        }
        header.pop();
        header.pop();
        writeln!(writer, "{}", header)?;

        for (point_idx, freq) in frequency.iter().enumerate() {
            write!(writer, "{:.6}, ", freq)?;
            if let Some(voltage_vec) = voltages.get(point_idx) {
                for val in voltage_vec.iter() {
                    let mag = val.norm();
                    let phase = val.arg().to_degrees();
                    write!(writer, "{:.6}, {:.6}, ", mag, phase)?;
                }
            }
            writeln!(writer)?;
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

        let mut header = "Time (s), ".to_string();
        header.push_str(&node_names.join(", "));
        writeln!(writer, "{}", header)?;

        for (point_idx, time) in time_points.iter().enumerate() {
            write!(writer, "{:.6}, ", time)?;
            if let Some(voltage_vec) = voltages.get(point_idx) {
                for (i, &val) in voltage_vec.iter().enumerate() {
                    write!(writer, "{:.6}", val)?;
                    if i < voltage_vec.len() - 1 {
                        write!(writer, ", ")?;
                    }
                }
            }
            writeln!(writer)?;
        }

        writer.flush()?;
        Ok(())
    }

    pub fn write_csv_combined(
        &self,
        time_points: &[f64],
        frequency: &[f64],
        node_names: &[String],
        ac_voltages: &[DVector<Complex64>],
        transient_voltages: &[DVector<f64>],
    ) -> std::io::Result<()> {
        let file = File::create(Path::new(&self.filename))?;
        let mut writer = BufWriter::new(file);

        writeln!(writer, "=== SPICE Simulation Data Export ===")?;
        writeln!(writer, "Generated: {}", chrono_lite_date())?;
        writeln!(writer, "")?;

        if !frequency.is_empty() {
            writeln!(writer, "=== AC Analysis ===")?;
            let mut header = "Frequency (Hz), ".to_string();
            for name in node_names {
                header.push_str(&format!("{}_Re(V), {}_Im(V), ", name, name));
            }
            header.pop();
            header.pop();
            writeln!(writer, "{}", header)?;

            for (point_idx, freq) in frequency.iter().enumerate() {
                write!(writer, "{:.6}, ", freq)?;
                if let Some(voltage_vec) = ac_voltages.get(point_idx) {
                    for val in voltage_vec.iter() {
                        write!(writer, "{:.6}, {:.6}, ", val.re, val.im)?;
                    }
                }
                writeln!(writer)?;
            }
            writeln!(writer, "")?;
        }

        if !time_points.is_empty() {
            writeln!(writer, "=== Transient Analysis ===")?;
            let mut header = "Time (s), ".to_string();
            header.push_str(&node_names.join(", "));
            writeln!(writer, "{}", header)?;

            for (point_idx, time) in time_points.iter().enumerate() {
                write!(writer, "{:.6}, ", time)?;
                if let Some(voltage_vec) = transient_voltages.get(point_idx) {
                    for (i, &val) in voltage_vec.iter().enumerate() {
                        write!(writer, "{:.6}", val)?;
                        if i < voltage_vec.len() - 1 {
                            write!(writer, ", ")?;
                        }
                    }
                }
                writeln!(writer)?;
            }
        }

        writer.flush()?;
        Ok(())
    }
}
