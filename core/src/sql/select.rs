//! SELECT: tables and joins, WHERE, GROUP BY with aggregates, ORDER BY, LIMIT.

use serde_json::{json, Map, Value};
use sqlparser::ast::{
    BinaryOperator, Distinct, Expr, Function, FunctionArg, FunctionArgExpr, FunctionArguments, GroupByExpr,
    Join, JoinConstraint, JoinOperator, LimitClause, ObjectName, ObjectNamePart, OrderByKind,
    OrderBySort, Query, Select, SelectItem, SetExpr, Statement, TableFactor,
};

use super::expr::{self, Binder, Column, Scope};
use super::{baseline, baseline_query, ensure_plain, unsupported, Plan};
use crate::error::{DbError, DbResult};

/// What one item of the SELECT list asks for.
enum Item {
    Wildcard,
    Column { path: String, key: String, aliased: bool },
    Aggregate(Value),
}

pub fn plan(query: &Query, binder: &Binder) -> DbResult<Plan> {
    check_query(query)?;
    let SetExpr::Select(select) = &*query.body else {
        return Err(unsupported("set operations, VALUES and subqueries"));
    };
    let distinct = check_select(select)?;

    let [from] = select.from.as_slice() else {
        return Err(unsupported("FROM must name exactly one table (join with JOIN)"));
    };
    let (collection, qualifier) = table(&from.relation)?;
    let mut scope = Scope::new(qualifier);
    let joins = from
        .joins
        .iter()
        .map(|join| join_clause(join, &mut scope))
        .collect::<DbResult<Vec<_>>>()?;

    let items = select
        .projection
        .iter()
        .map(|item| select_item(item, &scope))
        .collect::<DbResult<Vec<_>>>()?;
    let group = group_fields(&select.group_by, &scope)?;

    let mut spec = Map::new();
    spec.insert("collection".into(), collection.into());
    if !joins.is_empty() {
        spec.insert("joins".into(), joins.into());
    }
    if let Some(filter) = &select.selection {
        spec.insert("filters".into(), json!([expr::condition(filter, &scope, binder)?]));
    }
    output(&items, group, &mut spec)?;
    if distinct {
        if spec.contains_key("aggregate") || spec.contains_key("group_by") {
            return Err(unsupported("DISTINCT together with GROUP BY or aggregates"));
        }
        spec.insert("distinct".into(), true.into());
    }
    if let Some(order) = order_by(query, &items, &scope)? {
        spec.insert("order_by".into(), order);
    }
    limit(query, binder, &mut spec)?;
    Ok(Plan::Query(Value::Object(spec)))
}

/// Refuse the parts of a query the translator does not read.
fn check_query(query: &Query) -> DbResult<()> {
    if query.with.is_some() {
        return Err(unsupported("WITH"));
    }
    let plain = baseline_query()?;
    let mut probe = query.clone();
    probe.body = plain.body.clone();
    probe.order_by = None;
    probe.limit_clause = None;
    ensure_plain(&probe, &plain, "FETCH, FOR UPDATE, SETTINGS, FORMAT or pipe operators")
}

/// Refuse what the translator does not read. Returns whether the query is `DISTINCT`.
fn check_select(select: &Select) -> DbResult<bool> {
    let distinct = match &select.distinct {
        None | Some(Distinct::All) => false,
        Some(Distinct::Distinct) => true,
        Some(Distinct::On(_)) => return Err(unsupported("DISTINCT ON")),
    };
    if select.having.is_some() {
        return Err(unsupported("HAVING"));
    }
    let Statement::Query(plain) = baseline("SELECT 1")? else {
        return Err(DbError::Internal("Baseline SELECT is not a query".into()));
    };
    let SetExpr::Select(plain) = *plain.body else {
        return Err(DbError::Internal("Baseline SELECT is not a select".into()));
    };
    let mut probe = select.clone();
    probe.projection = plain.projection.clone();
    probe.from = plain.from.clone();
    probe.selection = None;
    probe.group_by = plain.group_by.clone();
    probe.distinct = None;
    ensure_plain(&probe, &plain, "clauses such as TOP, INTO, QUALIFY or window definitions")?;
    Ok(distinct)
}

