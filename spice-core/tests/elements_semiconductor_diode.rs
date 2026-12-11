use spice_core::circuit::elements::Diode;

#[test]
fn diode_shockley_current_and_conductance_increase_forward_biased() {
    let diode = Diode::new("D1", 1, 0);

    let (reverse_current, reverse_g) = diode.shockley(-0.1);
    let (forward_current, forward_g) = diode.shockley(0.7);

    assert!(reverse_current < 0.0);
    assert!(forward_current > reverse_current);
    assert!(forward_g > reverse_g);
}

#[test]
fn diode_series_resistance_limits_terminal_conductance() {
    let ideal = Diode::with_params("Dideal", 1, 0, 1e-14, 0.02585, 1.0, 0.0);
    let with_rs = Diode::with_params("Drs", 1, 0, 1e-14, 0.02585, 1.0, 10.0);

    let (_, ideal_g) = ideal.shockley(0.8);
    let (_, rs_g) = with_rs.shockley(0.8);

    assert!(rs_g < ideal_g);
}
