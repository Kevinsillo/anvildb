//! Cuts what is typed or read into SQL statements and dot commands.

/// One thing to run.
#[derive(Debug, PartialEq)]
pub enum Input {
    /// A line starting with `.`, such as `.mode json`.
    Dot(String),
    /// A SQL statement, without its closing `;`.
    Sql(String),
}

/// Collects lines until a statement ends with `;`. A `;` inside a string or a
/// quoted name does not end it.
#[derive(Default)]
pub struct Splitter {
    pending: String,
}

impl Splitter {
    /// True when no statement is half written.
    pub fn is_idle(&self) -> bool {
        self.pending.trim().is_empty()
    }

    /// Add a line and return what it completed.
    pub fn push_line(&mut self, line: &str) -> Vec<Input> {
        if self.is_idle() && line.trim_start().starts_with('.') {
            self.pending.clear();
            return vec![Input::Dot(line.trim().to_string())];
        }

        self.pending.push_str(line);
        self.pending.push('\n');
        let mut done = Vec::new();
        while let Some(end) = statement_end(&self.pending) {
            let statement = self.pending[..end].trim().to_string();
            self.pending.drain(..=end);
            if !statement.is_empty() {
                done.push(Input::Sql(statement));
            }
        }
        done
    }

    /// What is left at the end of the input: a last statement without its `;`.
    pub fn finish(&mut self) -> Option<Input> {
        let statement = std::mem::take(&mut self.pending).trim().to_string();
        (!statement.is_empty()).then_some(Input::Sql(statement))
    }
}

/// Position of the first `;` that is not inside quotes.
fn statement_end(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (position, character) in text.char_indices() {
        match (quote, character) {
            // A doubled quote inside quotes closes and reopens them, so it needs no case
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, ';') => return Some(position),
            (None, _) => {}
        }
    }
    None
}

/// Split a whole script (a file, standard input, or the argument of one-shot use).
pub fn split(script: &str) -> Vec<Input> {
    let mut splitter = Splitter::default();
    let mut inputs: Vec<Input> = script.lines().flat_map(|line| splitter.push_line(line)).collect();
    inputs.extend(splitter.finish());
    inputs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sql(text: &str) -> Input {
        Input::Sql(text.to_string())
    }

    #[test]
    fn statements_end_at_a_semicolon_and_may_span_lines() {
        let inputs = split("SELECT 1;\nSELECT a,\n  b FROM t;  SELECT 3");

        assert_eq!(inputs, [sql("SELECT 1"), sql("SELECT a,\n  b FROM t"), sql("SELECT 3")]);
    }

    #[test]
    fn a_semicolon_inside_quotes_does_not_end_a_statement() {
        let inputs = split("INSERT INTO t (a) VALUES ('x;y'), ('it''s; ok');\nSELECT \"a;b\" FROM t;");

        assert_eq!(
            inputs,
            [sql("INSERT INTO t (a) VALUES ('x;y'), ('it''s; ok')"), sql("SELECT \"a;b\" FROM t")]
        );
    }

    #[test]
    fn dot_commands_take_their_own_line() {
        let inputs = split(".mode json\nSELECT 1;\n  .quit  \n");

        assert_eq!(inputs, [Input::Dot(".mode json".into()), sql("SELECT 1"), Input::Dot(".quit".into())]);
    }

    #[test]
    fn a_dot_inside_a_statement_is_not_a_command() {
        let inputs = split("SELECT a\n.b FROM t;");

        assert_eq!(inputs, [sql("SELECT a\n.b FROM t")]);
    }

    #[test]
    fn empty_statements_are_dropped() {
        assert_eq!(split(";;\n  \n;"), []);
        assert_eq!(split(""), []);
    }

    #[test]
    fn the_splitter_tells_when_a_statement_is_half_written() {
        let mut splitter = Splitter::default();
        assert!(splitter.is_idle());

        assert_eq!(splitter.push_line("SELECT *"), []);
        assert!(!splitter.is_idle());
        assert_eq!(splitter.push_line("FROM t;"), [sql("SELECT *\nFROM t")]);
        assert!(splitter.is_idle());
    }
}
