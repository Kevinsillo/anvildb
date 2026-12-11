use serde::Deserialize;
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
    #[serde(default)]
    pub filters: Vec<Filter>,
    pub order_by: Option<OrderBy>,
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
    #[serde(rename = "between")]
    Between,
    #[serde(rename = "in")]
    In,
    #[serde(rename = "not_in")]
    NotIn,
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

        spec.filters.iter().try_for_each(Filter::check)?;
        let grouped = spec.group_by.iter().flat_map(|group| &group.aggregations);
        spec.aggregate.iter().chain(grouped).try_for_each(Aggregation::check)?;
        Ok(spec)
    }
}

/// Parse a filter-only JSON (used by count and bulk mutations).
/// Expected format: `[{"field":"x","op":"=","value":"y"}]` or `{"field":"x","op":"=","value":"y"}`
pub fn parse_filters(json: &str) -> DbResult<Vec<Filter>> {
    if json.is_empty() || json == "null" {
        return Ok(Vec::new());
    }

    let val: Value = serde_json::from_str(json)
        .map_err(|e| DbError::InvalidQuery(format!("Failed to parse filters: {}", e)))?;

    let filters: Vec<Filter> = if val.is_array() {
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

    filters.iter().try_for_each(Filter::check)?;
    Ok(filters)
}
