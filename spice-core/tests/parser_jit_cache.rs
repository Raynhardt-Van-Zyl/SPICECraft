use spice_core::parser::expression::{EvalContext, Expr};
use spice_core::parser::JitExpressionCache;

#[test]
fn jit_cache_reuses_compiled_expression_and_evaluates_with_params() {
    let expr = Expr::Add(
        Box::new(Expr::Mul(
            Box::new(Expr::VoltageAt("out".into())),
            Box::new(Expr::Parameter("gain".into())),
        )),
        Box::new(Expr::Parameter("time".into())),
    );
    let ctx = EvalContext::new()
        .with_time(0.5)
        .with_node_voltage("out", 2.0)
        .with_param("gain", 3.0);
    let mut cache = JitExpressionCache::new();

    let first = cache.compile_and_evaluate(&expr, &ctx).unwrap();
    let second = cache.compile_and_evaluate(&expr, &ctx).unwrap();

    assert_eq!(first, 6.5);
    assert_eq!(second, 6.5);
    assert_eq!(cache.len(), 1);
    cache.clear();
    assert_eq!(cache.len(), 0);
}
