use crate::models::{DatabaseSchema, DbEngine};
use gpui_component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_component::input::{Rope, RopeExt};
use sqlparser::ast::{Ident, ObjectName, Query, SetExpr, Statement, TableFactor, TableWithJoins};
use sqlparser::dialect::{Dialect, MsSqlDialect, PostgreSqlDialect};
use sqlparser::keywords::Keyword;
use sqlparser::parser::{Parser, ParserError};
use sqlparser::tokenizer::{Location, Token, TokenWithSpan, Tokenizer};

pub(super) fn analyze_sql(text: &Rope, engine: DbEngine) -> (Option<Diagnostic>, Vec<ObjectName>) {
    let sql = text.to_string();
    let dialect: &dyn Dialect = match engine {
        DbEngine::Mssql => &MsSqlDialect {},
        DbEngine::Postgres => &PostgreSqlDialect {},
    };
    let mut tokens = match Tokenizer::new(dialect, &sql).tokenize_with_location() {
        Ok(tokens) => tokens,
        Err(error) => {
            return (
                diagnostic(text, error.message, Some(error.location)),
                Vec::new(),
            );
        }
    };

    let parsed = match engine {
        DbEngine::Mssql => {
            let mut batch_separators = Vec::new();
            for token in &mut tokens {
                if matches!(&token.token, Token::Word(word) if word.quote_style.is_none() && word.value.eq_ignore_ascii_case("GO"))
                    && token.span.start.line > 0
                    && crate::sql::utils::is_mssql_batch_separator(
                        &text
                            .slice_line((token.span.start.line - 1) as usize)
                            .to_string(),
                    )
                {
                    batch_separators.push(token.span.start.line);
                    token.token = Token::SemiColon;
                }
            }
            let mut parser = Parser::new(dialect).with_tokens_with_locations(tokens);
            parse_tsql(&mut parser, &batch_separators)
        }
        DbEngine::Postgres => Parser::new(dialect)
            .with_tokens_with_locations(tokens)
            .parse_statements(),
    };
    let message = match parsed {
        Ok(statements) => return (None, table_references(&statements)),
        Err(ParserError::ParserError(message)) => message,
        Err(_) => return (None, Vec::new()),
    };
    let location = message
        .rsplit_once(" at Line: ")
        .and_then(|(message, suffix)| {
            let (row, column) = suffix.split_once(", Column: ")?;
            Some((
                message,
                Location::new(row.parse().ok()?, column.parse().ok()?),
            ))
        });
    let (message, location) = match location {
        Some((message, location)) => (message.to_owned(), Some(location)),
        None => (message, None),
    };
    (diagnostic(text, message, location), Vec::new())
}

fn parse_tsql(
    parser: &mut Parser<'_>,
    batch_separators: &[u64],
) -> Result<Vec<Statement>, ParserError> {
    let mut statements = Vec::new();
    while parser.consume_token(&Token::SemiColon) {}
    while parser.peek_token().token != Token::EOF {
        let start = parser.peek_token();
        let requires_terminator = if is_throw(&start) {
            parser.next_token();
            if !matches!(parser.peek_token().token, Token::SemiColon | Token::EOF) {
                parser.parse_expr()?;
                parser.expect_token(&Token::Comma)?;
                parser.parse_expr()?;
                parser.expect_token(&Token::Comma)?;
                parser.parse_expr()?;
            }
            false
        } else {
            let statement = parser.parse_statement()?;
            let requires_terminator = matches!(&statement, Statement::Merge { .. });
            statements.push(statement);
            requires_terminator
        };

        let next = parser.peek_token();
        let is_semicolon = next.token == Token::SemiColon;
        if requires_terminator
            && (!is_semicolon
                || batch_separators
                    .binary_search(&next.span.start.line)
                    .is_ok())
        {
            return Err(ParserError::ParserError(format!(
                "MERGE must end with a semicolon (;).{}",
                start.span.start,
            )));
        }
        if !is_semicolon {
            let requires_preceding = if is_throw(&next) {
                Some("THROW")
            } else if matches!(&next.token, Token::Word(word) if word.keyword == Keyword::WITH) {
                Some("WITH (CTE)")
            } else {
                None
            };
            if let Some(statement) = requires_preceding {
                return Err(ParserError::ParserError(format!(
                    "The statement before {statement} must end with a semicolon (;).{}",
                    next.span.start,
                )));
            }
        }
        while parser.consume_token(&Token::SemiColon) {}
    }
    Ok(statements)
}

