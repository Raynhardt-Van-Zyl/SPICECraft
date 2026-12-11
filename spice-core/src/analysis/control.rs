use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum ControlCommand {
    Run,
    Solve,
    Print(String),
    Plot(String),
    Write(String),
    Let(String, String),
    LetParam(String, String),
    Display,
    Status,
    Destroy,
    Quit,
    Echo(String),
    Set(String, Option<String>),
    Unset(String),
    Reset,
    Op,
    Dc(String),
    Ac(String),
    Tran(String),
    Noise(String),
    Fourier(String),
    Show(String),
    Alter(String, String),
    Delete(String),
    Breakpoint(String),
    Param(String, String),
    Func(String, String),
    If(String, String),
    Begin(String),
    End,
}

#[derive(Debug, Clone)]
pub struct ControlBlock {
    pub commands: Vec<ControlCommand>,
}

impl ControlBlock {
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
        }
    }

    pub fn parse(line: &str) -> Option<Self> {
        if line.trim().to_uppercase().starts_with(".CONTROL") {
            Some(Self::new())
        } else {
            None
        }
    }

    pub fn add_command(&mut self, command: ControlCommand) {
        self.commands.push(command);
    }
}

impl Default for ControlBlock {
    fn default() -> Self {
        Self::new()
    }
}

pub struct NutmegParser {
    pub variables: HashMap<String, f64>,
    pub vectors: HashMap<String, Vec<f64>>,
    pub functions: HashMap<String, String>,
}

impl NutmegParser {
    pub fn new() -> Self {
        Self {
            variables: HashMap::new(),
            vectors: HashMap::new(),
            functions: HashMap::new(),
        }
    }

