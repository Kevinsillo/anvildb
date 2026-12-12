use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::error::{DbError, DbResult};
use crate::query::builder::{
    AggregateFunction, Aggregation, Condition, Filter, GroupBy, JoinClause, JoinType, Op, OrderBy,
    QuerySpec, SelectField, SortDirection,
};

/// Execute a query against a set of documents.
pub fn execute_query(docs: &[Value], spec: &QuerySpec) -> DbResult<Vec<Value>> {
    let matching = docs.iter().filter(|doc| matches_conditions(doc, &spec.filters));
    if let (true, Some(limit)) = (keeps_document_order(spec), spec.limit) {
        // Nothing reorders or merges the rows, so the page is the first matches:
        // stop at the end of it and copy only what is returned.
        let page = matching.skip(spec.offset.unwrap_or(0)).take(limit).cloned().collect();
        return Ok(select_fields(page, spec));
    }
    Ok(shape_results(matching.cloned().collect(), spec))
}

/// The result is the matching documents as they are stored, without sorting,
/// grouping, aggregating or removing repeated rows.
fn keeps_document_order(spec: &QuerySpec) -> bool {
    spec.order_by.is_empty()
        && !spec.distinct
        && spec.group_by.is_none()
        && spec.aggregate.is_empty()
}

/// Turn the matching rows into the result: aggregate or group them, sort and
/// paginate whatever came out, and keep only the selected fields. With
/// `distinct`, repeated rows go before paginating, as in SQL.
fn shape_results(rows: Vec<Value>, spec: &QuerySpec) -> Vec<Value> {
    let mut results = match &spec.group_by {
        Some(group_by) => execute_group_by(&rows, group_by),
        None if !spec.aggregate.is_empty() => vec![execute_aggregations(&rows, &spec.aggregate)],
        None => rows,
    };

    sort_documents(&mut results, &spec.order_by);
    if spec.distinct {
        results = dedupe(select_fields(results, spec));
        paginate(&mut results, spec);
        return results;
    }
    paginate(&mut results, spec);
    select_fields(results, spec)
}

fn paginate(results: &mut Vec<Value>, spec: &QuerySpec) {
    results.drain(..spec.offset.unwrap_or(0).min(results.len()));
    if let Some(limit) = spec.limit {
        results.truncate(limit);
    }
}

fn select_fields(rows: Vec<Value>, spec: &QuerySpec) -> Vec<Value> {
    match &spec.select {
        Some(fields) => rows.iter().map(|doc| project(doc, fields)).collect(),
        None => rows,
    }
}

/// Keep the first of each group of equal rows. A missing field is `null` once
/// selected, so the two count as equal.
fn dedupe(rows: Vec<Value>) -> Vec<Value> {
    let mut seen = HashSet::new();
    rows.into_iter().filter(|row| seen.insert(row_key(row))).collect()
}

fn row_key(row: &Value) -> Vec<(String, String)> {
    match row {
        Value::Object(fields) => {
            fields.iter().map(|(name, value)| (name.clone(), distinct_key(value))).collect()
        }
        other => vec![(String::new(), distinct_key(other))],
    }
}

/// Numbers are equal when their values are (`30` and `30.0`), as in `values_equal`.
fn distinct_key(value: &Value) -> String {
    match value {
        Value::Number(number) => format!("n:{:?}", number.as_f64()),
        other => value_to_hash_key(other),
    }
}

/// Keep only `fields` of a document. A field the document lacks comes out `null`.
fn project(doc: &Value, fields: &[SelectField]) -> Value {
    let kept = fields
        .iter()
        .map(|field| {
            let value = field_value(doc, field.path()).cloned().unwrap_or(Value::Null);
            (field.name().to_string(), value)
        })
        .collect();
    Value::Object(kept)
}

/// Value of a field. `address.city` reaches into nested objects, but a key
/// literally named `address.city` takes precedence.
pub fn field_value<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    if let Some(value) = doc.get(path) {
        return Some(value);
    }
    if !path.contains('.') {
        return None;
    }
    path.split('.').try_fold(doc, |current, key| current.get(key))
}

