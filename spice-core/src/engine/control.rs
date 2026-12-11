use crate::parser::{ControlBlock, ControlCommand};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommandKind {
    Run,
    Quit,
    Print,
    Plot,
    Dc,
    Transient,
    Ac,
    Let,
}

impl ControlCommandKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Quit => "quit",
            Self::Print => "print",
            Self::Plot => "plot",
            Self::Dc => "dc",
            Self::Transient => "tran",
            Self::Ac => "ac",
            Self::Let => "let",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControlCommandView {
    pub kind: ControlCommandKind,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControlPlan {
    pub commands: Vec<ControlCommandView>,
}

impl ControlPlan {
    pub fn from_block(block: &ControlBlock) -> Self {
        Self {
            commands: block.commands.iter().map(command_view).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

fn command_view(command: &ControlCommand) -> ControlCommandView {
    match command {
        ControlCommand::Run => ControlCommandView {
            kind: ControlCommandKind::Run,
            command: "run".to_string(),
        },
        ControlCommand::Quit => ControlCommandView {
            kind: ControlCommandKind::Quit,
            command: "quit".to_string(),
        },
        ControlCommand::Print(expression) => ControlCommandView {
            kind: ControlCommandKind::Print,
            command: format!("print {expression}"),
        },
        ControlCommand::Plot(expression) => ControlCommandView {
            kind: ControlCommandKind::Plot,
            command: format!("plot {expression}"),
        },
        ControlCommand::DC {
            source,
            start,
            end,
            step,
        } => ControlCommandView {
            kind: ControlCommandKind::Dc,
            command: format!("dc {source} {start} {end} {step}"),
        },
        ControlCommand::Tran {
            stop_time,
            time_step,
        } => ControlCommandView {
            kind: ControlCommandKind::Transient,
            command: format!("tran {stop_time} {time_step}"),
        },
        ControlCommand::AC { start, end, points } => ControlCommandView {
            kind: ControlCommandKind::Ac,
            command: format!("ac {start} {end} {points}"),
        },
        ControlCommand::Let { var, expr } => ControlCommandView {
            kind: ControlCommandKind::Let,
            command: format!("let {var} {expr}"),
        },
    }
}
