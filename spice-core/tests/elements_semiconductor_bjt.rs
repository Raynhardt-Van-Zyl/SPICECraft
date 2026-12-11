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
