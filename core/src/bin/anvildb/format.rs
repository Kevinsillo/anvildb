//! How results are written: a table for people, JSON, NDJSON or CSV for programs.

use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Table,
    Json,
    Ndjson,
    Csv,
}

impl Mode {
    pub const NAMES: &'static str = "table, json, ndjson or csv";

    pub fn parse(name: &str) -> Option<Mode> {
        match name {
            "table" => Some(Mode::Table),
            "json" => Some(Mode::Json),
            "ndjson" => Some(Mode::Ndjson),
            "csv" => Some(Mode::Csv),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Table => "table",
            Mode::Json => "json",
            Mode::Ndjson => "ndjson",
            Mode::Csv => "csv",
        }
    }
}

/// Write a result, ending in a newline. An array is a list of rows; anything
/// else is a single row.
pub fn render(mode: Mode, data: &Value) -> String {
    match mode {
        Mode::Json => format!("{}\n", data),
        Mode::Ndjson => rows(data).iter().map(|row| format!("{}\n", Value::Object(row.clone()))).collect(),
        Mode::Table => table(&rows(data)),
        Mode::Csv => csv(&rows(data)),
    }
}

fn rows(data: &Value) -> Vec<Map<String, Value>> {
    match data {
        Value::Array(items) => items.iter().map(row).collect(),
        other => vec![row(other)],
    }
}

fn row(value: &Value) -> Map<String, Value> {
    match value {
        Value::Object(fields) => fields.clone(),
        other => Map::from_iter([("value".to_string(), other.clone())]),
    }
}

/// Every key of the rows, in order of first appearance.
fn columns(rows: &[Map<String, Value>]) -> Vec<String> {
    let mut columns: Vec<String> = Vec::new();
    for key in rows.iter().flat_map(|row| row.keys()) {
        if !columns.contains(key) {
            columns.push(key.clone());
        }
    }
    columns
}

/// Text of a value. `null` and a missing field are `missing`.
fn text(value: Option<&Value>, missing: &str) -> String {
    match value {
        None | Some(Value::Null) => missing.to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

fn table(rows: &[Map<String, Value>]) -> String {
    let columns = columns(rows);
    if columns.is_empty() {
        return "(no rows)\n".to_string();
    }
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|column| text(row.get(column), "NULL").replace('\n', "\\n"))
                .collect()
        })
        .collect();
    let widths: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(i, name)| cells.iter().map(|row| row[i].chars().count()).chain([name.chars().count()]).max().unwrap_or(0))
        .collect();

    let line = |cells: &[String]| {
        let padded: Vec<String> = cells.iter().zip(&widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        format!("| {} |\n", padded.join(" | "))
    };
    let separator = format!(
        "+{}+\n",
        widths.iter().map(|width| "-".repeat(width + 2)).collect::<Vec<_>>().join("+")
    );

    let mut out = separator.clone();
    out.push_str(&line(&columns));
    out.push_str(&separator);
    for row in &cells {
        out.push_str(&line(row));
    }
    out.push_str(&separator);
    out
}

fn csv(rows: &[Map<String, Value>]) -> String {
    let columns = columns(rows);
    if columns.is_empty() {
        return String::new();
    }
    let line = |fields: Vec<String>| format!("{}\n", fields.iter().map(|field| csv_field(field)).collect::<Vec<_>>().join(","));

    let mut out = line(columns.clone());
    for row in rows {
        out.push_str(&line(columns.iter().map(|column| text(row.get(column), "")).collect()));
    }
    out
}

fn csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_table_aligns_columns_and_marks_missing_values() {
        // Columns come in the order of the keys, which the engine keeps sorted
        let rows = json!([{"name": "Ana", "age": 30}, {"name": "Beto"}, {"name": "Zoë", "tags": ["a"]}]);

        assert_eq!(
            render(Mode::Table, &rows),
            "+------+------+-------+\n\
             | age  | name | tags  |\n\
             +------+------+-------+\n\
             | 30   | Ana  | NULL  |\n\
             | NULL | Beto | NULL  |\n\
             | NULL | Zoë  | [\"a\"] |\n\
             +------+------+-------+\n"
        );
    }

    #[test]
    fn an_empty_result_has_no_table() {
        assert_eq!(render(Mode::Table, &json!([])), "(no rows)\n");
        assert_eq!(render(Mode::Csv, &json!([])), "");
        assert_eq!(render(Mode::Ndjson, &json!([])), "");
        assert_eq!(render(Mode::Json, &json!([])), "[]\n");
    }

    #[test]
    fn json_and_ndjson_keep_the_data() {
        let rows = json!([{"a": 1}, {"a": null, "b": "x"}]);

        assert_eq!(render(Mode::Json, &rows), "[{\"a\":1},{\"a\":null,\"b\":\"x\"}]\n");
        assert_eq!(render(Mode::Ndjson, &rows), "{\"a\":1}\n{\"a\":null,\"b\":\"x\"}\n");
    }

    #[test]
    fn csv_quotes_what_needs_it_and_leaves_missing_empty() {
        let rows = json!([{"a": "x,y", "b": "say \"hi\""}, {"a": "line\nbreak"}, {"c": [1, 2]}]);

        assert_eq!(
            render(Mode::Csv, &rows),
            "a,b,c\n\"x,y\",\"say \"\"hi\"\"\",\n\"line\nbreak\",,\n,,\"[1,2]\"\n"
        );
    }

    #[test]
    fn a_single_object_is_one_row() {
        let result = json!({"affected": 2, "ids": ["a", "b"]});

        assert_eq!(render(Mode::Ndjson, &result), "{\"affected\":2,\"ids\":[\"a\",\"b\"]}\n");
        assert!(render(Mode::Table, &result).contains("| 2        | [\"a\",\"b\"] |"));
        assert_eq!(render(Mode::Csv, &json!([1, 2])), "value\n1\n2\n");
    }

    #[test]
    fn modes_are_found_by_name() {
        for mode in [Mode::Table, Mode::Json, Mode::Ndjson, Mode::Csv] {
            assert_eq!(Mode::parse(mode.name()), Some(mode));
        }
        assert_eq!(Mode::parse("xml"), None);
    }
}
