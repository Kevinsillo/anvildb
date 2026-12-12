use serde::{de, Deserialize, Deserializer};
use serde_json::Value;

use crate::error::{DbError, DbResult};

/// A join clause describing how to merge two collections.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinClause {
    /// The collection to join against.
    pub collection: String,
    #[serde(default)]
    pub join_type: JoinType,
    /// Field on the primary (left) side, e.g. "user_id".
    pub left_field: String,
    /// Field on the joined (right) side, e.g. "id".
    pub right_field: String,
    /// Prefix for fields from the joined collection (e.g. "user_").
    /// Defaults to "{collection}_" if omitted.
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JoinType {
    #[default]
    #[serde(alias = "INNER")]
    Inner,
    #[serde(alias = "LEFT")]
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AggregateFunction {
    Sum,
    Avg,
    Min,
    Max,
    Count,
}

impl AggregateFunction {
    pub fn name(self) -> &'static str {
        match self {
            AggregateFunction::Sum => "sum",
            AggregateFunction::Avg => "avg",
            AggregateFunction::Min => "min",
            AggregateFunction::Max => "max",
            AggregateFunction::Count => "count",
        }
    }
}

/// An aggregation operation.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aggregation {
    pub function: AggregateFunction,
    /// The field to aggregate on (not needed for "count").
    pub field: Option<String>,
    /// Optional alias for the result key.
    pub alias: Option<String>,
}

/// A group_by clause with aggregations.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupBy {
    /// The field(s) to group by.
    pub fields: Vec<String>,
    /// Aggregation operations to apply per group.
    #[serde(default)]
    pub aggregations: Vec<Aggregation>,
}

/// A complete query specification deserialized from JSON.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuerySpec {
    pub collection: String,
    /// Conditions a document must all meet.
    #[serde(default)]
    pub filters: Vec<Condition>,
    /// Sort keys, most significant first. Accepts one key or a list of them.
    #[serde(default, deserialize_with = "order_by_list")]
    pub order_by: Vec<OrderBy>,
    /// Fields to keep in each result. Not combinable with `aggregate` or `group_by`.
    pub select: Option<Vec<SelectField>>,
    /// Drop repeated rows from the result, keeping the first of each.
    /// Not combinable with `aggregate` or `group_by`.
    #[serde(default)]
    pub distinct: bool,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    #[serde(default)]
    pub joins: Vec<JoinClause>,
    /// Aggregations without grouping (returns a single result object).
    #[serde(default)]
    pub aggregate: Vec<Aggregation>,
    /// Group by with aggregations (returns one result per group).
    pub group_by: Option<GroupBy>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub field: String,
    pub op: Op,
    pub value: Value,
}

/// A test on a document: one comparison, or several combined with `and`, `or`
/// and `not`. In JSON a comparison is `{"field":..,"op":..,"value":..}` and a
/// group is `{"or":[..]}`, `{"and":[..]}` or `{"not":{..}}`.
#[derive(Debug, Clone)]
pub enum Condition {
    Compare(Filter),
    And(Vec<Condition>),
    Or(Vec<Condition>),
    Not(Box<Condition>),
}

impl Condition {
    fn from_value(value: &Value) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err("a condition must be an object".into());
        };
        let Some(group) = ["and", "or", "not"].into_iter().find(|key| object.contains_key(*key))
        else {
            return serde_json::from_value(value.clone())
                .map(Condition::Compare)
                .map_err(|e| format!("invalid condition: {}", e));
        };
        if object.len() != 1 {
            return Err(format!("'{}' must be the only key of its condition", group));
        }

        let inner = &object[group];
        if group == "not" {
            return Ok(Condition::Not(Box::new(Self::from_value(inner)?)));
        }
        let items = inner
            .as_array()
            .filter(|items| !items.is_empty())
            .ok_or_else(|| format!("'{}' needs a non-empty array of conditions", group))?;
        let conditions = items.iter().map(Self::from_value).collect::<Result<Vec<_>, _>>()?;
        Ok(if group == "and" { Condition::And(conditions) } else { Condition::Or(conditions) })
    }

    /// Check that every comparison in the condition has a value its operator accepts.
    fn check(&self) -> DbResult<()> {
        match self {
            Condition::Compare(filter) => filter.check(),
            Condition::And(items) | Condition::Or(items) => {
                items.iter().try_for_each(Condition::check)
            }
            Condition::Not(inner) => inner.check(),
        }
    }
}

impl<'de> Deserialize<'de> for Condition {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(&value).map_err(de::Error::custom)
    }
}

