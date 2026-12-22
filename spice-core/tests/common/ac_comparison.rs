//! Keep worker and visitor results bit-identical. Only the comparison
//! between scalar substitution and independent LU allows roundoff.
use num_complex::Complex64;
use spice_core::analysis::ACResult;

pub fn same(actual: &ACResult, expected: &ACResult) {
    compare(actual, expected, |a, b| {
        assert_eq!(a.re.to_bits(), b.re.to_bits());
        assert_eq!(a.im.to_bits(), b.im.to_bits());
    });
}

pub fn check_scalar_reference(serial: &[ACResult], cold: &mut [ACResult]) {
    assert_eq!(serial.len(), cold.len());
    for (point, reference) in serial.iter().zip(cold.iter()) {
        compare(point, reference, |a, b| {
            assert!((a - b).norm() <= 1e-15 + 1e-13 * b.norm(), "{a} vs {b}");
        });
    }
    // Use these checked points for subsequent exact comparisons.
    cold.clone_from_slice(serial);
}

fn compare(actual: &ACResult, expected: &ACResult, check: impl Fn(Complex64, Complex64)) {
    assert_eq!(actual.frequency, expected.frequency);
    assert_eq!(actual.omega, expected.omega);
    assert_eq!(actual.voltages.len(), expected.voltages.len());
    for (&a, &b) in actual.voltages.iter().zip(&expected.voltages) {
        check(a, b);
    }
    assert_eq!(actual.branch_currents.len(), expected.branch_currents.len());
    for (name, &current) in &expected.branch_currents {
        check(actual.branch_currents[name], current);
    }
}
