mod ac_plan;
pub(crate) use ac_plan::AcPlan;
mod behavioral;
mod config;
mod matrix;
mod real_equilibration;
mod real_residual;

pub use crate::stamping::{ComplexEquationSystem, EquationSystem};
pub(crate) use behavioral::{
    first_live_source_name, is_nonlinear_source, require_no_live_references, require_slopes,
    silence, JumpDetector, TrialPoints,
};
pub use config::SolverConfig;
pub(crate) use matrix::{FixedDc, TransientWorkspace};
pub use matrix::{MNAMatrix, MNAMatrixComplex};
pub(crate) use real_residual::balanced_terms;

#[cfg(test)]
use crate::circuit::elements::VoltageSource;
#[cfg(test)]
use crate::circuit::Circuit;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::elements::{Resistor, CCVS};

    #[test]
    fn voltage_source_registers_exact_branch_current_unknown() {
        let mut circuit = Circuit::new("branch_current_test");
        let out = circuit.get_or_create_node("out");
        circuit.add_element(Box::new(VoltageSource::dc("V1", out, 0, 5.0)));
        circuit.add_element(Box::new(Resistor::new("R1", out, 0, 1_000.0)));

        let mut mna = MNAMatrix::stamp_dc(&circuit);
        let branch_idx = mna
            .eq
            .branch_current_index("v1")
            .expect("voltage source should register a branch current");

        assert_eq!(mna.eq.node_unknowns, 1);
        assert_eq!(mna.eq.num_nodes, 2);
        assert_eq!(branch_idx, 1);

        let solution = mna.solve_dc().unwrap();
        assert!((solution[0] - 5.0).abs() < 1e-9);
        assert!((solution[branch_idx].abs() - 5e-3).abs() < 1e-9);
    }

    #[test]
    fn node_solution_hides_branch_current_unknowns() {
        let mut circuit = Circuit::new("branch_current_test");
        let out = circuit.get_or_create_node("out");
        circuit.add_element(Box::new(VoltageSource::dc("V1", out, 0, 5.0)));
        circuit.add_element(Box::new(Resistor::new("R1", out, 0, 1_000.0)));

        let mut mna = MNAMatrix::stamp_dc(&circuit);
        let solution = mna.solve_dc().unwrap();
        let node_solution = mna.node_solution(&solution);

        assert_eq!(node_solution.len(), 1);
        assert!((node_solution[0] - 5.0).abs() < 1e-9);
    }

    #[test]
    fn ccvs_output_registers_ideal_branch_current_unknown() {
        let mut circuit = Circuit::new("ccvs_branch_current_test");
        let sense = circuit.get_or_create_node("sense");
        let out = circuit.get_or_create_node("out");
        circuit.add_element(Box::new(VoltageSource::dc("V1", sense, 0, 1.0)));
        circuit.add_element(Box::new(Resistor::new("R1", sense, 0, 1_000.0)));
        circuit.add_element(Box::new(
            CCVS::new("H1", out, 0, 0, 1_000.0)
                .with_sense_source(sense, 0, 1.0, None, 1e-6)
                .with_sense_source_name("V1"),
        ));
        circuit.add_element(Box::new(Resistor::new("RLOAD", out, 0, 1.0)));

        let mut mna = MNAMatrix::stamp_dc(&circuit);
        assert!(mna.eq.branch_current_index("v1").is_some());
        assert!(mna.eq.branch_current_index("h1").is_some());

        let solution = mna.solve_dc().unwrap();
        let node_solution = mna.node_solution(&solution);

        // V1 supplies 1 mA, so its signed current is -1 mA. H1 imposes
        // -1 V and draws +1 A from the grounded 1 ohm load.
        let branches = mna.branch_current_solution(&solution);
        assert!((branches["v1"] + 1e-3).abs() < 1e-10);
        assert!((node_solution[out - 1] + 1.0).abs() < 1e-5);
        assert!((branches["h1"] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn inductor_registers_dc_short_branch_current_unknown() {
        let mut circuit = Circuit::new("inductor_branch_current_test");
        let input = circuit.get_or_create_node("in");
        let out = circuit.get_or_create_node("out");
        circuit.add_element(Box::new(VoltageSource::dc("V1", input, 0, 1.0)));
        circuit.add_element(Box::new(Resistor::new("R1", input, out, 1_000.0)));
        circuit.add_element(Box::new(crate::circuit::elements::Inductor::new(
            "L1", out, 0, 1e-3,
        )));

        let mut mna = MNAMatrix::stamp_dc(&circuit);
        assert!(mna.eq.branch_current_index("l1").is_some());

        let solution = mna.solve_dc().unwrap();
        let node_solution = mna.node_solution(&solution);

        assert!(node_solution[out - 1].abs() < 1e-9);
    }
}