/// `order_by` is either one sort key or a list of them.
fn order_by_list<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<OrderBy>, D::Error> {
    let keys = match Option::<Value>::deserialize(deserializer)? {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(keys)) => keys,
        Some(key) => vec![key],
    };
    keys.into_iter()
        .map(|key| serde_json::from_value(key).map_err(de::Error::custom))
        .collect()
}

/// A field kept by `select`: its path, or `{"field": path, "as": name}` to
/// rename it in the result.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum SelectField {
    Path(String),
    Renamed(RenamedField),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenamedField {
    pub field: String,
    #[serde(rename = "as")]
    pub name: String,
}

impl SelectField {
    pub fn path(&self) -> &str {
        match self {
            SelectField::Path(path) => path,
            SelectField::Renamed(renamed) => &renamed.field,
        }
    }

    /// Key under which the field comes out in a result.
    pub fn name(&self) -> &str {
        match self {
            SelectField::Path(path) => path,
            SelectField::Renamed(renamed) => &renamed.name,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderBy {
    pub field: String,
    #[serde(default)]
    pub dir: SortDirection,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub enum Op {
    #[serde(rename = "=", alias = "==")]
    Eq,
    #[serde(rename = "!=", alias = "<>")]
    Ne,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = ">=")]
    Ge,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = "contains")]
    Contains,
    #[serde(rename = "starts_with")]
    StartsWith,
    #[serde(rename = "ends_with")]
    EndsWith,
    #[serde(rename = "between")]
    Between,
    #[serde(rename = "in")]
    In,
    #[serde(rename = "not_in")]
    NotIn,
    #[serde(rename = "exists")]
    Exists,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    #[default]
    #[serde(alias = "ASC")]
    Asc,
    #[serde(alias = "DESC")]
    Desc,
}

impl Filter {
    /// Check that the value has the shape the operator needs.
    fn check(&self) -> DbResult<()> {
        let problem = match self.op {
            Op::Between if !matches!(&self.value, Value::Array(range) if range.len() == 2) => {
                "'between' needs [min, max]"
            }
            Op::In | Op::NotIn if !self.value.is_array() => "'in' and 'not_in' need an array",
            Op::StartsWith | Op::EndsWith if !self.value.is_string() => {
                "'starts_with' and 'ends_with' need a string"
            }
            Op::Exists if !self.value.is_boolean() => "'exists' needs true or false",
            _ => return Ok(()),
        };
        Err(DbError::InvalidQuery(format!("Filter on '{}': {}", self.field, problem)))
    }
}

impl Aggregation {
    fn check(&self) -> DbResult<()> {
        if self.function != AggregateFunction::Count && self.field.is_none() {
            return Err(DbError::InvalidQuery(format!(
                "Aggregation '{}' needs a field",
                self.function.name()
            )));
        }
        Ok(())
    }
}

impl QuerySpec {
    /// Parse a query spec from a JSON string.
    pub fn from_json(json: &str) -> DbResult<Self> {
        let spec: Self = serde_json::from_str(json)
            .map_err(|e| DbError::InvalidQuery(format!("Failed to parse query: {}", e)))?;

        spec.filters.iter().try_for_each(Condition::check)?;
        let grouped = spec.group_by.iter().flat_map(|group| &group.aggregations);
        spec.aggregate.iter().chain(grouped).try_for_each(Aggregation::check)?;
        spec.check_select()?;
        spec.check_distinct()?;
        Ok(spec)
    }

    fn check_distinct(&self) -> DbResult<()> {
        if self.distinct && (self.group_by.is_some() || !self.aggregate.is_empty()) {
            return Err(DbError::InvalidQuery(
                "distinct cannot be combined with aggregate or group_by".into(),
            ));
        }
        Ok(())
    }

    fn check_select(&self) -> DbResult<()> {
        let Some(select) = &self.select else {
            return Ok(());
        };
        if select.is_empty() {
            return Err(DbError::InvalidQuery("select needs at least one field".into()));
        }
        if self.group_by.is_some() || !self.aggregate.is_empty() {
            return Err(DbError::InvalidQuery(
                "select cannot be combined with aggregate or group_by".into(),
            ));
        }
        Ok(())
    }
}

