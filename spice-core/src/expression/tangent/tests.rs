use super::*;
use crate::expression::parse_behavioral_expr;

fn at(source: &str, inputs: &[f64]) -> Result<Tangent> {
    let expression = parse_behavioral_expr(source).unwrap_or_else(|| panic!("{source}"));
    let params = HashMap::from([("k".to_string(), 3.0)]);
    Nonlinear::new(&expression, &params, 0.25).at(inputs)
}

/// A difference quotient that uses values only. Richardson extrapolation
/// removes the error terms of second and fourth order.
fn difference(source: &str, inputs: &[f64], index: usize) -> f64 {
    let central = |step: f64| {
        let value = |sign: f64| {
            let mut moved = inputs.to_vec();
            moved[index] += sign * step;
            at(source, &moved).unwrap().value
        };
        (value(1.0) - value(-1.0)) / (2.0 * step)
    };
    let step = 4e-3;
    let once = |step: f64| (4.0 * central(step / 2.0) - central(step)) / 3.0;
    (16.0 * once(step / 2.0) - once(step)) / 15.0
}

#[test]
fn slopes_agree_with_an_independent_difference_away_from_corners() {
    // V(a), V(b) and I(vs) in the order of the references.
    let inputs = [0.7, 1.3, -0.4];
    for source in [
        "V(a)*V(b)*I(vs)",
        "V(a)/V(b) - I(vs)/(1+V(a)^2)",
        "V(a)^2 + V(b)^3 + I(vs)^2 + V(a)^k",
        "V(a)^V(b) + 2^I(vs)",
        "V(a)^-1.5 + I(vs)^-2 + V(b)",
        "exp(-V(a)*V(b)) + exp(I(vs))",
        "ln(V(a)) + log(V(b)) + log10(V(a)*V(b)) + I(vs)",
        "sqrt(V(a)+V(b)*k) + I(vs)",
        "abs(V(a)-V(b))*abs(I(vs))",
        "sin(V(a)) + cos(V(b)*I(vs)) + tan(V(a)/2)",
        "atan(V(a)*V(b)) + sinh(I(vs)) + cosh(V(b)) + tanh(2*V(a))",
        "min(V(a), V(b))*I(vs) + max(V(a)^2, V(b)^2)",
        "limit(V(a)*V(b), 0, 2) + limit(V(b), 3, 2)*I(vs) + limit(V(a), I(vs), V(b)/4)",
        "V(a) > V(b) ? V(a) : V(b)*I(vs)",
        "if(V(a)<1 && !(I(vs)>0), exp(V(b))*V(a), I(vs)^2)",
        "V(a)*sgn(I(vs))*(V(b)>=1) + (I(vs)<0 || V(a)>2)*V(b)^2",
        "V(a,b)^2 + time*V(b)*I(vs)",
        "table(V(a)*V(b), 0,0, 0.9,2, 1,k, 5,-1) * pwl(I(vs), 0,1, 1,3)",
        "table(V(a)^2, 0.6,1, 1,2)*V(b) + pwl(V(b), 0,0, 1,1, 1,5, 2,9)*I(vs)",
    ] {
        let tangent = at(source, &inputs).unwrap();
        assert_eq!(tangent.slopes.len(), 3, "{source}");
        for (index, slope) in tangent.slopes.into_iter().enumerate() {
            let expected = difference(source, &inputs, index);
            assert!(
                (slope - expected).abs() <= 1e-9 * (1.0 + expected.abs()),
                "{source}, input {index}: {slope} against {expected}"
            );
        }
    }
}

#[test]
fn values_and_slopes_have_their_closed_forms() {
    for (source, input, value, slope) in [
        ("V(a)*V(a)", 3.0, 9.0, 6.0),
        ("V(a)^2", -3.0, 9.0, -6.0),
        ("V(a)^-2", -2.0, 0.25, 0.25),
        ("V(a)^1*V(a)", -2.0, 4.0, -4.0),
        ("V(a)^1", 0.0, 0.0, 1.0),
        ("V(a)^0*V(a)^2", -1.0, 1.0, -2.0),
        ("1/V(a)", 4.0, 0.25, -0.0625),
        ("sqrt(V(a))", 4.0, 2.0, 0.25),
        ("abs(V(a))", 0.0, 0.0, 0.0),
        ("abs(V(a))", -2.0, 2.0, -1.0),
        ("sgn(V(a))*V(a)^2", 0.0, 0.0, 0.0),
        ("sgn(V(a))*V(a)^2", -2.0, -4.0, 4.0),
        ("limit(V(a),-1,1)*V(a)", 5.0, 5.0, 1.0),
        ("limit(V(a),1,-1)*V(a)", -5.0, 5.0, -1.0),
        ("V(a)>1 ? 5 : 2", 1.0, 2.0, 0.0),
        ("table(V(a),0,0,1,10,2,12)*V(a)", 1.0, 10.0, 12.0),
        ("table(V(a),0,0,1,10,2,12)*V(a)", 2.0, 24.0, 12.0),
        ("table(V(a),0,0,1,10,2,12)*V(a)", -1.0, 0.0, 0.0),
        ("pwl(V(a),0,0,1,10,2,12)*V(a)", 2.0, 24.0, 16.0),
        ("pwl(V(a),0,0,1,10,2,12)*V(a)", -1.0, 10.0, -20.0),
        ("V(a)>=1 ? 5 : 2", 1.0, 5.0, 0.0),
        ("V(a)>0 ? ln(V(a)) : 0", -1.0, 0.0, 0.0),
        ("V(a)==2", 2.0, 1.0, 0.0),
        ("V(a)<>2", 2.0, 0.0, 0.0),
        ("V(a)!=2", 3.0, 1.0, 0.0),
        // Constant operands keep the sign that they have in parameters.
        ("(-2)^3*V(a)^2", 1.0, -8.0, -16.0),
        ("pwr(2,k)*V(a)^2", 1.0, 8.0, 16.0),
    ] {
        let tangent = at(source, &[input]).unwrap();
        assert_eq!(tangent.value, value, "{source}");
        assert_eq!(tangent.slopes, [slope], "{source}");
    }
}

