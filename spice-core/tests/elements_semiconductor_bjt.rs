use spice_core::circuit::elements::{BJTModel, BJTPolarity, BJT};

#[test]
fn default_bjt_model_is_npn_with_reasonable_gain() {
    let model = BJTModel::default();

    assert_eq!(model.polarity, BJTPolarity::Npn);
    assert!(model.bf > 1.0);
    assert!(model.is > 0.0);
}

#[test]
fn bjt_ebers_moll_forward_bias_produces_collector_current() {
    let bjt = BJT::new("Q1", 1, 2, 0, 0);

    let (ic, ib, ie, gm, go) = bjt.ebers_moll(0.7, -5.0);

    assert!(ic > 0.0);
    assert!(ib.is_finite());
    assert!(ie.is_finite());
    assert!(gm > 0.0);
    assert!(go >= 0.0);
}

#[test]
fn public_currents_and_slopes_match_the_solver_in_both_directions() {
    let mut transistor = BJT::new("Q1", 1, 2, 3, 0);
    transistor.model.vaf = 55.;
    transistor.model.var = 12.;
    transistor.model.bf = 140.;
    transistor.model.br = 4.;
    for (kind, sign) in [(BJTPolarity::Npn, 1.), (BJTPolarity::Pnp, -1.)] {
        transistor.model.polarity = kind;
        for (be, bc) in [(0.63, -1.), (-0.2, 0.57), (0.61, 0.58)] {
            let (be, bc) = (sign * be, sign * bc);
            let (ic, ib, ie, gm, go) = transistor.ebers_moll(be, bc);
            assert_eq!((ic, ib, ie), transistor.terminal_currents(be, bc));
            assert!(sign * ib > 0.0 && (ic + ib + ie).abs() < 1e-16);
            let h = 1e-6;
            let current = |x, y| transistor.terminal_currents(x, y).0;
            let dbe = (current(be + h, bc) - current(be - h, bc)) / (2. * h);
            let dc = (current(be, bc - h) - current(be, bc + h)) / (2. * h);
            assert!((gm - dbe).abs() < 1e-7 * gm.abs());
            assert!((go - dc).abs() < 1e-7 * go.abs());
        }
    }
}
