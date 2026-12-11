#[derive(Debug, Clone)]
pub struct ControlBlock {
    pub commands: Vec<ControlCommand>,
}

#[derive(Debug, Clone)]
pub enum ControlCommand {
    Print(String),
    Plot(String),
    Run,
    DC {
        source: String,
        start: f64,
        end: f64,
        step: f64,
    },
    Tran {
        stop_time: f64,
        time_step: f64,
    },
    AC {
        start: f64,
        end: f64,
        points: usize,
    },
    Quit,
    Let {
        var: String,
        expr: String,
    },
}

impl ControlBlock {
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
        }
    }

    pub fn parse_command(line: &str) -> Option<ControlCommand> {
        let trimmed = line.trim().to_uppercase();
        let parts: Vec<&str> = trimmed.split_whitespace().collect();

        if parts.is_empty() {
            return None;
        }

        match parts[0] {
            "RUN" => Some(ControlCommand::Run),
            "QUIT" | "Q" => Some(ControlCommand::Quit),
            "PRINT" | "P" => {
                if parts.len() > 1 {
                    Some(ControlCommand::Print(parts[1..].join(" ")))
                } else {
                    None
                }
            }
            "PLOT" | "PL" => {
                if parts.len() > 1 {
                    Some(ControlCommand::Plot(parts[1..].join(" ")))
                } else {
                    None
                }
            }
            "DC" | "DC Sweep" => {
                if parts.len() >= 5 {
                    let source = parts[1].to_string();
                    let start = parts[2].parse().ok()?;
                    let end = parts[3].parse().ok()?;
                    let step = parts[4].parse().ok()?;
                    Some(ControlCommand::DC {
                        source,
                        start,
                        end,
                        step,
                    })
                } else {
                    None
                }
            }
            "TRAN" | "TRANS" => {
                if parts.len() >= 3 {
                    let stop_time = parts[1].parse().ok()?;
                    let time_step = parts[2].parse().ok()?;
                    Some(ControlCommand::Tran {
                        stop_time,
                        time_step,
                    })
                } else {
                    None
                }
            }
            "AC" => {
                if parts.len() >= 4 {
                    let start = parts[1].parse().ok()?;
                    let end = parts[2].parse().ok()?;
                    let points = parts[3].parse().ok()?;
                    Some(ControlCommand::AC { start, end, points })
                } else {
                    None
                }
            }
            "LET" => {
                if parts.len() >= 3 {
                    let var = parts[1].to_string();
                    let expr = parts[2..].join(" ");
                    Some(ControlCommand::Let { var, expr })
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

impl Default for ControlBlock {
    fn default() -> Self {
        Self::new()
    }
}