#[test]
fn conditions_bind_as_in_ngspice() {
    for (source, expected) in [
        ("V(a)>0 && V(a)>9 || V(a)>1", 1.0),
        ("V(a)>1 || V(a)>9 && V(a)>9", 1.0),
        ("V(a)>1 ? V(a)>9 ? 1 : 2 : 3", 2.0),
        ("V(a)>9 ? 1 : V(a)>1 ? 2 : 3", 2.0),
        ("!V(a) > -1", 1.0),
        ("-V(a) > -3", 1.0),
        ("V(a)+1 > V(a)*1.2 ? 4 : 5", 4.0),
        ("{V(a)>1} * 3", 3.0),
    ] {
        assert_eq!(at(source, &[2.0]).unwrap().value, expected, "{source}");
    }
    for source in [
        "V(a)>0>1",
        "V(a)>0==V(a)>1",
        "V(a)=1",
        "V(a)&1",
        "V(a)|1",
        "V(a)>",
        "V(a)>1 ? 2",
        "V(a)>1 ? : 2",
        "V(a) ? 1 : ",
    ] {
        assert!(parse_behavioral_expr(source).is_none(), "{source}");
    }
}

#[test]
fn a_fault_tells_a_bad_trial_from_a_bad_expression() {
    for (source, input, message) in [
        ("ln(V(a))", 0.0, "function 'LN' has no value at 0e0"),
        ("log10(V(a))", -1.0, "function 'LOG10' has no value at -1e0"),
        ("sqrt(V(a))", -4.0, "function 'SQRT' has no value at -4e0"),
        ("1/V(a)", 0.0, "division by zero"),
        ("V(a)^-1", 0.0, "division by zero"),
        ("V(a)^3", -2.0, "negative base"),
        ("V(a)^0.5", -2.0, "negative base"),
        ("V(a)^V(a)", -1.0, "negative base"),
        ("2^V(a)*(0-2)^V(a)", 2.0, "negative base"),
        ("exp(V(a))", 1e4, "function 'EXP' is too large"),
        ("V(a)*V(a)", 1e200, "too large"),
    ] {
        match at(source, &[input]) {
            Err(Fault::Domain(text)) => assert!(text.contains(message), "{source}: {text}"),
            other => panic!("{source}: {other:?}"),
        }
    }
    for (source, name) in [
        ("pwr(V(a),2)", "'PWR'"),
        ("pwrs(V(a),2)", "'PWRS'"),
        ("atan2(V(a),2)", "'ATAN2'"),
        ("pi(V(a))", "'PI'"),
    ] {
        let expression = parse_behavioral_expr(source).unwrap();
        assert!(refused_function(&expression).unwrap().1.contains(name));
        assert!(matches!(at(source, &[1.0]), Err(Fault::Invalid(text)) if text.contains(name)));
    }
}

#[test]
fn an_infinite_slope_stays_visible() {
    assert_eq!(at("sqrt(V(a))", &[0.0]).unwrap().slopes, [f64::INFINITY]);
    assert_eq!(at("V(a)^0.5", &[0.0]).unwrap().slopes, [f64::INFINITY]);
    assert_eq!(at("V(a)*sqrt(V(a))", &[0.0]).unwrap().slopes, [0.0]);
    assert_eq!(at("V(a)^1.5", &[0.0]).unwrap().slopes, [0.0]);
}

#[test]
fn a_varying_exponent_of_one_is_no_first_power() {
    // The base keeps its sign for a constant exponent only.
    let error = at("V(a)^V(b)", &[-2.0, 1.0]);
    assert!(matches!(error, Err(Fault::Domain(text)) if text.contains("negative base")));
    let tangent = at("V(a)^V(b)", &[2.0, 1.0]).unwrap();
    assert_eq!(tangent.value, 2.0);
    assert_eq!(tangent.slopes, [1.0, 2.0 * 2f64.ln()]);
}

#[test]
fn a_tiny_negative_base_is_zero_for_odd_powers_only() {
    let tangent = at("V(a)^3", &[-1e-9]).unwrap();
    assert!(tangent.value.abs() < 1e-26 && tangent.slopes[0] >= 0.0);
    assert!(at("V(a)^3", &[-1e-5]).is_err());
    assert!(at("V(a)^1.5", &[-1e-9]).is_err());
}
