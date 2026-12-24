use super::{PRELUDE, at, native};
use crate::syntax::ast::{Expr, ExprKind, Program, Stmt, StmtKind};

// Check even uncalled bodies. Track dependencies before any constant folding:
// an expression that is constant at one resolution may vary at the next.
pub fn validate(program: &Program) -> Result<(), String> {
    let mut scope = Scope(vec![
        ("SIZE", false),
        ("POS", true),
        ("PX", true),
        ("TIME", true),
    ]);
    scope.block(&PRELUDE)?;
    scope.block(&program.body)?;
    Ok(())
}

struct Scope<'a>(Vec<(&'a str, bool)>);

impl<'a> Scope<'a> {
    fn lookup(&self, name: &str) -> Option<bool> {
        self.0
            .iter()
            .rev()
            .find(|(n, _)| *n == name)
            .map(|(_, varies)| *varies)
    }

    fn block(&mut self, body: &'a [Stmt]) -> Result<bool, String> {
        let mut varies = false;
        for stmt in body {
            match &stmt.kind {
                StmtKind::Input {
                    name,
                    range,
                    default,
                } => {
                    let mut dependent = self.expr(default)?;
                    if let Some((lo, hi)) = range {
                        dependent |= self.expr(lo)? | self.expr(hi)?;
                    }
                    if dependent {
                        return Err(at(
                            "input ranges and defaults must be independent of PX, POS, TIME and other inputs",
                            stmt.pos,
                        ));
                    }
                    self.0.push((name, true));
                }
                StmtKind::Let { name, value } => {
                    let dependent = self.expr(value)?;
                    self.0.push((name, dependent));
                }
                StmtKind::Func { name, params, body } => {
                    let outer = self.0.len();
                    self.0.extend(params.iter().map(|p| (p.as_str(), false)));
                    let dependent = self.block(body)?;
                    self.0.truncate(outer);
                    self.0.push((name, dependent));
                }
                StmtKind::Return(expr) | StmtKind::Draw(expr) => varies |= self.expr(expr)?,
            }
        }
        Ok(varies)
    }

    fn expr(&mut self, expr: &'a Expr) -> Result<bool, String> {
        match &expr.kind {
            ExprKind::Num(_) | ExprKind::Rgba(_) => Ok(false),
            ExprKind::Name(name) => self
                .lookup(name)
                .ok_or_else(|| at(&format!("unknown name `{name}`"), expr.pos)),
            ExprKind::Negate(e) | ExprKind::Field { target: e, .. } => self.expr(e),
            ExprKind::Binary { left, right, .. } => Ok(self.expr(left)? | self.expr(right)?),
            ExprKind::Call { name, args } => {
                let mut varies = match self.lookup(name) {
                    Some(v) => v,
                    None if name == "dist" || native::known(name) => false,
                    None => return Err(at(&format!("unknown function `{name}`"), expr.pos)),
                };
                for arg in args {
                    varies |= self.expr(arg)?;
                }
                Ok(varies)
            }
            ExprKind::Lambda { param, body } => {
                self.0.push((param, false));
                let result = self.expr(body);
                self.0.pop();
                result
            }
        }
    }
}
