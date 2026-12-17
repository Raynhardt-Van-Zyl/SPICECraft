use super::Expr;

/// Maximum expression tree depth, counting a leaf as one level. The parser also
/// limits nested syntax (including redundant parentheses) before descending.
pub const MAX_EXPRESSION_DEPTH: usize = 64;
/// Maximum number of nodes in one expression, including literals and operators.
pub const MAX_EXPRESSION_NODES: usize = 4096;

#[derive(Clone, Copy, Debug, thiserror::Error)]
pub enum ExpressionLimit {
    #[error("expression exceeds maximum depth of {MAX_EXPRESSION_DEPTH}")]
    Depth,
    #[error("expression exceeds maximum size of {MAX_EXPRESSION_NODES} nodes")]
    Size,
}

impl Expr {
    /// Check a manually constructed expression before recursive processing.
    pub fn check_limits(&self) -> Result<(), ExpressionLimit> {
        let mut pending = vec![(self, 1)];
        let mut nodes = 0;
        while let Some((expr, depth)) = pending.pop() {
            if depth > MAX_EXPRESSION_DEPTH {
                return Err(ExpressionLimit::Depth);
            }
            nodes += 1;
            if nodes > MAX_EXPRESSION_NODES {
                return Err(ExpressionLimit::Size);
            }
            pending.extend(expr.children().map(|child| (child, depth + 1)));
        }
        Ok(())
    }

    pub(super) fn children(&self) -> impl Iterator<Item = &Expr> {
        let children: [Option<&Expr>; 3] = match self {
            Self::Neg(a) | Self::Func(_, a) => [Some(a), None, None],
            Self::Add(a, b)
            | Self::Sub(a, b)
            | Self::Mul(a, b)
            | Self::Div(a, b)
            | Self::Pow(a, b)
            | Self::Func2(_, a, b) => [Some(a), Some(b), None],
            Self::Func3(_, a, b, c) => [Some(a), Some(b), Some(c)],
            Self::Number(_)
            | Self::Parameter(_)
            | Self::Var(_)
            | Self::VoltageAt(_)
            | Self::CurrentAt(_) => [None; 3],
        };
        children.into_iter().flatten()
    }

    fn detach_children(&mut self, pending: &mut Vec<Expr>) {
        let mut detach = |expr: &mut Expr| {
            if !matches!(
                expr,
                Self::Number(_)
                    | Self::Parameter(_)
                    | Self::Var(_)
                    | Self::VoltageAt(_)
                    | Self::CurrentAt(_)
            ) {
                pending.push(std::mem::replace(expr, Self::Number(0.0)));
            }
        };
        match self {
            Self::Neg(a) | Self::Func(_, a) => detach(a),
            Self::Add(a, b)
            | Self::Sub(a, b)
            | Self::Mul(a, b)
            | Self::Div(a, b)
            | Self::Pow(a, b)
            | Self::Func2(_, a, b) => {
                detach(a);
                detach(b);
            }
            Self::Func3(_, a, b, c) => {
                detach(a);
                detach(b);
                detach(c);
            }
            Self::Number(_)
            | Self::Parameter(_)
            | Self::Var(_)
            | Self::VoltageAt(_)
            | Self::CurrentAt(_) => {}
        }
    }
}

// Programmatic callers can build arbitrarily deep trees, including inputs rejected
// by check_limits. Leave only leaves for Rust's recursive Box drop glue.
impl Drop for Expr {
    fn drop(&mut self) {
        let mut pending = Vec::new();
        self.detach_children(&mut pending);
        while let Some(mut child) = pending.pop() {
            child.detach_children(&mut pending);
        }
    }
}

// Clone also serves infallible APIs (e.g. skipping JIT optimization on an
// unsupported tree). Visit children right-to-left so their copies pop in order.
impl Clone for Expr {
    fn clone(&self) -> Self {
        let mut stack = vec![(self, false)];
        let mut copies = Vec::new();
        while let Some((expr, visited)) = stack.pop() {
            if !visited {
                stack.push((expr, true));
                stack.extend(expr.children().map(|child| (child, false)));
                continue;
            }
            let mut child = || Box::new(copies.pop().expect("each child was visited"));
            let copy = match expr {
                Self::Number(value) => Self::Number(*value),
                Self::Parameter(name) => Self::Parameter(name.clone()),
                Self::Var(name) => Self::Var(name.clone()),
                Self::VoltageAt(name) => Self::VoltageAt(name.clone()),
                Self::CurrentAt(name) => Self::CurrentAt(name.clone()),
                Self::Neg(_) => Self::Neg(child()),
                Self::Add(..) => Self::Add(child(), child()),
                Self::Sub(..) => Self::Sub(child(), child()),
                Self::Mul(..) => Self::Mul(child(), child()),
                Self::Div(..) => Self::Div(child(), child()),
                Self::Pow(..) => Self::Pow(child(), child()),
                Self::Func(name, _) => Self::Func(name.clone(), child()),
                Self::Func2(name, ..) => Self::Func2(name.clone(), child(), child()),
                Self::Func3(name, ..) => Self::Func3(name.clone(), child(), child(), child()),
            };
            copies.push(copy);
        }
        copies.pop().expect("the root was visited")
    }
}