    pub fn parse_command(&mut self, line: &str) -> Option<ControlCommand> {
        let upper = line.trim().to_uppercase();
        let _parts: Vec<&str> = line.split_whitespace().collect();

        if upper == "RUN" || upper == "RUN;" {
            return Some(ControlCommand::Run);
        }
        if upper == "SOLVE" || upper == "SOLVE;" {
            return Some(ControlCommand::Solve);
        }
        if upper.starts_with("PRINT ") || upper.starts_with("PRINT;") {
            let expr = line
                .strip_prefix("PRINT")
                .unwrap_or("")
                .trim()
                .trim_end_matches(';')
                .to_string();
            return Some(ControlCommand::Print(expr));
        }
        if upper.starts_with("PLOT ") || upper.starts_with("PLOT;") {
            let expr = line
                .strip_prefix("PLOT")
                .unwrap_or("")
                .trim()
                .trim_end_matches(';')
                .to_string();
            return Some(ControlCommand::Plot(expr));
        }
        if upper.starts_with("WRITE ") || upper.starts_with("WRITE;") {
            let expr = line
                .strip_prefix("WRITE")
                .unwrap_or("")
                .trim()
                .trim_end_matches(';')
                .to_string();
            return Some(ControlCommand::Write(expr));
        }
        if upper.starts_with("LET ") || upper.starts_with("LET;") {
            let rest = line
                .strip_prefix("LET")
                .unwrap_or("")
                .trim()
                .trim_end_matches(';');
            if let Some((var, expr)) = rest.split_once('=') {
                return Some(ControlCommand::Let(
                    var.trim().to_string(),
                    expr.trim().to_string(),
                ));
            }
        }
        if upper.starts_with("DISPLAY") || upper == "DISPLAY;" {
            return Some(ControlCommand::Display);
        }
        if upper == "STATUS" || upper == "STATUS;" {
            return Some(ControlCommand::Status);
        }
        if upper == "DESTROY" || upper == "DESTROY ALL" || upper == "DESTROY;" {
            return Some(ControlCommand::Destroy);
        }
        if upper == "QUIT" || upper == "QUIT;" {
            return Some(ControlCommand::Quit);
        }
        if upper.starts_with("ECHO ") {
            let msg = line.strip_prefix("ECHO").unwrap_or("").trim().to_string();
            return Some(ControlCommand::Echo(msg));
        }
        if upper.starts_with("SET ") {
            let rest = line.strip_prefix("SET").unwrap_or("").trim().to_string();
            let parts: Vec<&str> = rest.splitn(2, ' ').collect();
            let var = parts.get(0).unwrap_or(&"").to_string();
            let val = parts.get(1).map(|s| s.to_string());
            return Some(ControlCommand::Set(var, val));
        }
        if upper.starts_with("UNSET ") {
            let var = line.strip_prefix("UNSET").unwrap_or("").trim().to_string();
            return Some(ControlCommand::Unset(var));
        }
        if upper == "RESET" || upper == "RESET;" {
            return Some(ControlCommand::Reset);
        }
        if upper == "OP" || upper == "OP;" {
            return Some(ControlCommand::Op);
        }
        if upper.starts_with("DC ") {
            let rest = line.strip_prefix("DC").unwrap_or("").trim().to_string();
            return Some(ControlCommand::Dc(rest));
        }
        if upper.starts_with("AC ") {
            let rest = line.strip_prefix("AC").unwrap_or("").trim().to_string();
            return Some(ControlCommand::Ac(rest));
        }
        if upper.starts_with("TRAN ") {
            let rest = line.strip_prefix("TRAN").unwrap_or("").trim().to_string();
            return Some(ControlCommand::Tran(rest));
        }
        if upper.starts_with("NOISE ") {
            let rest = line.strip_prefix("NOISE").unwrap_or("").trim().to_string();
            return Some(ControlCommand::Noise(rest));
        }
        if upper.starts_with("FOURIER ") {
            let rest = line
                .strip_prefix("FOURIER")
                .unwrap_or("")
                .trim()
                .to_string();
            return Some(ControlCommand::Fourier(rest));
        }
        if upper.starts_with("SHOW ") {
            let rest = line.strip_prefix("SHOW").unwrap_or("").trim().to_string();
            return Some(ControlCommand::Show(rest));
        }
        if upper.starts_with("ALTER ") {
            let rest = line.strip_prefix("ALTER").unwrap_or("").trim().to_string();
            if let Some((device, value)) = rest.split_once('=') {
                return Some(ControlCommand::Alter(
                    device.trim().to_string(),
                    value.trim().to_string(),
                ));
            }
        }
        if upper.starts_with("DELETE ") {
            let rest = line.strip_prefix("DELETE").unwrap_or("").trim().to_string();
            return Some(ControlCommand::Delete(rest));
        }
        if upper.starts_with("BREAK") || upper.starts_with("BREAKPOINT") {
            let rest = line
                .replace("BREAKPOINT", "")
                .replace("BREAK", "")
                .trim()
                .to_string();
            return Some(ControlCommand::Breakpoint(rest));
        }
        if upper.starts_with("PARAM ") {
            let rest = line.strip_prefix("PARAM").unwrap_or("").trim().to_string();
            if let Some((name, val)) = rest.split_once('=') {
                return Some(ControlCommand::Param(
                    name.trim().to_string(),
                    val.trim().to_string(),
                ));
            }
        }
        if upper.starts_with("FUNC ") || upper.starts_with("FUNCTION ") {
            let rest = line
                .replace("FUNCTION", "")
                .replace("FUNC", "")
                .trim()
                .to_string();
            if let Some((name, expr)) = rest.split_once('(') {
                if let Some((params, _body)) = expr.split_once(')') {
                    return Some(ControlCommand::Func(
                        name.trim().to_string(),
                        format!("{}({})", name.trim(), params.trim()),
                    ));
                }
            }
        }
        if upper.starts_with("IF ") {
            let rest = line.strip_prefix("IF").unwrap_or("").trim().to_string();
            if let Some((cond, action)) = rest.split_once(' ') {
                return Some(ControlCommand::If(cond.to_string(), action.to_string()));
            }
        }
        if upper == "BEGIN" || upper == "BEGIN;" {
            return Some(ControlCommand::Begin("unnamed".to_string()));
        }
        if upper == "END" || upper == "END;" {
            return Some(ControlCommand::End);
        }
        None
    }

