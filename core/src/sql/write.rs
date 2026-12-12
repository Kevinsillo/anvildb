//! INSERT, UPDATE and DELETE.

use serde_json::{json, Map, Value};
use sqlparser::ast::{
    Assignment, AssignmentTarget, Delete, Expr, FromTable, Insert, SetExpr, Statement, TableObject,
    TableWithJoins, Update,
};

use super::expr::{self, Binder, Scope};
use super::select::{object_name, table};
use super::{baseline, baseline_query, ensure_plain, unsupported, Plan};
use crate::error::{DbError, DbResult};

pub fn insert(insert: &Insert, binder: &Binder) -> DbResult<Plan> {
    let Statement::Insert(plain) = baseline("INSERT INTO t (a) VALUES (1)")? else {
        return Err(DbError::Internal("Baseline INSERT is not an insert".into()));
    };
    let mut probe = insert.clone();
    probe.into = plain.into;
    probe.table = plain.table.clone();
    probe.columns = plain.columns.clone();
    probe.source = plain.source.clone();
    ensure_plain(&probe, &plain, "INSERT options such as OR, ON CONFLICT, RETURNING or SET")?;

    let TableObject::TableName(name) = &insert.table else {
        return Err(unsupported("INSERT into anything but a collection"));
    };
    let collection = object_name(name)?;
    let columns = insert.columns.iter().map(object_name).collect::<DbResult<Vec<_>>>()?;
    if columns.is_empty() {
        return Err(unsupported("INSERT without a column list"));
    }
    if let Some(repeated) = columns.iter().enumerate().find(|(i, name)| columns[..*i].contains(name)) {
        return Err(unsupported(format!("the column `{}` twice", repeated.1)));
    }

    let rows = insert_rows(insert)?;
    let documents = rows
        .iter()
        .map(|row| {
            if row.len() != columns.len() {
                return Err(unsupported("a row with a different number of values than columns"));
            }
            let fields = columns
                .iter()
                .zip(row.iter())
                .map(|(column, value)| Ok((column.clone(), expr::value(value, binder)?)))
                .collect::<DbResult<Map<String, Value>>>()?;
            Ok(Value::Object(fields))
        })
        .collect::<DbResult<Vec<_>>>()?;
    Ok(Plan::Insert { collection, documents })
}

fn insert_rows(insert: &Insert) -> DbResult<Vec<&[Expr]>> {
    let Some(source) = &insert.source else {
        return Err(unsupported("INSERT without VALUES"));
    };
    let plain = baseline_query()?;
    let mut probe = (**source).clone();
    probe.body = plain.body.clone();
    ensure_plain(&probe, &plain, "ORDER BY, LIMIT or WITH in INSERT")?;

    match &*source.body {
        SetExpr::Values(values) => Ok(values.rows.iter().map(|row| row.content.as_slice()).collect()),
        _ => Err(unsupported("INSERT ... SELECT: only VALUES")),
    }
}

pub fn update(update: &Update, binder: &Binder) -> DbResult<Plan> {
    let Statement::Update(plain) = baseline("UPDATE t SET a = 1")? else {
        return Err(DbError::Internal("Baseline UPDATE is not an update".into()));
    };
    let mut probe = update.clone();
    probe.table = plain.table.clone();
    probe.assignments = plain.assignments.clone();
    probe.selection = None;
    ensure_plain(&probe, &plain, "UPDATE options such as FROM, RETURNING, ORDER BY or LIMIT")?;

    let (collection, scope) = single_table(&update.table)?;
    let document = assignments(&update.assignments, binder)?;
    let filter = filter(update.selection.as_ref(), "UPDATE", &scope, binder)?;
    Ok(Plan::Update { collection, filter, document })
}

pub fn delete(delete: &Delete, binder: &Binder) -> DbResult<Plan> {
    let Statement::Delete(plain) = baseline("DELETE FROM t")? else {
        return Err(DbError::Internal("Baseline DELETE is not a delete".into()));
    };
    let mut probe = delete.clone();
    probe.from = plain.from.clone();
    probe.selection = None;
    ensure_plain(&probe, &plain, "DELETE options such as USING, RETURNING, ORDER BY or LIMIT")?;

    let (FromTable::WithFromKeyword(tables) | FromTable::WithoutKeyword(tables)) = &delete.from;
    let [from] = tables.as_slice() else {
        return Err(unsupported("DELETE from more than one table"));
    };
    let (collection, scope) = single_table(from)?;
    let filter = filter(delete.selection.as_ref(), "DELETE", &scope, binder)?;
    Ok(Plan::Delete { collection, filter })
}

fn single_table(from: &TableWithJoins) -> DbResult<(String, Scope)> {
    if !from.joins.is_empty() {
        return Err(unsupported("JOIN in UPDATE and DELETE"));
    }
    let (collection, qualifier) = table(&from.relation)?;
    Ok((collection, Scope::new(qualifier)))
}

/// Changing or deleting every document takes an explicit condition, as in the engine.
fn filter(
    selection: Option<&Expr>,
    statement: &str,
    scope: &Scope,
    binder: &Binder,
) -> DbResult<Value> {
    let selection = selection
        .ok_or_else(|| unsupported(format!("{} without WHERE", statement)))?;
    expr::condition(selection, scope, binder)
}

fn assignments(assignments: &[Assignment], binder: &Binder) -> DbResult<Value> {
    let mut document = Map::new();
    for assignment in assignments {
        let AssignmentTarget::ColumnName(name) = &assignment.target else {
            return Err(unsupported("SET with several columns at once"));
        };
        let column = object_name(name)?;
        let value = expr::value(&assignment.value, binder)?;
        if document.insert(column.clone(), value).is_some() {
            return Err(unsupported(format!("SET the column `{}` twice", column)));
        }
    }
    Ok(json!(document))
}
