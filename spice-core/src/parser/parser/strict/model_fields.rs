use std::collections::HashMap;

/// A field or type of a model and what is wrong with it.
type Problem = (String, String);

/// The unsupported fields. If there are none and all values are known, check
/// the combinations that a device allows.
pub(super) fn problems(
    kind: &str,
    parameters: &HashMap<String, f64>,
    complete: bool,
) -> Vec<Problem> {
    let mut problems = field_problems(kind, parameters);
    if complete && problems.is_empty() {
        problems.extend(check_combinations(kind, parameters).err());
    }
    problems
}

fn check_combinations(kind: &str, parameters: &HashMap<String, f64>) -> Result<(), Problem> {
    if kind.eq_ignore_ascii_case("D") || kind.eq_ignore_ascii_case("DIODE") {
        crate::netlist::DiodeBreakdown::read(parameters)?;
    }
    if kind.eq_ignore_ascii_case("SW") || kind.eq_ignore_ascii_case("CSW") {
        crate::netlist::switch_hysteresis(kind, parameters)?;
        check_switch_resistances(kind, parameters)?;
    }
    if let Some((key, value)) = crate::netlist::ignored_threshold_sign(kind, parameters) {
        let sign = if value < 0. { "negative" } else { "positive" };
        return Err((
            key.to_owned(),
            format!("{kind} with a {sign} {key} (depletion mode) is not supported"),
        ));
    }
    let is_mosfet = kind.eq_ignore_ascii_case("NMOS") || kind.eq_ignore_ascii_case("PMOS");
    if is_mosfet && parameters.contains_key("VTO") && parameters.contains_key("VT0") {
        let reason = "VTO and VT0 are the same parameter, keep one of them";
        return Err(("VT0".to_owned(), reason.to_owned()));
    }
    Ok(())
}

/// Neither resistance of a real switch is zero or negative, and it conducts
/// better when it is on. ngspice 44.2 solves other values without a warning.
fn check_switch_resistances(kind: &str, parameters: &HashMap<String, f64>) -> Result<(), Problem> {
    let read = |key: &str| {
        let mut fields = parameters.iter();
        fields.find(|(field, _)| field.eq_ignore_ascii_case(key))
    };
    let on = read("RON").map_or(1., |(_, &value)| value);
    if on <= 0. {
        let reason = format!("{kind} model needs a positive RON, got RON={on}");
        return Err(("RON".to_owned(), reason));
    }
    let off = read("ROFF").map_or(1e12, |(_, &value)| value);
    if off < on {
        // The other one has its default.
        let key = if read("ROFF").is_some() {
            "ROFF"
        } else {
            "RON"
        };
        let reason =
            format!("{kind} model needs ROFF of at least RON, got ROFF={off} and RON={on}");
        return Err((key.to_owned(), reason));
    }
    Ok(())
}