/// Count documents matching all the given conditions.
pub fn count_matching(docs: &[Value], conditions: &[Condition]) -> usize {
    docs.iter()
        .filter(|doc| matches_conditions(doc, conditions))
        .count()
}

/// Check if a document meets all the conditions.
pub fn matches_conditions(doc: &Value, conditions: &[Condition]) -> bool {
    conditions.iter().all(|condition| matches_condition(doc, condition))
}

/// Conditions are two-valued: `not` also keeps documents that lack the field.
fn matches_condition(doc: &Value, condition: &Condition) -> bool {
    match condition {
        Condition::Compare(filter) => matches_filter(doc, filter),
        Condition::And(items) => items.iter().all(|item| matches_condition(doc, item)),
        Condition::Or(items) => items.iter().any(|item| matches_condition(doc, item)),
        Condition::Not(inner) => !matches_condition(doc, inner),
    }
}

/// Check if a document matches a single filter.
fn matches_filter(doc: &Value, filter: &Filter) -> bool {
    let field_val = field_value(doc, &filter.field);

    match filter.op {
        Op::Eq => match field_val {
            Some(v) => values_equal(v, &filter.value),
            None => filter.value.is_null(),
        },
        Op::Ne => match field_val {
            Some(v) => !values_equal(v, &filter.value),
            None => !filter.value.is_null(),
        },
        Op::Gt => match field_val {
            Some(v) => compare_values(v, &filter.value) == Some(std::cmp::Ordering::Greater),
            None => false,
        },
        Op::Lt => match field_val {
            Some(v) => compare_values(v, &filter.value) == Some(std::cmp::Ordering::Less),
            None => false,
        },
        Op::Ge => match field_val {
            Some(v) => matches!(
                compare_values(v, &filter.value),
                Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
            ),
            None => false,
        },
        Op::Le => match field_val {
            Some(v) => matches!(
                compare_values(v, &filter.value),
                Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
            ),
            None => false,
        },
        Op::Contains => match (field_val, &filter.value) {
            (Some(Value::String(haystack)), Value::String(needle)) => {
                haystack.contains(needle.as_str())
            }
            (Some(Value::Array(arr)), needle) => arr.iter().any(|v| values_equal(v, needle)),
            _ => false,
        },
        Op::StartsWith => match (field_val, &filter.value) {
            (Some(Value::String(text)), Value::String(prefix)) => text.starts_with(prefix.as_str()),
            _ => false,
        },
        Op::EndsWith => match (field_val, &filter.value) {
            (Some(Value::String(text)), Value::String(suffix)) => text.ends_with(suffix.as_str()),
            _ => false,
        },
        Op::Between => match (field_val, &filter.value) {
            (Some(v), Value::Array(range)) if range.len() == 2 => {
                matches!(
                    compare_values(v, &range[0]),
                    Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
                ) && matches!(
                    compare_values(v, &range[1]),
                    Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
                )
            }
            _ => false,
        },
        Op::In => match (field_val, &filter.value) {
            (Some(v), Value::Array(list)) => list.iter().any(|item| values_equal(v, item)),
            _ => false,
        },
        Op::NotIn => match (field_val, &filter.value) {
            (Some(v), Value::Array(list)) => !list.iter().any(|item| values_equal(v, item)),
            (None, Value::Array(_)) => true,
            _ => false,
        },
        // A field holding `null` exists; only a missing key does not.
        Op::Exists => filter.value.as_bool() == Some(field_val.is_some()),
    }
}

/// Compare two JSON values for equality.
fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => {
            // Compare numerically
            na.as_f64() == nb.as_f64()
        }
        _ => a == b,
    }
}

/// Compare two JSON values for ordering.
fn compare_values(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => {
            na.as_f64()?.partial_cmp(&nb.as_f64()?)
        }
        (Value::String(sa), Value::String(sb)) => Some(sa.cmp(sb)),
        _ => None,
    }
}

