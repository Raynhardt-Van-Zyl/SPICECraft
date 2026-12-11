use spice_core::circuit::{LogicLevel, SchmittTrigger, VoltageComparator, ADC, DAC};

#[test]
fn adc_and_dac_clamp_to_reference_range() {
    let adc = ADC::new("vin".into(), "dout".into(), 8);
    let dac = DAC::new("din".into(), "vout".into(), 8);

    assert_eq!(adc.convert(-1.0), 0);
    assert_eq!(adc.convert(6.0), 255);
    assert!((dac.convert(255) - 5.0).abs() < 1e-12);
    assert_eq!(adc.get_conversion_time(), 1e-6);
    assert_eq!(dac.get_settling_time(), 1e-6);
}

#[test]
fn comparator_and_schmitt_trigger_emit_logic_levels() {
    let comparator = VoltageComparator::new("p".into(), "n".into(), "out".into());
    let mut schmitt = SchmittTrigger::new("in".into(), "out".into());

    assert_eq!(comparator.evaluate(2.0, 1.0), LogicLevel::High);
    assert_eq!(comparator.evaluate(1.0, 2.0), LogicLevel::Low);
    assert_eq!(schmitt.evaluate(4.0), LogicLevel::High);
    assert_eq!(schmitt.evaluate(2.0), LogicLevel::High);
    assert_eq!(schmitt.evaluate(1.0), LogicLevel::Low);
}
