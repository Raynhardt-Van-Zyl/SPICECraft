use std::collections::HashMap;

impl<'a> super::NetlistParser<'a> {
    pub(crate) fn parse_assignments(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> Vec<(String, f64)> {
        parts
            .iter()
            .filter_map(|part| {
                let cleaned = part.trim_matches(|c| c == '(' || c == ')');
                let (key, value) = cleaned.split_once('=')?;
                Some((
                    key.trim().to_uppercase(),
                    Self::eval_param_value(value, params),
                ))
            })
            .collect()
    }

    pub(crate) fn parse_model_assignments(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> Vec<(String, f64)> {
        parts
            .iter()
            .flat_map(|part| part.split('('))
            .flat_map(|part| part.split(')'))
            .filter_map(|part| {
                let cleaned = part.trim();
                let (key, value) = cleaned.split_once('=')?;
                Some((
                    key.trim().to_uppercase(),
                    Self::eval_param_value(value.trim(), params),
                ))
            })
            .collect()
    }
}
