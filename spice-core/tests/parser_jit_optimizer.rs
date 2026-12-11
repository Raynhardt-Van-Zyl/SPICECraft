use spice_core::parser::expression::Expr;
use spice_core::parser::JitOptimizer;

#[test]
fn jit_optimizer_constant_folds_arithmetic_and_functions() {
    let expr = Expr::Mul(
        Box::new(Expr::Add(
            Box::new(Expr::Number(2.0)),
            Box::new(Expr::Number(3.0)),
        )),
        Box::new(Expr::Func("SQRT".to_string(), Box::new(Expr::Number(4.0)))),
    );

    let optimized = JitOptimizer::new().optimize(&expr);

    assert!(matches!(optimized, Expr::Number(value) if (value - 10.0).abs() < 1e-12));
}

#[test]
fn jit_optimizer_preserves_variables_when_folding() {
    let expr = Expr::Add(Box::new(Expr::Var("x".into())), Box::new(Expr::Number(1.0)));
    let optimized = JitOptimizer::new().optimize(&expr);

    assert!(matches!(optimized, Expr::Add(_, _)));
}
