use crate::models::DbEngine;
use serde_json::Value;

pub fn quote_identifier(engine: DbEngine, name: &str) -> String {
    match engine {
        DbEngine::Postgres => format!("\"{}\"", name.replace('"', "\"\"")),
        DbEngine::Mssql => format!("[{}]", name.replace(']', "]]")),
    }
}

pub fn split_sql_statements(engine: DbEngine, sql: &str) -> Vec<String> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    match engine {
        DbEngine::Mssql => split_mssql_batches(sql),
        DbEngine::Postgres => {
            // Split top-level semicolons respecting quotes, dollar quotes, and comments
            let mut statements = Vec::new();
            let mut current = String::new();
            let chars: Vec<char> = sql.chars().collect();
            let mut i = 0;
            let mut in_single = false;
            let mut in_double = false;
            let mut in_line_comment = false;
            let mut block_comment_depth = 0usize;
            let mut dollar_tag: Option<Vec<char>> = None;

            while i < chars.len() {
                let c = chars[i];
                let next = chars.get(i + 1).copied();

                if in_line_comment {
                    current.push(c);
                    if c == '\n' {
                        in_line_comment = false;
                    }
                    i += 1;
                    continue;
                }

                if block_comment_depth > 0 {
                    if c == '/' && next == Some('*') {
                        block_comment_depth += 1;
                        current.push(c);
                        current.push('*');
                        i += 2;
                        continue;
                    }
                    if c == '*' && next == Some('/') {
                        block_comment_depth -= 1;
                        current.push(c);
                        current.push('/');
                        i += 2;
                        continue;
                    }
                    current.push(c);
                    i += 1;
                    continue;
                }

                if let Some(ref tag) = dollar_tag {
                    if chars[i..].starts_with(tag) {
                        current.extend(tag.iter().copied());
                        i += tag.len();
                        dollar_tag = None;
                        continue;
                    }
                    current.push(c);
                    i += 1;
                    continue;
                }

                if in_single {
                    current.push(c);
                    if c == '\'' {
                        if next == Some('\'') {
                            current.push('\'');
                            i += 2;
                            continue;
                        }
                        in_single = false;
                    }
                    i += 1;
                    continue;
                }

                if in_double {
                    current.push(c);
                    if c == '"' {
                        if next == Some('"') {
                            current.push('"');
                            i += 2;
                            continue;
                        }
                        in_double = false;
                    }
                    i += 1;
                    continue;
                }

                if c == '-' && next == Some('-') {
                    in_line_comment = true;
                    current.push(c);
                    current.push('-');
                    i += 2;
                    continue;
                }

                if c == '/' && next == Some('*') {
                    block_comment_depth = 1;
                    current.push(c);
                    current.push('*');
                    i += 2;
                    continue;
                }

                if c == '\'' {
                    in_single = true;
                    current.push(c);
                    i += 1;
                    continue;
                }

                if c == '"' {
                    in_double = true;
                    current.push(c);
                    i += 1;
                    continue;
                }

                if c == '$' {
                    let mut j = i + 1;
                    while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                        j += 1;
                    }
                    if j < chars.len() && chars[j] == '$' {
                        let tag = chars[i..=j].to_vec();
                        current.extend(tag.iter().copied());
                        dollar_tag = Some(tag);
                        i = j + 1;
                        continue;
                    }
                }

                if c == ';' {
                    let stmt = current.trim().to_string();
                    if !stmt.is_empty() {
                        statements.push(stmt);
                    }
                    current.clear();
                    i += 1;
                    continue;
                }

                current.push(c);
                i += 1;
            }

            let tail = current.trim().to_string();
            if !tail.is_empty() {
                statements.push(tail);
            }
            statements
        }
    }
}

pub(crate) fn is_mssql_batch_separator(line: &str) -> bool {
    let code = line.split_once("--").map_or(line, |(before, _)| before);
    code.trim().eq_ignore_ascii_case("GO")
}

fn split_mssql_batches(sql: &str) -> Vec<String> {
    let mut batches = Vec::new();
    let mut batch_start = 0;
    let mut offset = 0;
    let mut closing_quote = None;
    let mut comment_depth = 0usize;

    for line in sql.split_inclusive('\n') {
        if closing_quote.is_none() && comment_depth == 0 && is_mssql_batch_separator(line) {
            let batch = sql[batch_start..offset].trim();
            if !batch.is_empty() {
                batches.push(batch.to_owned());
            }
            offset += line.len();
            batch_start = offset;
            continue;
        }

        let mut bytes = line.bytes().peekable();
        while let Some(byte) = bytes.next() {
            if let Some(end) = closing_quote {
                if byte == end && bytes.next_if_eq(&end).is_none() {
                    closing_quote = None;
                }
            } else if byte == b'/' && bytes.next_if_eq(&b'*').is_some() {
                comment_depth += 1;
            } else if comment_depth > 0 {
                if byte == b'*' && bytes.next_if_eq(&b'/').is_some() {
                    comment_depth -= 1;
                }
            } else {
                match byte {
                    b'-' if bytes.peek() == Some(&b'-') => break,
                    b'\'' | b'"' => closing_quote = Some(byte),
                    b'[' => closing_quote = Some(b']'),
                    _ => {}
                }
            }
        }
        offset += line.len();
    }
    let last = sql[batch_start..].trim();
    if !last.is_empty() {
        batches.push(last.to_owned());
    }
    batches
}

pub fn sql_may_change_schema(sql: &str) -> bool {
    let upper = sql.to_uppercase();
    ["CREATE ", "ALTER ", "DROP ", "TRUNCATE ", "RENAME "]
        .iter()
        .any(|kw| upper.contains(kw))
}

pub fn format_cell_display(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn format_cell_raw(value: &Value) -> String {
    if value.is_null() {
        String::new()
    } else {
        format_cell_display(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mssql_go_only_ends_batches_outside_literals_identifiers_and_comments() {
        let first = "SELECT N'Việt''\r\nGO\r\n😀', [col]]\r\nGO\r\numn], \"a\"\"\r\nGO\r\nb\";\r\n/* outer /* inner */\r\nGO\r\n*/";
        let script = format!("GO\r\n{first}\r\n go -- next batch\r\nSELECT 2 -- '/*\r\nGO");
        assert_eq!(
            split_sql_statements(DbEngine::Mssql, &script),
            [first, "SELECT 2 -- '/*"]
        );
    }

    #[test]
    fn postgres_batches_preserve_dollar_quotes_unicode_and_nested_comments() {
        let body = "BEGIN RAISE NOTICE 'Việt; 😀'; END;".repeat(2000);
        let function = format!("DO $body_1${body}$body_1$");
        let sql = format!("{function}; SELECT 'it''s; fine'; /* outer /* ; */ ; */ SELECT 2;");
        assert_eq!(
            split_sql_statements(DbEngine::Postgres, &sql),
            vec![
                function,
                "SELECT 'it''s; fine'".into(),
                "/* outer /* ; */ ; */ SELECT 2".into(),
            ]
        );
        assert_eq!(
            split_sql_statements(DbEngine::Postgres, "DO $$SELECT ';';$$; SELECT 1;"),
            ["DO $$SELECT ';';$$", "SELECT 1"]
        );
    }
}