/// Execute a query that includes joins across multiple collections.
pub fn execute_join_query(
    primary_docs: &[Value],
    joins: &[JoinClause],
    collections: &HashMap<&str, &[Value]>,
    spec: &QuerySpec,
) -> DbResult<Vec<Value>> {
    // 1. Start with all primary docs (unfiltered — filters apply after joins)
    let mut results: Vec<Value> = primary_docs.to_vec();

    // 2. Apply each join sequentially
    for join in joins {
        let right_docs = collections
            .get(join.collection.as_str())
            .ok_or_else(|| DbError::CollectionNotFound(join.collection.clone()))?;

        let prefix = join
            .prefix
            .clone()
            .unwrap_or_else(|| format!("{}_", join.collection));

        results = hash_join(
            &results,
            right_docs,
            &join.left_field,
            &join.right_field,
            &prefix,
            join.join_type,
        );
    }

    // 3. Apply filters AFTER all joins (filters can reference joined fields)
    results.retain(|doc| matches_conditions(doc, &spec.filters));

    Ok(shape_results(results, spec))
}

/// Perform a hash join between left and right document sets.
fn hash_join(
    left: &[Value],
    right: &[Value],
    left_field: &str,
    right_field: &str,
    prefix: &str,
    join_type: JoinType,
) -> Vec<Value> {
    // Build hash index on the right side: right_field_value -> Vec<&Value>
    let mut index: HashMap<String, Vec<&Value>> = HashMap::new();
    for doc in right {
        if let Some(key) = join_key(doc, right_field) {
            index.entry(key).or_default().push(doc);
        }
    }

    let is_left_join = join_type == JoinType::Left;
    let mut output = Vec::new();

    for left_doc in left {
        let key = join_key(left_doc, left_field);
        let matches = key.as_ref().and_then(|k| index.get(k));

        match matches {
            Some(right_docs) => {
                for right_doc in right_docs {
                    output.push(merge_documents(left_doc, right_doc, prefix));
                }
            }
            None if is_left_join => {
                // LEFT JOIN: include left row without right fields
                output.push(left_doc.clone());
            }
            None => {
                // INNER JOIN: skip unmatched rows
            }
        }
    }

    output
}

/// Key a document joins on. As in SQL, a missing or null value joins nothing.
fn join_key(doc: &Value, field: &str) -> Option<String> {
    field_value(doc, field)
        .filter(|value| !value.is_null())
        .map(value_to_hash_key)
}

/// Convert a JSON value to a string key for hash-based lookups.
fn value_to_hash_key(val: &Value) -> String {
    match val {
        Value::String(s) => format!("s:{}", s),
        Value::Number(n) => format!("n:{}", n),
        Value::Bool(b) => format!("b:{}", b),
        other => format!("j:{}", other),
    }
}

/// Merge two documents: left fields stay as-is, right fields get the prefix.
fn merge_documents(left: &Value, right: &Value, prefix: &str) -> Value {
    let mut merged = left.clone();
    if let (Some(left_obj), Some(right_obj)) = (merged.as_object_mut(), right.as_object()) {
        for (key, value) in right_obj {
            let prefixed_key = format!("{}{}", prefix, key);
            left_obj.insert(prefixed_key, value.clone());
        }
    }
    merged
}

fn default_alias(agg: &Aggregation) -> String {
    format!("{}_{}", agg.function.name(), agg.field.as_deref().unwrap_or("*"))
}

/// Execute aggregations on a set of documents (no grouping).
/// Returns a single JSON object with the aggregation results.
fn execute_aggregations(docs: &[Value], aggregations: &[Aggregation]) -> Value {
    let mut result = serde_json::Map::new();

    for agg in aggregations {
        let alias = agg
            .alias
            .clone()
            .unwrap_or_else(|| default_alias(agg));

        let value = compute_aggregation(docs, agg.function, agg.field.as_deref());
        result.insert(alias, value);
    }

    Value::Object(result)
}

