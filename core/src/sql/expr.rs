//! Columns, values, parameters and WHERE conditions.

use std::fmt::Display;

use serde_json::{json, Number, Value};
use sqlparser::ast::{BinaryOperator, Expr, InTarget, UnaryOperator, Value as SqlValue, ValueWithSpan};
use sqlparser::dialect::GenericDialect;
use sqlparser::tokenizer::{Location, Token, Tokenizer};

use super::unsupported;
use crate::error::{DbError, DbResult};

/// Gives each `?` of a statement its parameter. A placeholder is found by where
/// it sits in the text, so it does not matter in which order clauses are read.
pub struct Binder<'a> {
    params: &'a [Value],
    placeholders: Vec<Location>,
}

impl<'a> Binder<'a> {
    pub fn new(sql: &str, params: &'a [Value]) -> DbResult<Self> {
        let tokens = Tokenizer::new(&GenericDialect {}, sql)
            .tokenize_with_location()
            .map_err(|e| DbError::InvalidQuery(format!("SQL syntax error: {}", e)))?;

        let mut placeholders = Vec::new();
        for token in tokens {
            match token.token {
                Token::Placeholder(text) if text == "?" => placeholders.push(token.span.start),
                Token::Placeholder(text) => {
                    return Err(unsupported(format!("placeholder `{}`: use `?`", text)))
                }
                _ => {}
            }
        }
        if placeholders.len() != params.len() {
            return Err(DbError::InvalidArgument(format!(
                "The statement has {} placeholders but {} parameters were given",
                placeholders.len(),
                params.len()
            )));
        }
        Ok(Binder { params, placeholders })
    }

    fn bind(&self, at: Location) -> DbResult<Value> {
        self.placeholders
            .iter()
            .position(|placeholder| *placeholder == at)
            .map(|index| self.params[index].clone())
            .ok_or_else(|| DbError::Internal("Placeholder not found in the statement".into()))
    }
}

/// The tables of a statement, for resolving `table.column`. Columns of a joined
/// table live in the joined documents under `<qualifier>_<column>`.
pub struct Scope {
    tables: Vec<String>,
}

/// A column: the table it names, if it names one, and the path inside it.
pub struct Column {
    pub table: Option<usize>,
    pub path: String,
}

impl Scope {
    /// A scope with the table the statement reads from.
    pub fn new(qualifier: String) -> Self {
        Scope { tables: vec![qualifier] }
    }

    /// Add a joined table. Returns its position, or an error if its name or alias is already taken.
    pub fn join(&mut self, qualifier: String) -> DbResult<usize> {
        if self.tables.contains(&qualifier) {
            return Err(unsupported(format!("table `{}` twice: give each an alias", qualifier)));
        }
        self.tables.push(qualifier);
        Ok(self.tables.len() - 1)
    }

    /// Read a column reference. `a.b` is a column `b` of table `a` when `a`
    /// names a table of the statement, and a path into a nested object otherwise.
    pub fn resolve(&self, expr: &Expr) -> DbResult<Column> {
        match expr {
            Expr::Identifier(name) => Ok(Column { table: None, path: name.value.clone() }),
            Expr::CompoundIdentifier(parts) => {
                let names: Vec<&str> = parts.iter().map(|part| part.value.as_str()).collect();
                let table = self.tables.iter().position(|table| table == names[0]);
                Ok(match table {
                    Some(table) if names.len() > 1 => {
                        Column { table: Some(table), path: names[1..].join(".") }
                    }
                    _ => Column { table: None, path: names.join(".") },
                })
            }
            other => Err(unsupported(format!("`{}`: expected a column", other))),
        }
    }

    /// Where the column is in the documents the engine works on.
    pub fn field(&self, column: &Column) -> String {
        match column.table {
            Some(table) if table > 0 => format!("{}_{}", self.tables[table], column.path),
            _ => column.path.clone(),
        }
    }

    /// Where the column named by `expr` is in the documents the engine works on.
    pub fn field_of(&self, expr: &Expr) -> DbResult<String> {
        Ok(self.field(&self.resolve(expr)?))
    }

    /// The prefix the engine gives the fields of the joined table at `position`.
    pub fn prefix(&self, position: usize) -> String {
        format!("{}_", self.tables[position])
    }
}

enum Operand {
    Column(String),
    Value(Value),
}

fn operand(expr: &Expr, scope: &Scope, binder: &Binder) -> DbResult<Operand> {
    match expr {
        Expr::Identifier(_) | Expr::CompoundIdentifier(_) => {
            scope.field_of(expr).map(Operand::Column)
        }
        _ => value(expr, binder).map(Operand::Value),
    }
}

/// A literal or a parameter.
pub fn value(expr: &Expr, binder: &Binder) -> DbResult<Value> {
    match expr {
        Expr::Value(literal) => literal_value(literal, binder),
        Expr::Nested(inner) => value(inner, binder),
        Expr::UnaryOp { op: UnaryOperator::Minus, expr } => negate(value(expr, binder)?),
        Expr::UnaryOp { op: UnaryOperator::Plus, expr } => {
            let number = value(expr, binder)?;
            if number.is_number() { Ok(number) } else { Err(unsupported(format!("`+{}`", number))) }
        }
        other => Err(unsupported(format!("`{}`: expected a column or a value", other))),
    }
}

fn literal_value(literal: &ValueWithSpan, binder: &Binder) -> DbResult<Value> {
    match &literal.value {
        SqlValue::Number(text, _) => number(text),
        SqlValue::SingleQuotedString(text) => Ok(Value::String(text.clone())),
        SqlValue::Boolean(boolean) => Ok(Value::Bool(*boolean)),
        SqlValue::Null => Ok(Value::Null),
        SqlValue::Placeholder(_) => binder.bind(literal.span.start),
        other => Err(unsupported(format!("the value `{}`", other))),
    }
}