fn is_throw(token: &TokenWithSpan) -> bool {
    matches!(&token.token, Token::Word(word) if word.quote_style.is_none() && word.value.eq_ignore_ascii_case("THROW"))
}

fn table_references(statements: &[Statement]) -> Vec<ObjectName> {
    // The loaded catalog describes the selected database before this script runs.
    if statements.iter().any(|statement| {
        matches!(
            statement,
            Statement::Use(_)
                | Statement::CreateTable(_)
                | Statement::CreateView { .. }
                | Statement::AlterTable { .. }
        )
    }) {
        return Vec::new();
    }
    let mut names = Vec::new();
    for statement in statements {
        if let Statement::Query(query) = statement {
            collect_query_tables(query, true, &mut names);
        }
    }
    names
}

fn collect_query_tables(query: &Query, allow_unqualified: bool, names: &mut Vec<ObjectName>) {
    let allow_unqualified = allow_unqualified && query.with.is_none();
    if let Some(with) = &query.with {
        for cte in &with.cte_tables {
            collect_query_tables(&cte.query, false, names);
        }
    }
    collect_query_body(&query.body, allow_unqualified, names);
}

fn collect_query_body(body: &SetExpr, allow_unqualified: bool, names: &mut Vec<ObjectName>) {
    match body {
        SetExpr::Select(select) => {
            for table in &select.from {
                collect_joined_tables(table, allow_unqualified, names);
            }
        }
        SetExpr::Query(query) => collect_query_tables(query, allow_unqualified, names),
        SetExpr::SetOperation { left, right, .. } => {
            collect_query_body(left, allow_unqualified, names);
            collect_query_body(right, allow_unqualified, names);
        }
        _ => {}
    }
}

fn collect_joined_tables(
    table: &TableWithJoins,
    allow_unqualified: bool,
    names: &mut Vec<ObjectName>,
) {
    for relation in
        std::iter::once(&table.relation).chain(table.joins.iter().map(|join| &join.relation))
    {
        match relation {
            TableFactor::Table {
                name, args: None, ..
            } if allow_unqualified || name.0.len() > 1 => {
                names.push(name.clone());
            }
            TableFactor::Derived { subquery, .. } => {
                collect_query_tables(subquery, allow_unqualified, names)
            }
            TableFactor::NestedJoin {
                table_with_joins, ..
            } => {
                collect_joined_tables(table_with_joins, allow_unqualified, names);
            }
            _ => {}
        }
    }
}

pub(super) fn catalog_diagnostic(
    text: &Rope,
    engine: DbEngine,
    database: &str,
    catalog: &DatabaseSchema,
    names: &[ObjectName],
) -> Option<Diagnostic> {
    if catalog.tables.is_empty() {
        return None;
    }
    let matches = |identifier: &Ident, name: &str| match engine {
        DbEngine::Mssql => identifier.value.eq_ignore_ascii_case(name),
        DbEngine::Postgres if identifier.quote_style.is_none() => identifier
            .value
            .bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .eq(name.bytes()),
        DbEngine::Postgres => identifier.value == name,
    };
    let default_schema = if engine == DbEngine::Mssql {
        "dbo"
    } else {
        "public"
    };
    names.iter().find_map(|name| {
        let (schema, table) = match name.0.as_slice() {
            [table] => (None, table),
            [schema, table] => (Some(schema), table),
            [db, schema, table] if engine == DbEngine::Mssql && matches(db, database) => {
                (Some(schema), table)
            }
            _ => return None,
        };
        if table.value.starts_with(['#', '@'])
            || schema.is_some_and(|schema| {
                ["sys", "information_schema", "pg_catalog", "pg_temp"]
                    .iter()
                    .any(|name| matches(schema, name))
            })
        {
            return None;
        }
        if catalog.tables.iter().any(|entry| {
            matches(table, &entry.name)
                && schema.is_none_or(|schema| {
                    matches(schema, entry.schema.as_deref().unwrap_or(default_schema))
                })
        }) {
            return None;
        }
        let start = location_offset(text, table.span.start)?;
        let end = location_offset(text, table.span.end)?;
        (start < end).then(|| Diagnostic {
            range: text.offset_to_position(start)..text.offset_to_position(end),
            severity: DiagnosticSeverity::Warning,
            message: format!(
                "Table or view {name} was not found in the loaded catalog for {database}."
            )
            .into(),
            ..Default::default()
        })
    })
}

