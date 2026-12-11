use spice_core::circuit::elements::{
    BJTState, DiodeState, ElementState, ElementStateKey, ElementStateSlot, MosfetState,
};

#[test]
fn element_state_stores_transient_device_memory() {
    let mut state = ElementState::new();
    state.time = 1e-6;
    state.node_voltages.insert(1, 5.0);
    state.branch_currents.insert("l1".to_string(), 0.01);
    state.set_diode_state(
        0,
        DiodeState {
            voltage: 0.7,
            current: 1e-3,
            conductance: 0.04,
        },
    );
    state.set_mosfet_state(
        1,
        MosfetState {
            vgs: 3.0,
            vds: 5.0,
            vbs: 0.0,
            ids: 0.01,
            gm: 0.002,
            gds: 1e-5,
        },
    );
    state.set_bjt_state(
        2,
        BJTState {
            vbe: 0.7,
            vbc: -5.0,
            ic: 0.01,
            ib: 0.0001,
            ie: -0.0101,
        },
    );

    assert_eq!(state.time, 1e-6);
    assert_eq!(state.node_voltages[&1], 5.0);
    assert_eq!(state.branch_currents["l1"], 0.01);
    let slot_key = ElementStateKey::new(7, ElementStateSlot::CapacitorVoltage);
    state.set_scalar_slot(slot_key, 1.25);
    assert_eq!(state.scalar_slot(slot_key), Some(1.25));

    let first_inductor = ElementStateKey::new(8, ElementStateSlot::InductorCurrent);
    let second_inductor = ElementStateKey::new(9, ElementStateSlot::InductorCurrent);
    state.set_scalar_slot(first_inductor, 0.1);
    state.set_scalar_slot(second_inductor, 0.2);
    assert_eq!(state.scalar_slot(first_inductor), Some(0.1));
    assert_eq!(state.scalar_slot(second_inductor), Some(0.2));

    assert_eq!(state.diode_state(0).expect("diode state").voltage, 0.7);
    assert_eq!(state.mosfet_state(1).expect("mosfet state").gm, 0.002);
    assert_eq!(state.bjt_state(2).expect("bjt state").ib, 0.0001);
}