fn number(text: &str) -> DbResult<Value> {
    if let Ok(integer) = text.parse::<i64>() {
        return Ok(integer.into());
    }
    if let Ok(integer) = text.parse::<u64>() {
        return Ok(integer.into());
    }
    text.parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .map(Value::Number)
        .ok_or_else(|| unsupported(format!("the number `{}`", text)))
}

fn negate(value: Value) -> DbResult<Value> {
    let Value::Number(number) = &value else {
        return Err(unsupported(format!("`-{}`", value)));
    };
    if let Some(integer) = number.as_i64().and_then(i64::checked_neg) {
        return Ok(integer.into());
    }
    number
        .as_f64()
        .and_then(|float| Number::from_f64(-float))
        .map(Value::Number)
        .ok_or_else(|| unsupported(format!("`-{}`", value)))
}

/// A WHERE clause as an engine condition.
pub fn condition(expr: &Expr, scope: &Scope, binder: &Binder) -> DbResult<Value> {
    match expr {
        Expr::Nested(inner) => condition(inner, scope, binder),
        Expr::BinaryOp { left, op: BinaryOperator::And, right } => {
            Ok(json!({ "and": [condition(left, scope, binder)?, condition(right, scope, binder)?] }))
        }
        Expr::BinaryOp { left, op: BinaryOperator::Or, right } => {
            Ok(json!({ "or": [condition(left, scope, binder)?, condition(right, scope, binder)?] }))
        }
        Expr::UnaryOp { op: UnaryOperator::Not, expr } => {
            Ok(json!({ "not": condition(expr, scope, binder)? }))
        }
        Expr::BinaryOp { left, op, right } => comparison(left, op, right, scope, binder),
        Expr::IsNull(column) => Ok(leaf(scope.field_of(column)?, "=", Value::Null)),
        Expr::IsNotNull(column) => Ok(leaf(scope.field_of(column)?, "!=", Value::Null)),
        Expr::Between { expr, negated, low, high } => {
            let field = scope.field_of(expr)?;
            let range = json!([value(low, binder)?, value(high, binder)?]);
            Ok(negate_if(*negated, leaf(field, "between", range)))
        }
        Expr::In { expr, target: InTarget::List(list), negated, global: false } => {
            let field = scope.field_of(expr)?;
            let values = list
                .iter()
                .map(|item| match value(item, binder)? {
                    Value::Null => Err(unsupported("NULL in an IN list")),
                    value => Ok(value),
                })
                .collect::<DbResult<Vec<_>>>()?;
            Ok(leaf(field, if *negated { "not_in" } else { "in" }, Value::Array(values)))
        }
        Expr::Like { negated, any: false, expr, pattern, escape_char: None } => {
            let field = scope.field_of(expr)?;
            let Value::String(pattern) = value(pattern, binder)? else {
                return Err(unsupported("LIKE with a pattern that is not text"));
            };
            let (op, text) = like(&pattern)?;
            Ok(negate_if(*negated, leaf(field, op, Value::String(text))))
        }
        other => Err(unsupported(format!("the condition `{}`", other))),
    }
}

fn comparison(
    left: &Expr,
    op: &BinaryOperator,
    right: &Expr,
    scope: &Scope,
    binder: &Binder,
) -> DbResult<Value> {
    let op = match op {
        BinaryOperator::Eq => "=",
        BinaryOperator::NotEq => "!=",
        BinaryOperator::Gt => ">",
        BinaryOperator::Lt => "<",
        BinaryOperator::GtEq => ">=",
        BinaryOperator::LtEq => "<=",
        other => return Err(unsupported(format!("the operator `{}`", other))),
    };
    let (field, op, value) = match (operand(left, scope, binder)?, operand(right, scope, binder)?) {
        (Operand::Column(field), Operand::Value(value)) => (field, op, value),
        (Operand::Value(value), Operand::Column(field)) => (field, mirror(op), value),
        (Operand::Column(_), Operand::Column(_)) => {
            return Err(unsupported("comparing two columns"))
        }
        (Operand::Value(_), Operand::Value(_)) => return Err(unsupported("comparing two values")),
    };
    if value.is_null() {
        return Err(unsupported("comparing with NULL: use IS NULL or IS NOT NULL"));
    }
    Ok(leaf(field, op, value))
}

/// The operator that says the same with its operands swapped.
fn mirror(op: &'static str) -> &'static str {
    match op {
        ">" => "<",
        "<" => ">",
        ">=" => "<=",
        "<=" => ">=",
        same => same,
    }
}

/// A LIKE pattern as an engine operator. Only `%` at the ends is understood.
fn like(pattern: &str) -> DbResult<(&'static str, String)> {
    let (after_start, anywhere_before) = match pattern.strip_prefix('%') {
        Some(rest) => (rest, true),
        None => (pattern, false),
    };
    let (text, anywhere_after) = match after_start.strip_suffix('%') {
        Some(rest) => (rest, true),
        None => (after_start, false),
    };
    if text.contains(['%', '_']) {
        return Err(unsupported(format!(
            "the LIKE pattern `{}`: only `%` at the start or end is understood",
            pattern
        )));
    }
    let op = match (anywhere_before, anywhere_after) {
        (false, false) => "=",
        (false, true) => "starts_with",
        (true, false) => "ends_with",
        (true, true) => "contains",
    };
    Ok((op, text.to_string()))
}

fn leaf(field: impl Display, op: &str, value: Value) -> Value {
    json!({ "field": field.to_string(), "op": op, "value": value })
}

fn negate_if(negated: bool, condition: Value) -> Value {
    if negated { json!({ "not": condition }) } else { condition }
}