/// Execute group_by with aggregations.
/// Returns one JSON object per group, in order of first appearance.
fn execute_group_by(docs: &[Value], group_by: &GroupBy) -> Vec<Value> {
    let mut positions: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Vec<&Value>> = Vec::new();

    for doc in docs {
        let key = group_by
            .fields
            .iter()
            .map(|f| {
                field_value(doc, f)
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "null".to_string())
            })
            .collect::<Vec<_>>()
            .join("|");

        let position = *positions.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[position].push(doc);
    }

    let mut results = Vec::new();

    for group_docs in &groups {
        let mut row = serde_json::Map::new();

        // Add group_by field values from the first doc in the group
        if let Some(first) = group_docs.first() {
            for field in &group_by.fields {
                if let Some(val) = field_value(first, field) {
                    row.insert(field.clone(), val.clone());
                }
            }
        }

        // Compute aggregations for this group
        let owned_docs: Vec<Value> = group_docs.iter().map(|d| (*d).clone()).collect();
        for agg in &group_by.aggregations {
            let alias = agg.alias.clone().unwrap_or_else(|| default_alias(agg));
            let value = compute_aggregation(&owned_docs, agg.function, agg.field.as_deref());
            row.insert(alias, value);
        }

        results.push(Value::Object(row));
    }

    results
}

/// Compute a single aggregation function over a set of documents.
fn compute_aggregation(docs: &[Value], function: AggregateFunction, field: Option<&str>) -> Value {
    match function {
        AggregateFunction::Count => Value::Number(serde_json::Number::from(docs.len())),
        AggregateFunction::Sum => {
            let field = field.unwrap_or("");
            let sum: f64 = docs
                .iter()
                .filter_map(|d| field_value(d, field)?.as_f64())
                .sum();
            serde_json::Number::from_f64(sum)
                .map(Value::Number)
                .unwrap_or(Value::Null)
        }
        AggregateFunction::Avg => {
            let field = field.unwrap_or("");
            let values: Vec<f64> = docs
                .iter()
                .filter_map(|d| field_value(d, field)?.as_f64())
                .collect();
            if values.is_empty() {
                Value::Null
            } else {
                let avg = values.iter().sum::<f64>() / values.len() as f64;
                serde_json::Number::from_f64(avg)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            }
        }
        AggregateFunction::Min => {
            let field = field.unwrap_or("");
            docs.iter()
                .filter_map(|d| field_value(d, field))
                .min_by(|a, b| compare_values(a, b).unwrap_or(std::cmp::Ordering::Equal))
                .cloned()
                .unwrap_or(Value::Null)
        }
        AggregateFunction::Max => {
            let field = field.unwrap_or("");
            docs.iter()
                .filter_map(|d| field_value(d, field))
                .max_by(|a, b| compare_values(a, b).unwrap_or(std::cmp::Ordering::Equal))
                .cloned()
                .unwrap_or(Value::Null)
        }
    }
}