/// The collection a table reference names and the name its columns are qualified with.
pub fn table(relation: &TableFactor) -> DbResult<(String, String)> {
    let TableFactor::Table { name, alias, .. } = relation else {
        return Err(unsupported("FROM and JOIN must name a table (no subqueries or functions)"));
    };
    let Statement::Query(plain) = baseline("SELECT 1 FROM t")? else {
        return Err(DbError::Internal("Baseline SELECT is not a query".into()));
    };
    let SetExpr::Select(plain) = *plain.body else {
        return Err(DbError::Internal("Baseline SELECT is not a select".into()));
    };
    let plain = plain.from[0].relation.clone();
    let mut probe = relation.clone();
    if let (
        TableFactor::Table { name: probe_name, alias: probe_alias, .. },
        TableFactor::Table { name: plain_name, .. },
    ) = (&mut probe, &plain)
    {
        *probe_name = plain_name.clone();
        *probe_alias = None;
    }
    ensure_plain(&probe, &plain, "table hints, partitions or other table options")?;

    let collection = object_name(name)?;
    match alias {
        Some(alias) if !alias.columns.is_empty() => Err(unsupported("column lists in table aliases")),
        Some(alias) => Ok((collection, alias.name.value.clone())),
        None => Ok((collection.clone(), collection)),
    }
}

/// A name made of one identifier.
pub fn object_name(name: &ObjectName) -> DbResult<String> {
    match name.0.as_slice() {
        [ObjectNamePart::Identifier(ident)] => Ok(ident.value.clone()),
        _ => Err(unsupported(format!("the name `{}`: use a plain collection name", name))),
    }
}

fn join_clause(join: &Join, scope: &mut Scope) -> DbResult<Value> {
    if join.global {
        return Err(unsupported("GLOBAL joins"));
    }
    let (kind, constraint) = match &join.join_operator {
        JoinOperator::Join(constraint) | JoinOperator::Inner(constraint) => ("inner", constraint),
        JoinOperator::Left(constraint) | JoinOperator::LeftOuter(constraint) => ("left", constraint),
        _ => return Err(unsupported("joins other than JOIN, INNER JOIN and LEFT JOIN")),
    };
    let (collection, qualifier) = table(&join.relation)?;
    let joined = scope.join(qualifier)?;

    let JoinConstraint::On(Expr::BinaryOp { left, op: BinaryOperator::Eq, right }) = constraint
    else {
        return Err(unsupported("joins without `ON <column> = <column>`"));
    };
    let (left, right) = (scope.resolve(left)?, scope.resolve(right)?);
    let (existing, joined_column) = match (left.table == Some(joined), right.table == Some(joined)) {
        (false, true) => (left, right),
        (true, false) => (right, left),
        _ => {
            return Err(unsupported(
                "ON must compare a column of the joined table with a column of another table",
            ))
        }
    };

    Ok(json!({
        "collection": collection,
        "join_type": kind,
        "left_field": scope.field(&existing),
        "right_field": joined_column.path,
        "prefix": scope.prefix(joined),
    }))
}

fn select_item(item: &SelectItem, scope: &Scope) -> DbResult<Item> {
    match item {
        SelectItem::Wildcard(options) => {
            let Statement::Query(plain) = baseline("SELECT *")? else {
                return Err(DbError::Internal("Baseline SELECT is not a query".into()));
            };
            let SetExpr::Select(plain) = *plain.body else {
                return Err(DbError::Internal("Baseline SELECT is not a select".into()));
            };
            match &plain.projection[..] {
                [SelectItem::Wildcard(plain_options)] => {
                    ensure_plain(options, plain_options, "`*` with EXCLUDE, ILIKE, REPLACE or RENAME")?
                }
                _ => return Err(DbError::Internal("Baseline wildcard missing".into())),
            }
            Ok(Item::Wildcard)
        }
        SelectItem::UnnamedExpr(expr) => expression_item(expr, None, scope),
        SelectItem::ExprWithAlias { expr, alias } => {
            expression_item(expr, Some(alias.value.clone()), scope)
        }
        _ => Err(unsupported("`table.*` and several aliases for one column")),
    }
}

