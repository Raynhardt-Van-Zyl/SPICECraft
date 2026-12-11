use spice_core::circuit::{DFlipFlop, JKFlipFlop, LogicLevel, SRFlipFlop};

#[test]
fn d_flip_flop_samples_on_rising_clock_edge() {
    let mut ff = DFlipFlop::new("d".into(), "clk".into(), "q".into(), "qn".into());

    assert_eq!(
        ff.evaluate(LogicLevel::High, LogicLevel::Low).0,
        LogicLevel::Low
    );
    assert_eq!(
        ff.evaluate(LogicLevel::High, LogicLevel::High).0,
        LogicLevel::High
    );
    assert_eq!(
        ff.evaluate(LogicLevel::Low, LogicLevel::High).0,
        LogicLevel::High
    );
}

#[test]
fn jk_flip_flop_toggles_when_j_and_k_are_high() {
    let mut ff = JKFlipFlop::new(
        "j".into(),
        "k".into(),
        "clk".into(),
        "q".into(),
        "qn".into(),
    );

    assert_eq!(
        ff.evaluate(LogicLevel::High, LogicLevel::High, LogicLevel::High)
            .0,
        LogicLevel::High
    );
    ff.evaluate(LogicLevel::High, LogicLevel::High, LogicLevel::Low);
    assert_eq!(
        ff.evaluate(LogicLevel::High, LogicLevel::High, LogicLevel::High)
            .0,
        LogicLevel::Low
    );
}

#[test]
fn sr_flip_flop_sets_resets_and_marks_invalid_high_high() {
    let mut ff = SRFlipFlop::new("s".into(), "r".into(), "q".into(), "qn".into());

    assert_eq!(
        ff.evaluate(LogicLevel::High, LogicLevel::Low).0,
        LogicLevel::High
    );
    assert_eq!(
        ff.evaluate(LogicLevel::Low, LogicLevel::High).0,
        LogicLevel::Low
    );
    assert_eq!(
        ff.evaluate(LogicLevel::High, LogicLevel::High).0,
        LogicLevel::Unknown
    );
}