/// Parse a condition-only JSON (used by count and bulk mutations): one
/// condition, or an array of them that must all hold.
/// Example: `[{"field":"x","op":"=","value":"y"}]` or `{"or":[..]}`.
pub fn parse_filters(json: &str) -> DbResult<Vec<Condition>> {
    if json.is_empty() || json == "null" {
        return Ok(Vec::new());
    }

    let val: Value = serde_json::from_str(json)
        .map_err(|e| DbError::InvalidQuery(format!("Failed to parse filters: {}", e)))?;

    let filters: Vec<Condition> = if val.is_array() {
        serde_json::from_value(val)
            .map_err(|e| DbError::InvalidQuery(format!("Invalid filter array: {}", e)))?
    } else if val.is_object() {
        let filter = serde_json::from_value(val)
            .map_err(|e| DbError::InvalidQuery(format!("Invalid filter object: {}", e)))?;
        vec![filter]
    } else {
        return Err(DbError::InvalidQuery(
            "Filters must be an array or object".into(),
        ));
    };

    filters.iter().try_for_each(Condition::check)?;
    Ok(filters)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conditions(json: &str) -> DbResult<Vec<Condition>> {
        parse_filters(json)
    }

    #[test]
    fn a_comparison_or_a_list_of_them_still_parses() {
        assert!(matches!(conditions(r#"{"field":"a","op":"=","value":1}"#).unwrap()[..], [Condition::Compare(_)]));
        let list = conditions(r#"[{"field":"a","op":"=","value":1},{"field":"b","op":">","value":2}]"#).unwrap();
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn groups_nest() {
        let parsed = conditions(
            r#"{"or":[{"field":"a","op":"=","value":1},{"and":[{"field":"b","op":">","value":2},{"not":{"field":"c","op":"=","value":3}}]}]}"#,
        )
        .unwrap();

        let [Condition::Or(items)] = &parsed[..] else { panic!("expected one or: {parsed:?}") };
        assert!(matches!(items[0], Condition::Compare(_)));
        let Condition::And(inner) = &items[1] else { panic!("expected and: {items:?}") };
        assert!(matches!(inner[1], Condition::Not(_)));
    }

    #[test]
    fn malformed_groups_are_rejected() {
        for json in [
            r#"{"or":[]}"#,
            r#"{"and":{"field":"a","op":"=","value":1}}"#,
            r#"{"not":[{"field":"a","op":"=","value":1}]}"#,
            r#"{"or":[{"field":"a","op":"=","value":1}],"field":"b"}"#,
            r#"{"or":[1]}"#,
            r#"{"or":[{"field":"a","op":"~","value":1}]}"#,
            r#"{"field":"a","op":"=","value":1,"extra":true}"#,
            r#"{"field":"a"}"#,
            r#"[1]"#,
        ] {
            assert!(conditions(json).is_err(), "{json}");
        }
    }

    #[test]
    fn values_are_checked_inside_groups() {
        assert!(conditions(r#"{"or":[{"field":"a","op":"in","value":1}]}"#).is_err());
        assert!(conditions(r#"{"not":{"field":"a","op":"between","value":[1]}}"#).is_err());
        assert!(conditions(r#"{"field":"a","op":"starts_with","value":1}"#).is_err());
        assert!(conditions(r#"{"field":"a","op":"ends_with","value":"x"}"#).is_ok());
    }

    #[test]
    fn order_by_takes_one_key_or_a_list() {
        let one = QuerySpec::from_json(r#"{"collection":"c","order_by":{"field":"a","dir":"desc"}}"#).unwrap();
        let many = QuerySpec::from_json(r#"{"collection":"c","order_by":[{"field":"a"},{"field":"b","dir":"desc"}]}"#).unwrap();
        let none = QuerySpec::from_json(r#"{"collection":"c","order_by":null}"#).unwrap();

        assert_eq!(one.order_by.len(), 1);
        assert_eq!(many.order_by.len(), 2);
        assert_eq!(many.order_by[1].dir, SortDirection::Desc);
        assert!(none.order_by.is_empty());
        assert!(QuerySpec::from_json(r#"{"collection":"c","order_by":[{"field":"a","dir":"up"}]}"#).is_err());
    }

    #[test]
    fn select_cannot_be_empty_or_mix_with_aggregates() {
        assert!(QuerySpec::from_json(r#"{"collection":"c","select":["a","b.c"]}"#).is_ok());
        assert!(QuerySpec::from_json(r#"{"collection":"c","select":[{"field":"a","as":"x"}]}"#).is_ok());
        assert!(QuerySpec::from_json(r#"{"collection":"c","select":[{"field":"a"}]}"#).is_err());
        assert!(QuerySpec::from_json(r#"{"collection":"c","select":[{"field":"a","as":"x","more":1}]}"#).is_err());
        for query in [
            r#"{"collection":"c","select":[]}"#,
            r#"{"collection":"c","select":["a"],"aggregate":[{"function":"count"}]}"#,
            r#"{"collection":"c","select":["a"],"group_by":{"fields":["a"]}}"#,
        ] {
            assert!(QuerySpec::from_json(query).is_err(), "{query}");
        }
    }
}