fn location_offset(text: &Rope, location: Location) -> Option<usize> {
    let row = usize::try_from(location.line.checked_sub(1)?).ok()?;
    let column = usize::try_from(location.column.checked_sub(1)?).ok()?;
    if row >= text.lines_len() {
        return None;
    }
    let line = text.slice_line(row);
    let bytes = line.chars().take(column).map(char::len_utf8).sum::<usize>();
    Some(text.line_start_offset(row) + bytes)
}

fn diagnostic(text: &Rope, message: String, location: Option<Location>) -> Option<Diagnostic> {
    let location_offset = location.and_then(|location| location_offset(text, location));

    let is_word = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '@' | '#' | '$');
    let (start, end) = if let Some(start) = location_offset
        && let Some(ch) = text.chars_at(start).next()
        && !ch.is_whitespace()
    {
        let width = if is_word(ch) {
            text.chars_at(start)
                .take_while(|&ch| is_word(ch))
                .map(char::len_utf8)
                .sum()
        } else {
            ch.len_utf8()
        };
        (start, start + width)
    } else {
        let mut end = location_offset.unwrap_or(text.len());
        let mut previous = text.chars_at(end).reversed();
        let last = loop {
            let ch = previous.next()?;
            if !ch.is_whitespace() {
                break ch;
            }
            end -= ch.len_utf8();
        };
        let word_bytes: usize = if is_word(last) {
            previous
                .take_while(|&ch| is_word(ch))
                .map(char::len_utf8)
                .sum()
        } else {
            0
        };
        (end - last.len_utf8() - word_bytes, end)
    };
    Some(Diagnostic {
        range: text.offset_to_position(start)..text.offset_to_position(end),
        severity: DiagnosticSeverity::Error,
        message: message.into(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syntax_diagnostic(text: &Rope, engine: DbEngine) -> Option<Diagnostic> {
        analyze_sql(text, engine).0
    }

    #[test]
    fn reports_incomplete_sql_and_ignores_supported_batch_separators() {
        let sql = Rope::from("SELECT TOP (10) * FROM dbo.Orders\nGO\nSELECT * FROM");
        let diagnostic = syntax_diagnostic(&sql, DbEngine::Mssql).unwrap();
        assert_eq!(diagnostic.range.start.line, 2);
        assert_eq!(diagnostic.range.start.character, 9);

        let sql = Rope::from("SELECT TOP (10) * FROM dbo.Orders\nGO -- next batch\nSELECT 1");
        assert!(syntax_diagnostic(&sql, DbEngine::Mssql).is_none());
        assert!(
            syntax_diagnostic(
                &Rope::from("SELECT * FROM orders LIMIT 10"),
                DbEngine::Postgres
            )
            .is_none()
        );
    }

    #[test]
    fn tsql_allows_optional_separators_and_still_checks_the_next_statement() {
        let valid = Rope::from("SELECT TOP (1) * FROM dbo.Orders\nSELECT 2\nSELECT 3");
        assert!(syntax_diagnostic(&valid, DbEngine::Mssql).is_none());

        let invalid = Rope::from("SELECT 1\nSELECT * FROM");
        let error = syntax_diagnostic(&invalid, DbEngine::Mssql).unwrap();
        assert_eq!(error.range.start.line, 1);
        assert!(error.message.contains("identifier"));

        assert!(syntax_diagnostic(&Rope::from("SELECT 1\nSELECT 2"), DbEngine::Postgres).is_some());
    }

    #[test]
    fn tsql_enforces_required_semicolons_for_ctes_and_merge() {
        let cte = "WITH c AS (SELECT 2 AS n) SELECT n FROM c";
        let missing = Rope::from(format!("SELECT 1\n{cte}"));
        assert!(
            syntax_diagnostic(&missing, DbEngine::Mssql)
                .unwrap()
                .message
                .contains("semicolon")
        );
        let separated = Rope::from(format!("SELECT 1\nGO\n{cte}"));
        assert!(syntax_diagnostic(&separated, DbEngine::Mssql).is_none());

        let merge =
            "MERGE INTO target AS t USING source AS s ON t.id = s.id WHEN MATCHED THEN DELETE";
        let missing = Rope::from(format!("{merge}\nGO\nSELECT 1"));
        assert!(
            syntax_diagnostic(&missing, DbEngine::Mssql)
                .unwrap()
                .message
                .contains("MERGE must end")
        );
        let valid = Rope::from(format!("{merge};\nSELECT 1"));
        assert!(syntax_diagnostic(&valid, DbEngine::Mssql).is_none());
    }

    #[test]
    fn tsql_still_checks_throw_syntax() {
        let valid = Rope::from("SELECT 1;\nTHROW 50000, N'Example', 1;");
        assert!(syntax_diagnostic(&valid, DbEngine::Mssql).is_none());
        let missing_separator = Rope::from("SELECT 1\nTHROW 50000, N'Example', 1;");
        assert!(syntax_diagnostic(&missing_separator, DbEngine::Mssql).is_some());
        let missing_argument = Rope::from("THROW 50000, N'Example';");
        assert!(syntax_diagnostic(&missing_argument, DbEngine::Mssql).is_some());
    }

    #[test]
    fn warns_at_the_unknown_table_in_the_current_database_catalog() {
        let catalog: DatabaseSchema = serde_json::from_value(serde_json::json!({
            "tables": [{"id": "1", "schema": "StressTest", "name": "BigOrders", "kind": "U", "columns": []}]
        })).unwrap();
        let check = |sql: &str| {
            let text = Rope::from(sql);
            let (syntax, names) = analyze_sql(&text, DbEngine::Mssql);
            assert!(syntax.is_none(), "{sql}: {syntax:?}");
            catalog_diagnostic(&text, DbEngine::Mssql, "Sales", &catalog, &names)
        };
        assert!(check("SELECT * FROM stresstest.bigorders").is_none());
        let unknown = check("SELECT * FROM StressTest.[BigOrderz]").unwrap();
        assert_eq!(unknown.range.start.character, 25);
        assert_eq!(unknown.range.end.character, 36);
        assert!(unknown.message.contains("BigOrderz"));
        assert!(check("SELECT * FROM ExternalDB.StressTest.BigOrderz").is_none());
        assert!(check("WITH c AS (SELECT 1 AS n) SELECT * FROM c").is_none());
        assert!(check("SELECT * FROM #temp").is_none());
        assert!(
            syntax_diagnostic(&Rope::from("SELECT * FROM StressTest."), DbEngine::Mssql).is_some()
        );
    }

    #[test]
    fn marks_the_unterminated_quote_after_unicode_text() {
        let sql = Rope::from("SELECT 'Việt', 'unclosed");
        let diagnostic = syntax_diagnostic(&sql, DbEngine::Postgres).unwrap();
        assert_eq!(diagnostic.range.start.character, 15);
        assert_eq!(diagnostic.range.end.character, 16);
        assert!(diagnostic.message.contains("Unterminated"));
    }
}
