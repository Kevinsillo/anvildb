//! A subset of SQL on top of the engine.
//!
//! A statement is translated into the same JSON the protocol already speaks
//! (a query spec, a filter, documents) and run through the engine's public API,
//! as a wrapper would. Whatever the translator does not understand is an error,
//! never a guess. The supported subset is described in `docs/sql.md`.

mod expr;
mod select;
mod write;

use std::fmt::Display;

use serde_json::{json, Value};
use sqlparser::ast::{Query, Statement};
use sqlparser::dialect::GenericDialect;
use sqlparser::parser::Parser;

use crate::engine::Engine;
use crate::error::{DbError, DbResult};
use expr::Binder;

/// What a statement asks the engine to do, with every parameter already bound.
#[derive(Debug, PartialEq)]
enum Plan {
    Query(Value),
    Insert { collection: String, documents: Vec<Value> },
    Update { collection: String, filter: Value, document: Value },
    Delete { collection: String, filter: Value },
}

/// Run one SQL statement. `params` fill its `?` placeholders in order.
///
/// `SELECT` returns the rows; `INSERT` returns `{"affected", "ids"}`; `UPDATE`
/// and `DELETE` return `{"affected"}`.
pub fn execute(engine: &Engine, sql: &str, params: &[Value]) -> DbResult<Value> {
    run(engine, plan(sql, params)?)
}

fn plan(sql: &str, params: &[Value]) -> DbResult<Plan> {
    let binder = Binder::new(sql, params)?;
    match parse(sql)? {
        Statement::Query(query) => select::plan(&query, &binder),
        Statement::Insert(insert) => write::insert(&insert, &binder),
        Statement::Update(update) => write::update(&update, &binder),
        Statement::Delete(delete) => write::delete(&delete, &binder),
        _ => Err(unsupported("statements other than SELECT, INSERT, UPDATE and DELETE")),
    }
}

fn run(engine: &Engine, plan: Plan) -> DbResult<Value> {
    match plan {
        Plan::Query(spec) => engine.query(&spec.to_string()).map(Value::Array),
        Plan::Insert { collection, documents } => {
            let inserted = match documents.as_slice() {
                [document] => vec![engine.insert(&collection, &document.to_string())?],
                _ => engine.bulk_insert(&collection, &Value::Array(documents).to_string())?,
            };
            let ids: Vec<&Value> = inserted.iter().map(|document| &document["id"]).collect();
            Ok(json!({ "affected": inserted.len(), "ids": ids }))
        }
        Plan::Update { collection, filter, document } => {
            let affected =
                engine.update_where(&collection, &filter.to_string(), &document.to_string())?;
            Ok(json!({ "affected": affected }))
        }
        Plan::Delete { collection, filter } => {
            let affected = engine.delete_where(&collection, &filter.to_string())?;
            Ok(json!({ "affected": affected }))
        }
    }
}

fn parse(sql: &str) -> DbResult<Statement> {
    let mut statements = Parser::parse_sql(&GenericDialect {}, sql)
        .map_err(|e| DbError::InvalidQuery(format!("SQL syntax error: {}", e)))?;
    match (statements.pop(), statements.is_empty()) {
        (Some(statement), true) => Ok(statement),
        (None, _) => Err(DbError::InvalidQuery("The SQL statement is empty".into())),
        _ => Err(unsupported("more than one statement per call")),
    }
}

fn unsupported(what: impl Display) -> DbError {
    DbError::InvalidQuery(format!("Unsupported SQL: {}", what))
}

/// A plain statement of the same kind, to compare against. Whatever the
/// translator does not read from a statement must be what a plain one has, so a
/// clause it does not know (now or in a later version of the parser) is
/// refused instead of silently dropped.
fn baseline(sql: &str) -> DbResult<Statement> {
    Parser::parse_sql(&GenericDialect {}, sql)
        .ok()
        .and_then(|mut statements| statements.pop())
        .ok_or_else(|| DbError::Internal(format!("Invalid baseline SQL: {}", sql)))
}

fn baseline_query() -> DbResult<Query> {
    match baseline("SELECT 1")? {
        Statement::Query(query) => Ok(*query),
        _ => Err(DbError::Internal("Baseline SELECT is not a query".into())),
    }
}

/// Fail unless `probe`, a statement with the parts the translator reads put
/// back to the baseline's, equals `baseline`.
fn ensure_plain<T: PartialEq>(probe: &T, baseline: &T, what: &str) -> DbResult<()> {
    if probe == baseline {
        Ok(())
    } else {
        Err(unsupported(what))
    }
}

#[cfg(test)]
mod tests;