/// Sort documents by the keys in order, the first one deciding unless it ties.
/// A document lacking a field counts as its largest value.
fn sort_documents(docs: &mut [Value], order_by: &[OrderBy]) {
    docs.sort_by(|a, b| {
        order_by
            .iter()
            .map(|key| {
                let ord = match (field_value(a, &key.field), field_value(b, &key.field)) {
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (Some(va), Some(vb)) => {
                        compare_values(va, vb).unwrap_or(std::cmp::Ordering::Equal)
                    }
                };
                if key.dir == SortDirection::Asc {
                    ord
                } else {
                    ord.reverse()
                }
            })
            .find(|ord| ord.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn people() -> Vec<Value> {
        vec![
            json!({"id": "1", "name": "Ana", "age": 30, "city": "Madrid", "address": {"city": "Madrid", "zip": "28001"}}),
            json!({"id": "2", "name": "Beto", "age": 25, "city": "Lima", "address": {"city": "Lima"}}),
            json!({"id": "3", "name": "Anabel", "age": 30, "city": "Madrid"}),
            json!({"id": "4", "name": "Carla", "age": 41, "city": "Quito", "address": {"city": "Quito", "zip": "170"}}),
        ]
    }

    fn run(spec: Value) -> Vec<Value> {
        let spec = QuerySpec::from_json(&spec.to_string()).unwrap();
        execute_query(&people(), &spec).unwrap()
    }

    fn ids(rows: &[Value]) -> Vec<&str> {
        rows.iter().map(|row| row["id"].as_str().unwrap()).collect()
    }

    fn compare(field: &str, op: &str, value: Value) -> Value {
        json!({"field": field, "op": op, "value": value})
    }

    #[test]
    fn or_keeps_documents_meeting_any_condition() {
        let rows = run(json!({"collection": "p", "filters": [{"or": [
            compare("city", "=", json!("Lima")),
            compare("age", ">", json!(40)),
        ]}]}));

        assert_eq!(ids(&rows), ["2", "4"]);
    }

    #[test]
    fn and_not_and_listed_filters_combine() {
        let rows = run(json!({"collection": "p", "filters": [
            compare("city", "=", json!("Madrid")),
            {"not": compare("name", "=", json!("Ana"))},
        ]}));
        assert_eq!(ids(&rows), ["3"]);

        let rows = run(json!({"collection": "p", "filters": [{"or": [
            {"and": [compare("city", "=", json!("Madrid")), compare("age", ">=", json!(30))]},
            compare("city", "=", json!("Quito")),
        ]}]}));
        assert_eq!(ids(&rows), ["1", "3", "4"]);
    }

    #[test]
    fn exists_tells_a_missing_field_from_a_null_one() {
        let docs = vec![
            json!({"id": "1", "zip": "28001"}),
            json!({"id": "2", "zip": null}),
            json!({"id": "3"}),
            json!({"id": "4", "address": {"zip": "170"}}),
        ];
        let run = |filter: Value| {
            let spec = json!({"collection": "p", "filters": [filter]}).to_string();
            let rows = execute_query(&docs, &QuerySpec::from_json(&spec).unwrap()).unwrap();
            rows.iter().map(|row| row["id"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };

        assert_eq!(run(compare("zip", "exists", json!(true))), ["1", "2"]);
        assert_eq!(run(compare("zip", "exists", json!(false))), ["3", "4"]);
        assert_eq!(run(compare("address.zip", "exists", json!(true))), ["4"]);
        assert_eq!(run(json!({"not": compare("zip", "exists", json!(true))})), ["3", "4"]);
        // `= null` cannot tell them apart; `exists` can.
        assert_eq!(run(compare("zip", "=", json!(null))), ["2", "3", "4"]);
    }

    #[test]
    fn a_limit_without_sorting_gives_what_the_full_pipeline_would() {
        let docs = people();
        for select in [None, Some(json!(["name"]))] {
            for offset in [None, Some(0), Some(1), Some(3), Some(9)] {
                for limit in [0, 1, 2, 3, 10] {
                    let mut spec = json!({"collection": "p", "limit": limit,
                        "filters": [compare("age", ">=", json!(30))]});
                    if let Some(select) = &select {
                        spec["select"] = select.clone();
                    }
                    if let Some(offset) = offset {
                        spec["offset"] = json!(offset);
                    }
                    let spec = QuerySpec::from_json(&spec.to_string()).unwrap();

                    let every_match = docs.iter().filter(|doc| matches_conditions(doc, &spec.filters)).cloned().collect();

                    assert_eq!(
                        execute_query(&docs, &spec).unwrap(),
                        shape_results(every_match, &spec),
                        "select {select:?}, offset {offset:?}, limit {limit}"
                    );
                }
            }
        }
    }

    #[test]
    fn distinct_keeps_the_first_of_each_repeated_row() {
        let rows = run(json!({"collection": "p", "select": ["age"], "distinct": true}));
        assert_eq!(rows, [json!({"age": 30}), json!({"age": 25}), json!({"age": 41})]);

        let rows = run(json!({"collection": "p", "select": ["age", "city"], "distinct": true}));
        // Ana and Anabel share age and city: only a row differing in any selected field is kept.
        assert_eq!(rows, [
            json!({"age": 30, "city": "Madrid"}),
            json!({"age": 25, "city": "Lima"}),
            json!({"age": 41, "city": "Quito"}),
        ]);
    }

    #[test]
    fn distinct_sorts_by_fields_it_does_not_select_and_pages_afterwards() {
        let rows = run(json!({"collection": "p", "select": ["age"], "distinct": true,
                              "order_by": {"field": "name", "dir": "desc"}}));
        assert_eq!(rows, [json!({"age": 41}), json!({"age": 25}), json!({"age": 30})]);

        let rows = run(json!({"collection": "p", "select": ["age"], "distinct": true,
                              "order_by": {"field": "age"}, "limit": 2, "offset": 1}));
        assert_eq!(rows, [json!({"age": 30}), json!({"age": 41})]);
    }

    #[test]
    fn distinct_treats_a_missing_field_as_null() {
        let rows = run(json!({"collection": "p", "select": ["address.zip"], "distinct": true}));

        assert_eq!(rows, [json!({"address.zip": "28001"}), json!({"address.zip": null}), json!({"address.zip": "170"})]);
    }

    #[test]
    fn distinct_without_select_compares_whole_documents() {
        let docs = vec![json!({"a": 1}), json!({"a": 1}), json!({"b": 1})];
        let spec = QuerySpec::from_json(r#"{"collection":"p","distinct":true}"#).unwrap();

        assert_eq!(execute_query(&docs, &spec).unwrap(), [json!({"a": 1}), json!({"b": 1})]);
    }

    #[test]
    fn distinct_counts_an_integer_and_the_same_float_as_one_value() {
        let docs = vec![json!({"a": 30}), json!({"a": 30.0}), json!({"a": "30"})];
        let spec = QuerySpec::from_json(r#"{"collection":"p","select":["a"],"distinct":true}"#).unwrap();

        assert_eq!(execute_query(&docs, &spec).unwrap(), [json!({"a": 30}), json!({"a": "30"})]);
    }

    #[test]
    fn distinct_cannot_be_grouped_or_aggregated() {
        for extra in [json!({"aggregate": [{"function": "count"}]}), json!({"group_by": {"fields": ["age"]}})] {
            let mut spec = json!({"collection": "p", "distinct": true});
            spec.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());

            let error = QuerySpec::from_json(&spec.to_string()).unwrap_err();

            assert!(error.to_string().contains("distinct cannot be combined"), "{error}");
        }
    }

    #[test]
    fn exists_needs_a_boolean() {
        let spec = json!({"collection": "p", "filters": [compare("zip", "exists", json!("yes"))]});

        let error = QuerySpec::from_json(&spec.to_string()).unwrap_err();

        assert!(error.to_string().contains("'exists' needs true or false"), "{error}");
    }

    #[test]
    fn not_also_keeps_documents_without_the_field() {
        let rows = run(json!({"collection": "p", "filters": [{"not": compare("address.zip", "=", json!("28001"))}]}));

        assert_eq!(ids(&rows), ["2", "3", "4"]);
    }

    #[test]
    fn nested_fields_are_reached_by_path() {
        let rows = run(json!({"collection": "p", "filters": [compare("address.city", "=", json!("Lima"))]}));
        assert_eq!(ids(&rows), ["2"]);

        // Missing values count as the largest: last ascending, first descending
        let rows = run(json!({"collection": "p", "order_by": {"field": "address.zip"}}));
        assert_eq!(ids(&rows), ["4", "1", "2", "3"]);
        let rows = run(json!({"collection": "p", "order_by": {"field": "address.zip", "dir": "desc"}}));
        assert_eq!(ids(&rows), ["2", "3", "1", "4"]);
    }

    #[test]
    fn a_key_with_a_dot_wins_over_the_path() {
        let doc = json!({"a.b": 1, "a": {"b": 2}});

        assert_eq!(field_value(&doc, "a.b"), Some(&json!(1)));
        assert_eq!(field_value(&doc, "a"), Some(&json!({"b": 2})));
        assert_eq!(field_value(&doc, "a.c"), None);
        assert_eq!(field_value(&json!({"a": 1}), "a.b"), None);
    }

    #[test]
    fn select_keeps_only_the_chosen_fields() {
        let rows = run(json!({"collection": "p", "select": ["name", "address.zip"], "filters": [compare("age", "=", json!(30))]}));

        assert_eq!(
            rows,
            [
                json!({"name": "Ana", "address.zip": "28001"}),
                json!({"name": "Anabel", "address.zip": null}),
            ]
        );
    }

    #[test]
    fn select_can_rename_fields() {
        let rows = run(json!({"collection": "p", "select": ["id", {"field": "address.city", "as": "town"}], "limit": 2}));

        assert_eq!(rows, [json!({"id": "1", "town": "Madrid"}), json!({"id": "2", "town": "Lima"})]);
    }

    #[test]
    fn select_applies_after_sorting_and_paging() {
        let rows = run(json!({"collection": "p", "select": ["name"], "order_by": {"field": "age", "dir": "desc"}, "offset": 1, "limit": 2}));

        assert_eq!(rows, [json!({"name": "Ana"}), json!({"name": "Anabel"})]);
    }

    #[test]
    fn select_works_on_joined_fields() {
        let users = vec![json!({"id": "u1", "name": "Ana"}), json!({"id": "u2", "name": "Beto"})];
        let orders = [json!({"user": "u1", "total": 5}), json!({"user": "u1", "total": 9})];
        let spec = QuerySpec::from_json(
            &json!({
                "collection": "users",
                "joins": [{"collection": "orders", "left_field": "id", "right_field": "user"}],
                "select": ["name", "orders_total"],
                "order_by": {"field": "orders_total", "dir": "desc"},
            })
            .to_string(),
        )
        .unwrap();
        let collections = HashMap::from([("orders", &orders[..])]);

        let rows = execute_join_query(&users, &spec.joins, &collections, &spec).unwrap();

        assert_eq!(
            rows,
            [json!({"name": "Ana", "orders_total": 9}), json!({"name": "Ana", "orders_total": 5})]
        );
    }

    #[test]
    fn several_sort_keys_break_ties_in_order() {
        let rows = run(json!({"collection": "p", "order_by": [
            {"field": "age", "dir": "desc"},
            {"field": "name", "dir": "desc"},
        ]}));

        assert_eq!(ids(&rows), ["4", "3", "1", "2"]);
    }

    #[test]
    fn text_can_be_matched_by_its_start_or_end() {
        let starts = run(json!({"collection": "p", "filters": [compare("name", "starts_with", json!("Ana"))]}));
        let ends = run(json!({"collection": "p", "filters": [compare("name", "ends_with", json!("a"))]}));
        let not_text = run(json!({"collection": "p", "filters": [compare("age", "starts_with", json!("3"))]}));

        assert_eq!(ids(&starts), ["1", "3"]);
        assert_eq!(ids(&ends), ["1", "4"]);
        assert!(not_text.is_empty());
    }

    #[test]
    fn grouping_and_aggregating_reach_nested_fields() {
        let rows = run(json!({"collection": "p", "group_by": {"fields": ["address.city"], "aggregations": [
            {"function": "sum", "field": "age", "alias": "years"},
        ]}}));

        let by_city: Vec<(Option<&str>, i64)> = rows
            .iter()
            .map(|row| (row["address.city"].as_str(), row["years"].as_f64().unwrap() as i64))
            .collect();
        assert_eq!(by_city, [(Some("Madrid"), 30), (Some("Lima"), 25), (None, 30), (Some("Quito"), 41)]);
    }
}
