use spice_core::circuit::{LogicLevel, PHSDetector};

#[test]
fn phase_detector_toggles_on_a_rising_edge_when_b_is_high() {
    let mut detector = PHSDetector::new("pd", "a".into(), "b".into(), "out".into());

    assert_eq!(
        detector.evaluate(LogicLevel::Low, LogicLevel::High),
        LogicLevel::High
    );
    assert_eq!(
        detector.evaluate(LogicLevel::High, LogicLevel::High),
        LogicLevel::Low
    );
    assert_eq!(
        detector.evaluate(LogicLevel::Low, LogicLevel::Low),
        LogicLevel::Low
    );
    assert_eq!(
        detector.evaluate(LogicLevel::High, LogicLevel::Low),
        LogicLevel::Low
    );

    detector.reset();
    assert_eq!(
        detector.evaluate(LogicLevel::Low, LogicLevel::Low),
        LogicLevel::High
    );
}
