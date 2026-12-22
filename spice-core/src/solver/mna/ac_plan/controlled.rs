//! Boundary and guard checks for the static linear controlled-source stamp.
use super::*;
use crate::parser::parse_netlist;
use std::fmt::Write;

fn bank(n: usize) -> Circuit {
    // Controls precede their sources. Only E, H and V add branch currents.
    let mut deck = String::from(
        "Fcopy copy 0 hBUF -2\nGload sink 0 buf copy 3m\nHbuf sense 0 eGAIN 200\n\
         Egain buf 0 vin 0 4\nVin vin 0 AC 1 23\nC1 buf 0 10n\nR1 buf 0 1k\n\
         R2 copy 0 2k\nR3 sink 0 3k\nR4 sense 0 1k\n",
    );
    for i in 0..n - 8 {
        writeln!(deck, "Rpad{i} sink p{i} 1k").unwrap();
    }
    parse_netlist(&deck).unwrap()
}

#[test]
fn voltage_outputs_define_the_sparse_threshold_and_recover_the_named_registry() {
    for n in [99, 100, 101] {
        let circuit = bank(n);
        let plan = AcPlan::compile(&circuit);
        assert_eq!(plan.is_some(), n >= 100);
        let Some(plan) = plan else { continue };
        assert_eq!(plan.equations.num_nodes, n);
        for (offset, name) in ["HBuf", "eGain", "VIN"].into_iter().enumerate() {
            assert_eq!(
                plan.equations.branch_current_index(name),
                Some(n - 3 + offset)
            );
        }
        for omega in [0., 2.4e5, 1.6e9] {
            let mut cold = MNAMatrixComplex::stamp_ac(&circuit, omega).eq;
            assert_eq!(plan.equations.rhs, cold.rhs);
            let values = plan.coefficients(omega).unwrap();
            for (r, c, value) in plan.columns.ac_entries(&values) {
                let stamped = cold.matrix_entries.remove(&(r, c)).unwrap_or_default();
                assert_eq!(stamped, value);
            }
            assert!(cold.matrix_entries.is_empty());
        }
    }
}

#[test]
fn unresolved_or_unnamed_current_sensors_keep_the_ordinary_path() {
    for named in [false, true] {
        let mut f = CCCS::new("Fnext", 2, 0, 1, 2.);
        let mut h = CCVS::new("Hnext", 2, 0, 1, 2.);
        if named {
            f = f.with_sense_source_name("absent");
            h = h.with_sense_source_name("absent");
        }
        for source in [Box::new(f) as Box<dyn crate::circuit::Element>, Box::new(h)] {
            let mut circuit = bank(100);
            circuit.add_element(source);
            assert!(AcPlan::compile(&circuit).is_none());
            if named {
                let error = MNAMatrixComplex::stamp_ac(&circuit, 1.)
                    .solve_ac()
                    .unwrap_err();
                assert!(error.to_string().contains("absent"));
            }
        }
    }
}
