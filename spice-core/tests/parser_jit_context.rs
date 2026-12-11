use spice_core::parser::expression::EvalContext;
use spice_core::parser::JitEvalContext;
use std::collections::HashMap;

#[test]
fn jit_context_maps_eval_context_variables_and_params_by_index() {
    let ctx = EvalContext::new()
        .with_time(1.5)
        .with_node_voltage("out", 2.5)
        .with_branch_current("v1", 0.01)
        .with_param("gain", 4.0);
    let var_map = HashMap::from([("OUT".to_string(), 0), ("V1".to_string(), 1)]);
    let param_map = HashMap::from([("GAIN".to_string(), 0)]);

    let jit = JitEvalContext::from_eval_context(&ctx, &var_map, &param_map);

    assert_eq!(jit.time, 1.5);
    assert_eq!(jit.variables, vec![2.5, 0.01]);
    assert_eq!(jit.params, vec![4.0]);
}