fn expression_item(expr: &Expr, alias: Option<String>, scope: &Scope) -> DbResult<Item> {
    match expr {
        Expr::Identifier(_) | Expr::CompoundIdentifier(_) => {
            let column = scope.resolve(expr)?;
            Ok(Item::Column {
                path: scope.field(&column),
                aliased: alias.is_some(),
                key: alias.unwrap_or(column.path),
            })
        }
        Expr::Function(function) => aggregate(function, alias, scope).map(Item::Aggregate),
        other => Err(unsupported(format!(
            "`{}` in the SELECT list: only columns and aggregates",
            other
        ))),
    }
}

fn aggregate(function: &Function, alias: Option<String>, scope: &Scope) -> DbResult<Value> {
    let name = object_name(&function.name)?.to_lowercase();
    if !["count", "sum", "avg", "min", "max"].contains(&name.as_str()) {
        return Err(unsupported(format!("the function `{}`", name)));
    }

    let Statement::Query(plain) = baseline("SELECT count(*)")? else {
        return Err(DbError::Internal("Baseline SELECT is not a query".into()));
    };
    let SetExpr::Select(plain) = *plain.body else {
        return Err(DbError::Internal("Baseline SELECT is not a select".into()));
    };
    let [SelectItem::UnnamedExpr(Expr::Function(plain))] = &plain.projection[..] else {
        return Err(DbError::Internal("Baseline aggregate missing".into()));
    };
    let mut probe = function.clone();
    probe.name = plain.name.clone();
    probe.args = plain.args.clone();
    ensure_plain(&probe, plain, "DISTINCT, FILTER, OVER and other options of aggregates")?;

    let FunctionArguments::List(arguments) = &function.args else {
        return Err(unsupported(format!("`{}` without arguments", name)));
    };
    if arguments.duplicate_treatment.is_some() || !arguments.clauses.is_empty() {
        return Err(unsupported("DISTINCT and other clauses inside aggregates"));
    }
    let field = match arguments.args.as_slice() {
        [FunctionArg::Unnamed(FunctionArgExpr::Wildcard)] if name == "count" => None,
        [FunctionArg::Unnamed(FunctionArgExpr::Wildcard)] => {
            return Err(unsupported(format!("`{}(*)`", name)))
        }
        [FunctionArg::Unnamed(FunctionArgExpr::Expr(column))] if name != "count" => {
            Some(scope.field_of(column)?)
        }
        [FunctionArg::Unnamed(FunctionArgExpr::Expr(_))] => {
            return Err(unsupported("COUNT(column): use COUNT(*)"))
        }
        _ => return Err(unsupported(format!("`{}` needs exactly one argument", name))),
    };

    let mut aggregation = Map::new();
    aggregation.insert("function".into(), name.into());
    if let Some(field) = field {
        aggregation.insert("field".into(), field.into());
    }
    if let Some(alias) = alias {
        aggregation.insert("alias".into(), alias.into());
    }
    Ok(Value::Object(aggregation))
}

fn group_fields(group_by: &GroupByExpr, scope: &Scope) -> DbResult<Vec<String>> {
    match group_by {
        GroupByExpr::Expressions(columns, modifiers) if modifiers.is_empty() => {
            columns.iter().map(|column| scope.field_of(column)).collect()
        }
        _ => Err(unsupported("GROUP BY ALL and its modifiers")),
    }
}

