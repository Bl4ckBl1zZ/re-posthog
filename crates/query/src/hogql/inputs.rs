//! Values for the placeholders of a query, such as `{variables.country}`.

use std::collections::BTreeMap;

use super::ast::{Expr, ExprKind, Query};
use super::build;
use super::error::{Error, Result};

/// What placeholders stand for, by their path: `variables.country`. They become
/// parts of the tree and never text, so no value can change the query.
///
/// `{filters}` is not one of these. It depends on the table, so the compiler puts
/// it in.
#[derive(Debug, Clone, Default)]
pub struct Inputs(pub BTreeMap<String, Input>);

#[derive(Debug, Clone)]
pub enum Input {
    Value(Expr),
    /// A limit that is not set, such as `{filters.dateRange.from}` for all time:
    /// comparisons with it are true.
    NoLimit,
}

impl Inputs {
    pub fn set(&mut self, path: impl Into<String>, value: Expr) {
        self.0.insert(path.into(), Input::Value(value));
    }

    pub fn apply(&self, query: &mut Query) -> Result<()> {
        let no_limit = |expr: &Expr| match &expr.kind {
            ExprKind::Placeholder(path) => {
                matches!(self.0.get(&path.join(".")), Some(Input::NoLimit))
            }
            _ => false,
        };
        // Compiled as a whole later.
        let later = |path: &[String]| match path {
            [name] => name == "filters",
            [name, previous] => name == "filters" && previous == "previous",
            _ => false,
        };
        query.visit_mut(&mut |expr| {
            match &expr.kind {
                ExprKind::Compare { left, right, .. } if no_limit(left) || no_limit(right) => {
                    expr.kind = build::and([]).kind;
                }
                ExprKind::Placeholder(path) if !later(path) => {
                    let path = path.join(".");
                    match self.0.get(&path) {
                        Some(Input::Value(value)) => expr.kind = value.kind.clone(),
                        // The comparison around it comes next.
                        Some(Input::NoLimit) => {}
                        None => {
                            let error = Error::new(
                                format!("Nothing is given for `{{{path}}}`."),
                                expr.span,
                            );
                            let known = self.0.keys().map(String::as_str);
                            return Err(error.did_you_mean(&path, known.chain(["filters"])));
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }
}