    pub fn let_variable(&mut self, name: &str, value: &str) -> Option<f64> {
        if let Ok(val) = value.parse::<f64>() {
            self.variables.insert(name.to_string(), val);
            return Some(val);
        }

        let expr_result = self.evaluate_expression(value);
        if let Some(result) = expr_result {
            self.variables.insert(name.to_string(), result);
        }
        expr_result
    }

    pub fn evaluate_expression(&self, expr: &str) -> Option<f64> {
        let expr = expr.trim();

        if let Ok(val) = expr.parse::<f64>() {
            return Some(val);
        }

        if let Some(&val) = self.variables.get(expr) {
            return Some(val);
        }

        let parts: Vec<&str> = expr.split_whitespace().collect();
        if parts.len() == 3 {
            let left = self.evaluate_expression(parts[0])?;
            let right = self.evaluate_expression(parts[2])?;
            match parts[1] {
                "+" => return Some(left + right),
                "-" => return Some(left - right),
                "*" => return Some(left * right),
                "/" => {
                    if right.abs() > 1e-30 {
                        return Some(left / right);
                    }
                }
                _ => {}
            }
        }

        None
    }

    pub fn set_vector(&mut self, name: &str, values: Vec<f64>) {
        self.vectors.insert(name.to_string(), values);
    }

    pub fn get_vector(&self, name: &str) -> Option<&Vec<f64>> {
        self.vectors.get(name)
    }

    pub fn define_function(&mut self, name: &str, definition: &str) {
        self.functions
            .insert(name.to_string(), definition.to_string());
    }
}

impl Default for NutmegParser {
    fn default() -> Self {
        Self::new()
    }
}

pub fn parse_control_block(lines: &[&str]) -> Option<ControlBlock> {
    let mut in_control = false;
    let mut block = ControlBlock::new();
    let mut parser = NutmegParser::new();

    for line in lines {
        let upper = line.trim().to_uppercase();
        if upper == ".CONTROL" {
            in_control = true;
            continue;
        }
        if upper == ".ENDC" || upper == ".ENDCONTROL" {
            in_control = false;
            break;
        }
        if in_control {
            if let Some(cmd) = parser.parse_command(line) {
                block.add_command(cmd);
            }
        }
    }

    if in_control {
        None
    } else {
        Some(block)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nutmeg_parser_print() {
        let mut parser = NutmegParser::new();
        let cmd = parser.parse_command("PRINT V(OUT)");
        assert!(cmd.is_some());
        if let ControlCommand::Print(expr) = cmd.unwrap() {
            assert_eq!(expr, "V(OUT)");
        }
    }

    #[test]
    fn test_nutmeg_parser_let() {
        let mut parser = NutmegParser::new();
        let cmd = parser.parse_command("LET R1 = 1k");
        assert!(cmd.is_some());
        if let ControlCommand::Let(var, expr) = cmd.unwrap() {
            assert_eq!(var, "R1");
            assert_eq!(expr, "1k");
        }
    }

    #[test]
    fn test_nutmeg_parser_set() {
        let mut parser = NutmegParser::new();
        let cmd = parser.parse_command("SET filetype=ascii");
        assert!(cmd.is_some());
        if let ControlCommand::Set(var, _val) = cmd.unwrap() {
            assert_eq!(var, "filetype=ascii");
        }
    }

    #[test]
    fn test_let_variable() {
        let mut parser = NutmegParser::new();
        parser.variables.insert("x".to_string(), 10.0);
        let result = parser.let_variable("y", "x * 2");
        assert!(result.is_some());
        assert_eq!(result.unwrap(), 20.0);
    }
}