/// Say what the query returns: the selected fields, or the aggregates and groups.
fn output(items: &[Item], group: Vec<String>, spec: &mut Map<String, Value>) -> DbResult<()> {
    let aggregates: Vec<Value> = items
        .iter()
        .filter_map(|item| match item {
            Item::Aggregate(aggregation) => Some(aggregation.clone()),
            _ => None,
        })
        .collect();

    if aggregates.is_empty() && group.is_empty() {
        return plain_output(items, spec);
    }

    let mut selected = Vec::new();
    for item in items {
        match item {
            Item::Wildcard => return Err(unsupported("`*` together with GROUP BY or aggregates")),
            Item::Column { aliased: true, .. } => {
                return Err(unsupported("an alias on a grouped column"))
            }
            Item::Column { path, .. } if !group.contains(path) => {
                return Err(unsupported(format!("the column `{}` must appear in GROUP BY", path)))
            }
            Item::Column { path, .. } => selected.push(path),
            Item::Aggregate(_) => {}
        }
    }
    if let Some(missing) = group.iter().find(|field| !selected.contains(field)) {
        return Err(unsupported(format!("GROUP BY `{}` without selecting it", missing)));
    }

    if group.is_empty() {
        spec.insert("aggregate".into(), aggregates.into());
    } else {
        spec.insert("group_by".into(), json!({ "fields": group, "aggregations": aggregates }));
    }
    Ok(())
}

fn plain_output(items: &[Item], spec: &mut Map<String, Value>) -> DbResult<()> {
    if let [Item::Wildcard] = items {
        return Ok(());
    }
    let mut keys: Vec<&String> = Vec::new();
    let mut fields = Vec::new();
    for item in items {
        let Item::Column { path, key, .. } = item else {
            return Err(unsupported("`*` together with other columns"));
        };
        if keys.contains(&key) {
            return Err(unsupported(format!("two columns named `{}`: give one an alias", key)));
        }
        keys.push(key);
        fields.push(if path == key { Value::from(key.as_str()) } else { json!({ "field": path, "as": key }) });
    }
    spec.insert("select".into(), fields.into());
    Ok(())
}

fn order_by(query: &Query, items: &[Item], scope: &Scope) -> DbResult<Option<Value>> {
    let Some(order) = &query.order_by else {
        return Ok(None);
    };
    if order.interpolate.is_some() {
        return Err(unsupported("ORDER BY ... INTERPOLATE"));
    }
    let OrderByKind::Expressions(keys) = &order.kind else {
        return Err(unsupported("ORDER BY ALL"));
    };

    let keys = keys
        .iter()
        .map(|key| {
            if key.options.nulls_first.is_some() || key.with_fill.is_some() {
                return Err(unsupported("NULLS FIRST, NULLS LAST and WITH FILL"));
            }
            let dir = match key.options.sort {
                None | Some(OrderBySort::Asc) => "asc",
                Some(OrderBySort::Desc) => "desc",
                Some(_) => return Err(unsupported("ORDER BY ... USING")),
            };
            Ok(json!({ "field": sort_field(&key.expr, items, scope)?, "dir": dir }))
        })
        .collect::<DbResult<Vec<_>>>()?;
    Ok(Some(Value::Array(keys)))
}

/// ORDER BY may name a column by its alias in the SELECT list.
fn sort_field(expr: &Expr, items: &[Item], scope: &Scope) -> DbResult<String> {
    if let Expr::Identifier(name) = expr {
        let aliased = items.iter().find_map(|item| match item {
            Item::Column { path, key, aliased: true } if *key == name.value => Some(path),
            _ => None,
        });
        if let Some(path) = aliased {
            return Ok(path.clone());
        }
    }
    let Column { .. } = scope.resolve(expr).map_err(|_| unsupported("ORDER BY expressions and positions: use a column"))?;
    scope.field_of(expr)
}

fn limit(query: &Query, binder: &Binder, spec: &mut Map<String, Value>) -> DbResult<()> {
    let (limit, offset) = match &query.limit_clause {
        None => return Ok(()),
        Some(LimitClause::LimitOffset { limit, offset, limit_by }) if limit_by.is_empty() => {
            (limit.as_ref(), offset.as_ref().map(|offset| &offset.value))
        }
        Some(LimitClause::OffsetCommaLimit { offset, limit }) => (Some(limit), Some(offset)),
        Some(_) => return Err(unsupported("LIMIT ... BY")),
    };
    for (name, expr) in [("limit", limit), ("offset", offset)] {
        if let Some(expr) = expr {
            let count = expr::value(expr, binder)?
                .as_u64()
                .ok_or_else(|| unsupported("LIMIT and OFFSET need a non-negative integer"))?;
            spec.insert(name.into(), count.into());
        }
    }
    Ok(())
}