/// Match the fields consumed by netlist/assembler/models.rs. The registry
/// still checks device-specific ranges after applying instance overrides.
/// Some fields are only supported at a single value, such as MOS LEVEL=1.
fn field_problems(kind: &str, parameters: &HashMap<String, f64>) -> Vec<Problem> {
    let (fields, fixed): (&[&str], &[(&str, f64)]) = match kind.to_ascii_uppercase().as_str() {
        "R" | "RES" => (&["TC", "TC1", "TC2", "TNOM"], &[]),
        "SW" => (&["RON", "ROFF", "VT", "VTH", "VH"], &[]),
        "CSW" => (&["RON", "ROFF", "IT", "IH"], &[]),
        "D" | "DIODE" => (
            &[
                "IS", "JS", "N", "RS", "CJO", "CJ0", "CJ", "VJ", "PB", "M", "MJ", "FC", "TT",
                "TNOM", "EG", "XTI", "VT", "BV", "IBV", "NBV",
            ],
            &[],
        ),
        "NPN" | "PNP" => (
            &[
                "IS", "JS", "BF", "BETA", "BR", "VJE", "PE", "VJC", "PC", "MJE", "ME", "MJC", "MC",
                "FC", "CJE", "CJC", "TF", "TR", "VAF", "VA", "VAR", "VB", "TNOM", "EG", "XTI",
                "XTB", "IKF", "IK", "IKR", "ISE", "NE", "ISC", "NC",
            ],
            &[("C2", 0.), ("C4", 0.)],
        ),
        "NMOS" | "PMOS" => (
            &[
                "VTO", "VT0", "KP", "LAMBDA", "GAMMA", "PHI", "TNOM", "LD", "CGSO", "CGDO", "CGBO",
                "PB", "MJ", "MJSW", "FC", "W", "L", "IS", "JS", "CJ", "CJSW", "CBD", "CBS",
            ],
            &[("LEVEL", 1.)],
        ),
        "NJF" | "NJFET" | "JFET" | "PJF" | "PJFET" => (
            &[
                "VTO", "VT0", "IS", "BETA", "LAMBDA", "PB", "CGS", "CGD", "FC", "TNOM", "N", "EG",
                "XTI", "TCV", "BEX", "VTOTC", "BETATCE",
            ],
            &[
                ("LEVEL", 1.),
                ("B", 1.),
                ("AF", 1.),
                ("GDSNOI", 1.),
                ("RD", 0.),
                ("RS", 0.),
                ("KF", 0.),
                ("NLEV", 2.),
            ],
        ),
        _ => return vec![(kind.to_owned(), format!("unsupported model type '{kind}'"))],
    };

    // ModelSpec retains final assignments in a HashMap. Report an unsupported
    // level before its coefficients, then use case-insensitive lexical order.
    let mut keys: Vec<_> = parameters
        .keys()
        .map(|token| {
            let field = token.to_ascii_uppercase();
            (field != "LEVEL", field, token)
        })
        .collect();
    keys.sort_unstable();
    let mut problems = Vec::new();
    for (_, field, token) in keys {
        let value = parameters[token];
        let reason = if !value.is_finite() {
            format!("{kind} model parameter '{token}' must be finite")
        } else if fields.contains(&field.as_str()) {
            continue;
        } else if let Some((_, required)) = fixed.iter().find(|(key, _)| *key == field) {
            if value == *required {
                continue;
            }
            format!(
                "unsupported {kind} model {token}={value} (only {field}={required} is supported)"
            )
        } else if field == "ITH" && kind.eq_ignore_ascii_case("CSW") {
            // The default mode reads it, but ngspice 44.2 ignores it.
            format!("unsupported {kind} model parameter '{token}', use IT")
        } else {
            format!("unsupported {kind} model parameter '{token}'")
        };
        problems.push((token.to_owned(), reason));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(kind: &str, parameters: &HashMap<String, f64>) -> Result<(), Problem> {
        match problems(kind, parameters, true).into_iter().next() {
            Some(problem) => Err(problem),
            None => Ok(()),
        }
    }

    #[test]
    fn accepts_device_specific_fields_and_aliases_case_insensitively() {
        for (kind, fields) in [
            ("r", "TC TC2 TNOM"),
            ("res", "Tc1"),
            ("sw", "ron roff vt"),
            ("SW", "RON ROFF VT vh"),
            ("CSW", "RON ROFF IT IH"),
            ("d", "IS N RS cjo VJ M FC TT TNOM EG XTI BV"),
            ("Diode", "JS CJ0 PB MJ VT bv IBV nBv"),
            ("NPN", "BF BR CJE CJC VJE VJC MJE MJC TF TR VAF VAR XTB"),
            ("pnp", "BETA PE PC ME MC VA VB IKF ik IKR ISE Ne ISC NC"),
            ("nmos", "level Vt0 KP LD L W CGSO CGDO CGBO"),
            ("PmOs", "KP IS JS CJ CJSW CBD CBS MJ MJSW PB"),
            ("njf", "level vto beta lambda cgs cgd"),
            ("PJFET", "N EG XTI TCV BEX VTOTC BETATCE"),
        ] {
            let parameters = fields
                .split_whitespace()
                .map(|key| (key.to_owned(), 1.))
                .collect();
            validate(kind, &parameters).unwrap();
        }
    }

    #[test]
    fn rejects_unknown_models_and_fields_without_confusing_instance_options() {
        for kind in ["VDMOS", "BSIM3", "unknown"] {
            assert_eq!(validate(kind, &HashMap::new()).unwrap_err().0, kind);
        }
        for (kind, key) in [
            ("D", "TCV"),
            ("diode", "ibvl"),
            ("NPN", "ITF"),
            ("PNP", "RB"),
            ("PMOS", "TOX"),
            ("NMOS", "AD"),
            ("PMOS", "M"),
            ("JFET", "AREA"),
            ("SW", "IH"),
            ("SW", "IT"),
            ("SW", "ITH"),
            ("CSW", "VH"),
            ("CSW", "VT"),
            ("CSW", "VTH"),
            ("CSW", "ITH"),
            ("R", "RSH"),
        ] {
            let error = validate(kind, &HashMap::from([(key.to_owned(), 0.)])).unwrap_err();
            assert_eq!(error.0, key);
            assert!(error.1.contains(key));
        }
    }

    #[test]
    fn accepts_only_the_explicitly_supported_fixed_values() {
        for (kind, key, value) in [
            ("PNP", "C2", 0.),
            ("NPN", "C4", 0.),
            ("NMOS", "LEVEL", 1.),
            ("PJF", "Level", 1.),
            ("NJF", "NLEV", 2.),
            ("NJFET", "RS", 0.),
            ("JFET", "KF", 0.),
            ("PJFET", "B", 1.),
        ] {
            validate(kind, &HashMap::from([(key.to_owned(), value)])).unwrap();
            let error = validate(kind, &HashMap::from([(key.to_owned(), value + 1.)])).unwrap_err();
            assert_eq!(error.0, key);
            assert!(error.1.contains("only"));
        }
    }

    #[test]
    fn a_switch_needs_a_positive_on_resistance_and_no_smaller_off_resistance() {
        for kind in ["SW", "csw"] {
            let check = |fields: &[(&str, f64)]| {
                let fields = fields.iter().map(|&(key, value)| (key.to_owned(), value));
                validate(kind, &fields.collect())
            };
            for fields in [
                &[("RON", 1e-9)][..],
                &[("ROFF", 1.)],
                &[("RON", 5.), ("ROFF", 5.)],
                &[("RON", 1e12)],
            ] {
                check(fields).unwrap();
            }
            for (key, fields) in [
                ("RON", &[("RON", 0.)][..]),
                ("RON", &[("RON", -1.), ("ROFF", 5.)]),
                ("RON", &[("RON", 2e12)]),
                ("ROFF", &[("RON", 5.), ("roff", 4.)]),
                ("ROFF", &[("ROFF", 0.5)]),
                ("ROFF", &[("ROFF", -1.)]),
            ] {
                let (token, reason) = check(fields).unwrap_err();
                assert_eq!(token, key, "{reason}");
                assert!(reason.contains("RON="), "{reason}");
            }
        }
    }

    #[test]
    fn the_threshold_of_a_mosfet_has_the_sign_of_enhancement_mode() {
        for (kind, sign) in [("nmos", 1.), ("PMOS", -1.)] {
            let check = |fields: &[(&str, f64)]| {
                let fields = fields.iter().map(|(k, v)| (k.to_string(), sign * v));
                validate(kind, &fields.collect())
            };
            check(&[("VTO", 0.)]).unwrap();
            check(&[("VT0", 0.5)]).unwrap();
            check(&[("VTO", -5e-17)]).unwrap();
            // ngspice uses the last of the two.
            let (token, reason) = check(&[("VTO", 0.5), ("VT0", 0.5)]).unwrap_err();
            assert!(token == "VT0" && reason.contains("same"), "{reason}");
            for (key, fields) in [
                ("VTO", vec![("VTO", -0.5)]),
                ("VT0", vec![("VT0", -1e-9)]),
                ("VTO", vec![("VTO", -0.5), ("VT0", 0.5)]),
                ("VT0", vec![("VTO", 0.5), ("VT0", -0.5)]),
            ] {
                let (token, reason) = check(&fields).unwrap_err();
                assert_eq!(token, key);
                assert!(
                    reason.contains(key) && reason.contains("depletion"),
                    "{reason}"
                );
            }
        }
        for kind in ["NJF", "PJF"] {
            for value in [-2., 2.] {
                validate(kind, &HashMap::from([("VTO".to_owned(), value)])).unwrap();
            }
        }
    }

    #[test]
    fn level_takes_priority_then_diagnostics_follow_folded_key_order() {
        let mut fields =
            HashMap::from([("tox".into(), 1.), ("U0".into(), 2.), ("Level".into(), 54.)]);
        let (token, reason) = validate("pmos", &fields).unwrap_err();
        assert_eq!(token, "Level");
        assert!(reason.contains("LEVEL=1"));
        fields.remove("Level");
        assert_eq!(validate("pmos", &fields).unwrap_err().0, "tox");
    }
}
