use super::MaxLearningApp;
use crate::models::{DatabaseSchema, DbEngine, SqlSnippet};
use gpui::{Context, Task, WeakEntity, Window};
use gpui_component::{
    highlighter::{LanguageConfig, LanguageRegistry},
    input::{CompletionProvider, InputState, Rope, RopeExt},
};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    Range, TextEdit,
};
use sqlparser::{
    dialect::{Dialect, MsSqlDialect, PostgreSqlDialect},
    keywords::Keyword,
    tokenizer::{Token, Tokenizer, Whitespace},
};
use std::{collections::HashSet, ops::Range as ByteRange, sync::Once};
use unicode_normalization::UnicodeNormalization;

const MAX_SUGGESTIONS: usize = 24;
const SQL_KEYWORDS: &str = "SELECT FROM WHERE JOIN INNER LEFT RIGHT FULL CROSS OUTER ON USING     AS AND OR NOT NULL IS IN LIKE BETWEEN EXISTS CASE WHEN THEN ELSE END DISTINCT ALL     GROUP BY HAVING ORDER ASC DESC UNION INTERSECT EXCEPT WITH OVER PARTITION     INSERT INTO VALUES UPDATE SET DELETE MERGE CREATE ALTER DROP TABLE VIEW INDEX     PRIMARY KEY FOREIGN REFERENCES DEFAULT CONSTRAINT BEGIN COMMIT ROLLBACK     COUNT SUM AVG MIN MAX COALESCE NULLIF CAST ROW_NUMBER RANK DENSE_RANK";
const SQL_FUNCTIONS: &[&str] = &[
    "COUNT",
    "COUNT_BIG",
    "SUM",
    "AVG",
    "MIN",
    "MAX",
    "COALESCE",
    "NULLIF",
    "CAST",
    "ROW_NUMBER",
    "RANK",
    "DENSE_RANK",
    "ISNULL",
    "GETDATE",
    "GETUTCDATE",
    "SYSDATETIME",
    "DATEADD",
    "DATEDIFF",
    "DATEPART",
    "SUBSTRING",
    "CONCAT",
    "LEN",
    "NOW",
];

// The SQL grammar recovers from T-SQL TOP by parsing some tokens as
// identifiers or errors. Highlight those token ranges without styling the
// whole error node as a keyword.
const SQL_HIGHLIGHT_FALLBACK: &str = r#"
((identifier) @keyword
  (#match? @keyword "(?i)^(from|where|join|having|offset|fetch)$"))
((_ (field name: (identifier) @keyword) . (ERROR) @number)
  (#match? @keyword "(?i)^top$")
  (#match? @number "^[0-9]+$"))
((invocation (object_reference name: (identifier) @keyword))
  (#match? @keyword "(?i)^top$"))
((invocation (object_reference !schema name: (identifier) @function.builtin))
  (#match? @function.builtin "(?i)^(count|count_big|sum|avg|min|max|isnull|getdate|getutcdate|sysdatetime|dateadd|datediff|datepart|len|substring|concat|row_number|rank|dense_rank|serverproperty|object_id)$"))
((object_reference schema: (identifier) @namespace.system)
  (#match? @namespace.system "(?i)^(sys|information_schema)$"))
([(literal) (ERROR)] @number
  (#match? @number "^[+-]?[0-9]+([.][0-9]+)?([eE][+-]?[0-9]+)?$"))
"#;

pub(super) fn register_sql_language() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        let grammar_highlights = tree_sitter_sequel::HIGHLIGHTS_QUERY
            .replace(
                "(field\n  name: (identifier) @field)",
                r#"((field name: (identifier) @field)
                    (#not-match? @field "(?i)^(top|from|where|join|having|offset|fetch)$"))"#,
            )
            .replace(
                "(object_reference\n  name: (identifier) @type)",
                r#"((object_reference name: (identifier) @type)
                    (#not-match? @type "(?i)^(top|count|count_big|sum|avg|min|max|isnull|getdate|getutcdate|sysdatetime|dateadd|datediff|datepart|len|substring|concat|row_number|rank|dense_rank|serverproperty|object_id)$"))"#,
            )
            .replace(
                "(invocation\n  (object_reference\n    name: (identifier) @function.call))",
                r#"((invocation (object_reference name: (identifier) @function.call))
                    (#not-match? @function.call "(?i)^(top|count|count_big|sum|avg|min|max|isnull|getdate|getutcdate|sysdatetime|dateadd|datediff|datepart|len|substring|concat|row_number|rank|dense_rank|serverproperty|object_id)$"))"#,
            );
        let highlights = format!("{SQL_HIGHLIGHT_FALLBACK}\n{grammar_highlights}");
        LanguageRegistry::singleton().register_keyword_recovery("sql", recover_query_keywords);
        LanguageRegistry::singleton().register(
            "sql",
            &LanguageConfig::new(
                "sql",
                tree_sitter_sequel::LANGUAGE.into(),
                vec![],
                &highlights,
                "",
                "",
            ),
        );
    });
}

fn recover_query_keywords(text: &Rope) -> Vec<ByteRange<usize>> {
    let source = text.to_string();
    let mut tokens = Vec::new();
    // Retain tokens before an incomplete string or quoted identifier.
    let _ = Tokenizer::new(&MsSqlDialect {}, &source).tokenize_with_location_into_buf(&mut tokens);
    let mut offsets = source
        .char_indices()
        .scan((1, 1), |location, (offset, ch)| {
            let current = *location;
            if ch == '\n' {
                *location = (location.0 + 1, 1);
            } else {
                location.1 += 1;
            }
            Some((current, offset))
        });
    let mut select_head = false;
    tokens
        .into_iter()
        .filter_map(|token| {
            let (word, keyword) = match &token.token {
                Token::Whitespace(_) => return None,
                Token::Word(word) if word.quote_style.is_none() => (&word.value, word.keyword),
                _ => return None,
            };
            let is_keyword = matches!(
                keyword,
                Keyword::SELECT
                    | Keyword::FROM
                    | Keyword::WHERE
                    | Keyword::JOIN
                    | Keyword::INNER
                    | Keyword::LEFT
                    | Keyword::RIGHT
                    | Keyword::FULL
                    | Keyword::CROSS
                    | Keyword::OUTER
                    | Keyword::ON
                    | Keyword::USING
                    | Keyword::AS
                    | Keyword::AND
                    | Keyword::OR
                    | Keyword::NOT
                    | Keyword::NULL
                    | Keyword::IS
                    | Keyword::IN
                    | Keyword::LIKE
                    | Keyword::ILIKE
                    | Keyword::BETWEEN
                    | Keyword::EXISTS
                    | Keyword::CASE
                    | Keyword::WHEN
                    | Keyword::THEN
                    | Keyword::ELSE
                    | Keyword::END
                    | Keyword::DISTINCT
                    | Keyword::ALL
                    | Keyword::GROUP
                    | Keyword::BY
                    | Keyword::HAVING
                    | Keyword::ORDER
                    | Keyword::ASC
                    | Keyword::DESC
                    | Keyword::LIMIT
                    | Keyword::OFFSET
                    | Keyword::FETCH
                    | Keyword::NEXT
                    | Keyword::ONLY
                    | Keyword::ROWS
                    | Keyword::UNION
                    | Keyword::INTERSECT
                    | Keyword::EXCEPT
                    | Keyword::WITH
                    | Keyword::OVER
                    | Keyword::PARTITION
                    | Keyword::INSERT
                    | Keyword::INTO
                    | Keyword::VALUES
                    | Keyword::UPDATE
                    | Keyword::SET
                    | Keyword::DELETE
                    | Keyword::MERGE
                    | Keyword::CREATE
                    | Keyword::ALTER
                    | Keyword::DROP
                    | Keyword::TRUNCATE
                    | Keyword::TABLE
                    | Keyword::VIEW
                    | Keyword::INDEX
                    | Keyword::PRIMARY
                    | Keyword::KEY
                    | Keyword::FOREIGN
                    | Keyword::REFERENCES
                    | Keyword::DEFAULT
                    | Keyword::CONSTRAINT
                    | Keyword::BEGIN
                    | Keyword::COMMIT
                    | Keyword::ROLLBACK
                    | Keyword::EXEC
                    | Keyword::EXECUTE
                    | Keyword::DECLARE
                    | Keyword::RETURNING
            ) || (select_head && keyword == Keyword::TOP);
            select_head = match keyword {
                Keyword::SELECT => true,
                Keyword::ALL | Keyword::DISTINCT => select_head,
                _ => false,
            };
            if !is_keyword {
                return None;
            }
            let location = (token.span.start.line, token.span.start.column);
            let (actual, start) = offsets.find(|&(position, _)| position >= location)?;
            let end = start + word.len();
            (actual == location
                && source
                    .get(start..end)
                    .is_some_and(|value| value.eq_ignore_ascii_case(word)))
            .then_some(start..end)
        })
        .collect()
}

pub(super) struct SqlCompletion {
    app: WeakEntity<MaxLearningApp>,
    tab_id: String,
}

impl SqlCompletion {
    pub fn new(app: WeakEntity<MaxLearningApp>, tab_id: String) -> Self {
        Self { app, tab_id }
    }
}

fn identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$' | '#' | '@')
}

fn triggers_sql_completion(edit: &str) -> bool {
    let mut chars = edit.chars();
    match (chars.next(), chars.next()) {
        (None, _) => true, // Refresh after deletion.
        (Some(ch), None) => identifier_char(ch) || matches!(ch, '.' | ' '),
        _ => false,
    }
}

impl CompletionProvider for SqlCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut Context<InputState>,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let text = text.clone();
        let app = self.app.clone();
        let tab_id = self.tab_id.clone();

        // Wait until the input event has finished before reading app state.
        cx.spawn(async move |_, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(8)).await;
            let start = offset.saturating_sub(
                text.chars_at(offset)
                    .reversed()
                    .take_while(|&ch| identifier_char(ch))
                    .map(char::len_utf8)
                    .sum(),
            );
            let end = offset
                + text
                    .chars_at(offset)
                    .take_while(|&ch| identifier_char(ch))
                    .map(char::len_utf8)
                    .sum::<usize>();
            let prefix = text.slice(start..offset).to_string().to_lowercase();
            let line = text.offset_to_position(offset).line as usize;
            let context_start = text.line_start_offset(line.saturating_sub(24));
            let context_end = if line + 24 < text.lines_len() {
                text.line_end_offset(line + 24)
            } else {
                text.len()
            };
            let before = text.slice(context_start..start).to_string();
            let after = text.slice(end..context_end).to_string();
            let range = Range::new(text.offset_to_position(start), text.offset_to_position(end));

            let items = app
                .read_with(cx, |app, _| {
                    let owner = app.workspaces.iter().find_map(|workspace| {
                        let tab = workspace.sql_tabs.iter().find(|tab| tab.id == tab_id)?;
                        Some((workspace, tab))
                    });
                    let target = owner.and_then(|(workspace, tab)| {
                        let connection = app.sql_tab_connection(workspace, tab)?;
                        let database = tab.target_database(&connection.source.config.database);
                        let schema = if connection.source.config.database == database {
                            Some(&connection.schema)
                        } else {
                            connection.database_schemas.get(database)
                        };
                        Some((connection.source.kind, schema))
                    });
                    let engine = target
                        .map(|(engine, _)| engine)
                        .or_else(|| owner.map(|(workspace, _)| workspace.source.kind))
                        .unwrap_or(DbEngine::Postgres);
                    let dialect: &dyn Dialect = match engine {
                        DbEngine::Mssql => &MsSqlDialect {},
                        DbEngine::Postgres => &PostgreSqlDialect {},
                    };
                    let Some(context) = completion_context(dialect, &before, &after) else {
                        return Vec::new();
                    };
                    if context.qualifier.is_none()
                        && !context.relation_position
                        && !context.on_position
                        && (prefix.is_empty()
                            || app.preferences.snippets_enabled
                                && before
                                    .rsplit('\n')
                                    .next()
                                    .is_some_and(|line| line.trim().is_empty())
                                && after
                                    .split('\n')
                                    .next()
                                    .is_some_and(|line| line.trim().is_empty())
                                && matches_snippet_prefix(
                                    &app.preferences.global_snippets,
                                    &prefix,
                                ))
                    {
                        return Vec::new();
                    }
                    if context.on_position
                        && let Some((engine, Some(schema))) = target
                    {
                        let suggestions =
                            join_conditions(engine, schema, &context.relations, &prefix, range);
                        if !suggestions.is_empty() {
                            return suggestions;
                        }
                    }
                    let mut items = collect_items(
                        target,
                        &prefix,
                        context.qualifier.as_deref(),
                        context.relation_position,
                        &context.relations,
                        context.join_position,
                        range,
                    );
                    items.truncate(MAX_SUGGESTIONS);
                    items
                })
                .unwrap_or_default();
            Ok(CompletionResponse::Array(items))
        })
    }

    fn abbreviation_expansion(
        &self,
        text: &Rope,
        offset: usize,
        cx: &mut Context<InputState>,
    ) -> Option<(ByteRange<usize>, String)> {
        let app = self.app.upgrade()?;
        let app = app.read(cx);
        if !app.preferences.snippets_enabled {
            return None;
        }
        let (workspace, tab) = app.workspaces.iter().find_map(|workspace| {
            let tab = workspace
                .sql_tabs
                .iter()
                .find(|tab| tab.id == self.tab_id)?;
            Some((workspace, tab))
        })?;
        let engine = app
            .sql_tab_connection(workspace, tab)
            .unwrap_or(workspace)
            .source
            .kind;
        let (range, snippet) =
            exact_snippet(text, offset, &app.preferences.global_snippets, engine)?;
        Some((range, snippet.body_for_engine(engine).to_owned()))
    }

    fn supports_inline_completion(&self) -> bool {
        false
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut Context<InputState>) -> bool {
        triggers_sql_completion(new_text)
    }
}

fn exact_snippet<'a>(
    text: &Rope,
    offset: usize,
    snippets: &'a [SqlSnippet],
    engine: DbEngine,
) -> Option<(ByteRange<usize>, &'a SqlSnippet)> {
    let line = text.offset_to_position(offset).line as usize;
    let line_start = text.line_start_offset(line);
    let before_cursor = text.slice(line_start..offset).to_string();
    let abbreviation = before_cursor.trim_start();
    if abbreviation.is_empty()
        || !text
            .slice(offset..text.line_end_offset(line))
            .chars()
            .all(char::is_whitespace)
    {
        return None;
    }
    let (typed, telex) = telex_snippet_prefix(abbreviation);
    let snippet = snippets.iter().find(|snippet| {
        !snippet.body.trim().is_empty()
            && (snippet.prefix.eq_ignore_ascii_case(typed)
                || telex
                    .as_deref()
                    .is_some_and(|telex| snippet.prefix.eq_ignore_ascii_case(telex)))
    })?;
    let start = offset - abbreviation.len();
    let context_start = text.line_start_offset(line.saturating_sub(24));
    let before = text.slice(context_start..start).to_string();
    let dialect: &dyn Dialect = match engine {
        DbEngine::Mssql => &MsSqlDialect {},
        DbEngine::Postgres => &PostgreSqlDialect {},
    };
    let context = completion_context(dialect, &before, "")?;
    if context.qualifier.is_some() || context.relation_position || context.on_position {
        return None;
    }
    Some((start..offset, snippet))
}

fn telex_snippet_prefix(abbreviation: &str) -> (&str, Option<String>) {
    if abbreviation.is_ascii() {
        return (abbreviation, None);
    }

    fn recover(word: &str) -> Option<String> {
        let mut base = String::new();
        let mut tone = None;
        for ch in word.nfd() {
            let key = match ch {
                '\u{0301}' => 's',
                '\u{0300}' => 'f',
                '\u{0309}' => 'r',
                '\u{0303}' => 'x',
                '\u{0323}' => 'j',
                ch if ch.is_ascii_alphanumeric() || ch == '_' => {
                    base.push(ch);
                    continue;
                }
                _ => return None,
            };
            if tone.replace(key).is_some() {
                return None;
            }
        }
        base.push(tone?);
        Some(base)
    }

    // A second typing attempt may follow the already committed Vietnamese text.
    let suffix_start = abbreviation
        .char_indices()
        .rfind(|&(_, ch)| !ch.is_ascii())
        .map_or(0, |(offset, ch)| offset + ch.len_utf8());
    let (first, retry) = abbreviation.split_at(suffix_start);
    if !retry.is_empty()
        && recover(first).is_some_and(|recovered| recovered.eq_ignore_ascii_case(retry))
    {
        return (retry, None);
    }
    (abbreviation, recover(abbreviation))
}

fn matches_snippet_prefix(snippets: &[SqlSnippet], prefix: &str) -> bool {
    let (typed, telex) = telex_snippet_prefix(prefix);
    snippets.iter().any(|snippet| {
        let abbreviation = snippet.prefix.to_ascii_lowercase();
        !snippet.body.trim().is_empty()
            && (abbreviation.starts_with(typed)
                || telex.as_deref().is_some_and(|telex| abbreviation == telex))
    })
}

struct Relation {
    schema: Option<String>,
    name: String,
    alias: Option<String>,
    joined: bool,
    before_cursor: bool,
}

struct SqlContext {
    qualifier: Option<String>,
    relation_position: bool,
    join_position: bool,
    on_position: bool,
    relations: Vec<Relation>,
}

fn completion_context(dialect: &dyn Dialect, before: &str, after: &str) -> Option<SqlContext> {
    let before = Tokenizer::new(dialect, before).tokenize().ok()?;
    if matches!(before.last(), Some(Token::Whitespace(Whitespace::SingleLineComment { comment, .. }))
        if !comment.ends_with(['\n', '\r']))
    {
        return None;
    }
    let statement: Vec<_> = before
        .iter()
        .rev()
        .take_while(|token| **token != Token::SemiColon)
        .filter(|token| !matches!(token, Token::Whitespace(_)))
        .collect();
    let qualifier = match statement.as_slice() {
        [Token::Period, Token::Word(word), ..] => Some(word.value.clone()),
        _ => None,
    };
    let relation_keyword = |token: &Token| {
        matches!(token, Token::Word(word)
        if matches!(word.keyword, Keyword::FROM | Keyword::JOIN | Keyword::UPDATE | Keyword::INTO | Keyword::TABLE))
    };
    let relation_position = match statement.as_slice() {
        [Token::Period, Token::Word(_), token, ..] => relation_keyword(token),
        [token, ..] => relation_keyword(token),
        [] => false,
    };
    let is_keyword =
        |token: &Token, keyword| matches!(token, Token::Word(word) if word.keyword == keyword);
    let join_position = match statement.as_slice() {
        [token, ..] if is_keyword(token, Keyword::JOIN) => true,
        [Token::Period, Token::Word(_), token, ..] => is_keyword(token, Keyword::JOIN),
        _ => false,
    };
    let on_position = statement
        .first()
        .is_some_and(|token| is_keyword(token, Keyword::ON));
    let before_count = statement.len();
    let mut relations = Vec::new();
    let following = Tokenizer::new(dialect, after)
        .tokenize()
        .unwrap_or_default();
    let tokens: Vec<_> = statement
        .into_iter()
        .rev()
        .chain(
            following
                .iter()
                .take_while(|token| **token != Token::SemiColon)
                .filter(|token| !matches!(token, Token::Whitespace(_))),
        )
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        if !relation_keyword(token) {
            continue;
        }
        let relation = &tokens[index + 1..];
        let (schema, name, tail) = match relation {
            [
                Token::Word(schema),
                Token::Period,
                Token::Word(name),
                tail @ ..,
            ] => (Some(schema.value.clone()), name, tail),
            [Token::Word(name), tail @ ..] => (None, name, tail),
            _ => continue,
        };
        let tail = match tail {
            [Token::Word(word), tail @ ..] if word.keyword == Keyword::AS => tail,
            _ => tail,
        };
        let alias = match tail {
            [Token::Word(word), ..] if word.keyword == Keyword::NoKeyword => {
                Some(word.value.clone())
            }
            _ => None,
        };
        relations.push(Relation {
            schema,
            name: name.value.clone(),
            alias,
            joined: is_keyword(token, Keyword::JOIN),
            before_cursor: index < before_count,
        });
    }
    Some(SqlContext {
        qualifier,
        relation_position,
        join_position,
        on_position,
        relations,
    })
}

fn completion_identifier(engine: DbEngine, name: &str) -> String {
    let mut chars = name.chars();
    let plain = chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if plain
        && !SQL_KEYWORDS
            .split_whitespace()
            .any(|word| word.eq_ignore_ascii_case(name))
        && (engine == DbEngine::Mssql || !name.bytes().any(|ch| ch.is_ascii_uppercase()))
    {
        name.to_owned()
    } else {
        crate::sql::utils::quote_identifier(DbEngine::Postgres, name)
    }
}

fn resolve_relation<'a>(
    schema: &'a DatabaseSchema,
    relation: &Relation,
) -> Option<&'a crate::models::TableDefinition> {
    let mut matches = schema.tables.iter().filter(|table| {
        table.name.eq_ignore_ascii_case(&relation.name)
            && relation.schema.as_ref().is_none_or(|name| {
                table
                    .schema
                    .as_ref()
                    .is_some_and(|schema| schema.eq_ignore_ascii_case(name))
            })
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn join_conditions(
    engine: DbEngine,
    schema: &DatabaseSchema,
    relations: &[Relation],
    prefix: &str,
    range: Range,
) -> Vec<CompletionItem> {
    let Some((joined_index, joined)) = relations
        .iter()
        .enumerate()
        .rfind(|(_, relation)| relation.before_cursor && relation.joined)
    else {
        return Vec::new();
    };
    let Some(joined_table) = resolve_relation(schema, joined) else {
        return Vec::new();
    };
    let qualifier = |relation: &Relation| {
        completion_identifier(engine, relation.alias.as_deref().unwrap_or(&relation.name))
    };
    let joined_name = qualifier(joined);
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for prior in relations[..joined_index].iter().rev() {
        let Some(prior_table) = resolve_relation(schema, prior) else {
            continue;
        };
        let prior_name = qualifier(prior);
        for foreign_key in &schema.relationships {
            let (left, right) = if foreign_key.source_table == prior_table.id
                && foreign_key.target_table == joined_table.id
            {
                (&foreign_key.source_columns, &foreign_key.target_columns)
            } else if foreign_key.target_table == prior_table.id
                && foreign_key.source_table == joined_table.id
            {
                (&foreign_key.target_columns, &foreign_key.source_columns)
            } else {
                continue;
            };
            if left.is_empty() || left.len() != right.len() {
                continue;
            }
            let predicate = left
                .iter()
                .zip(right)
                .map(|(a, b)| {
                    let left = prior_table.columns.iter().find(|column| &column.id == a)?;
                    let right = joined_table.columns.iter().find(|column| &column.id == b)?;
                    Some(format!(
                        "{prior_name}.{} = {joined_name}.{}",
                        completion_identifier(engine, &left.name),
                        completion_identifier(engine, &right.name)
                    ))
                })
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join(" AND "));
            if let Some(predicate) = predicate
                && predicate.to_lowercase().starts_with(prefix)
                && seen.insert(predicate.clone())
            {
                items.push(CompletionItem {
                    label: predicate.clone(),
                    detail: Some("Foreign key".into()),
                    kind: Some(CompletionItemKind::REFERENCE),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                        range,
                        new_text: predicate,
                    })),
                    ..Default::default()
                });
                if items.len() == MAX_SUGGESTIONS {
                    return items;
                }
            }
        }
    }
    items
}

fn collect_items(
    target: Option<(DbEngine, Option<&DatabaseSchema>)>,
    prefix: &str,
    qualifier: Option<&str>,
    after_table_keyword: bool,
    relations: &[Relation],
    join_position: bool,
    range: Range,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut add =
        |name: &str, detail: &str, kind: CompletionItemKind, qualified: Option<String>| {
            let lower = name.to_lowercase();
            if items.len() < MAX_SUGGESTIONS
                && lower.starts_with(prefix)
                && (kind != CompletionItemKind::KEYWORD || lower != prefix)
            {
                let insertion =
                    qualified.unwrap_or_else(|| match target.map(|(engine, _)| engine) {
                        Some(engine) if kind != CompletionItemKind::KEYWORD => {
                            completion_identifier(engine, name)
                        }
                        _ => name.to_owned(),
                    });
                if !seen.insert(insertion.clone()) {
                    return false;
                }
                items.push(CompletionItem {
                    label: name.to_owned(),
                    detail: Some(detail.to_owned()),
                    kind: Some(kind),
                    filter_text: Some(prefix.to_owned()),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                        range,
                        new_text: insertion,
                    })),
                    ..Default::default()
                });
            }
            items.len() >= MAX_SUGGESTIONS
        };
    if !after_table_keyword && let Some((_, Some(schema))) = target {
        for relation in relations.iter().filter(|relation| {
            qualifier.is_none_or(|name| {
                relation
                    .alias
                    .as_ref()
                    .unwrap_or(&relation.name)
                    .eq_ignore_ascii_case(name)
            })
        }) {
            for table in schema.tables.iter().filter(|table| {
                table.name.eq_ignore_ascii_case(&relation.name)
                    && relation.schema.as_ref().is_none_or(|name| {
                        table
                            .schema
                            .as_ref()
                            .is_some_and(|schema| schema.eq_ignore_ascii_case(name))
                    })
            }) {
                for column in &table.columns {
                    if add(
                        &column.name,
                        &column.data_type,
                        CompletionItemKind::FIELD,
                        None,
                    ) {
                        return items;
                    }
                }
            }
        }
    }
    if !after_table_keyword
        && qualifier.is_some_and(|name| {
            relations.iter().any(|relation| {
                relation
                    .alias
                    .as_ref()
                    .is_some_and(|alias| alias.eq_ignore_ascii_case(name))
            })
        })
    {
        return items;
    }
    if qualifier.is_none() && !after_table_keyword {
        for keyword in SQL_KEYWORDS.split_whitespace() {
            let is_func = SQL_FUNCTIONS
                .iter()
                .any(|f| f.eq_ignore_ascii_case(keyword));
            let (detail, kind) = if is_func {
                ("Function", CompletionItemKind::FUNCTION)
            } else {
                ("SQL", CompletionItemKind::KEYWORD)
            };
            if add(keyword, detail, kind, None) {
                return items;
            }
        }
        let dialect_words = match target.map(|(engine, _)| engine) {
            Some(DbEngine::Postgres) => "LIMIT OFFSET RETURNING ILIKE SERIAL NOW TRUE FALSE",
            Some(DbEngine::Mssql) => "TOP OFFSET FETCH NEXT EXEC GO GETDATE ISNULL NVARCHAR",
            None => "",
        };
        for word in dialect_words.split_whitespace() {
            let is_func = SQL_FUNCTIONS.iter().any(|f| f.eq_ignore_ascii_case(word));
            let (detail, kind) = if is_func {
                ("Function", CompletionItemKind::FUNCTION)
            } else {
                ("Dialect", CompletionItemKind::KEYWORD)
            };
            if add(word, detail, kind, None) {
                return items;
            }
        }
    }
    if let Some((engine, Some(schema))) = target {
        let default_schema = match engine {
            DbEngine::Postgres => "public",
            DbEngine::Mssql => "dbo",
        };
        let used: HashSet<_> = if join_position {
            relations
                .iter()
                .filter(|relation| relation.before_cursor)
                .filter_map(|relation| resolve_relation(schema, relation))
                .map(|table| table.id.as_str())
                .collect()
        } else {
            HashSet::new()
        };
        let mut related = HashSet::new();
        if !used.is_empty() {
            for fk in &schema.relationships {
                if used.contains(fk.source_table.as_str()) {
                    related.insert(fk.target_table.as_str());
                }
                if used.contains(fk.target_table.as_str()) {
                    related.insert(fk.source_table.as_str());
                }
            }
        }
        let tables = schema
            .tables
            .iter()
            .filter(|table| related.contains(table.id.as_str()))
            .chain(
                schema
                    .tables
                    .iter()
                    .filter(|table| !related.contains(table.id.as_str())),
            );
        for table in tables {
            let table_schema = table.schema.as_deref().unwrap_or(default_schema);
            if !qualifier.is_none_or(|q| q.eq_ignore_ascii_case(table_schema))
                || !table.name.to_lowercase().starts_with(prefix)
            {
                continue;
            }
            let kind = if table.is_view() { "View" } else { "Table" };
            let qualified = qualifier.is_none().then(|| {
                format!(
                    "{}.{}",
                    completion_identifier(engine, table_schema),
                    completion_identifier(engine, &table.name)
                )
            });
            let relation_note = if related.contains(table.id.as_str()) {
                " · FK"
            } else {
                ""
            };
            if add(
                &table.name,
                &format!("{kind} · {table_schema}{relation_note}"),
                CompletionItemKind::CLASS,
                qualified,
            ) {
                return items;
            }
        }
        if qualifier.is_none() {
            for name in &schema.schemas {
                if add(name, "Schema", CompletionItemKind::MODULE, None) {
                    return items;
                }
            }
        }
        if !after_table_keyword && qualifier.is_some() {
            for table in &schema.tables {
                if qualifier.is_none_or(|q| q.eq_ignore_ascii_case(&table.name)) {
                    for column in &table.columns {
                        if add(
                            &column.name,
                            &column.data_type,
                            CompletionItemKind::FIELD,
                            None,
                        ) {
                            return items;
                        }
                    }
                }
            }
        }
        // Fallback substring matching for columns & tables when prefix >= 2 chars
        if items.len() < MAX_SUGGESTIONS && prefix.chars().count() >= 2 {
            if !after_table_keyword {
                for relation in relations.iter().filter(|relation| {
                    qualifier.is_none_or(|name| {
                        relation
                            .alias
                            .as_ref()
                            .unwrap_or(&relation.name)
                            .eq_ignore_ascii_case(name)
                    })
                }) {
                    for table in schema.tables.iter().filter(|table| {
                        table.name.eq_ignore_ascii_case(&relation.name)
                            && relation.schema.as_ref().is_none_or(|name| {
                                table
                                    .schema
                                    .as_ref()
                                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
                            })
                    }) {
                        for column in &table.columns {
                            let lower = column.name.to_lowercase();
                            if !lower.starts_with(prefix) && lower.contains(prefix) {
                                let insertion = completion_identifier(engine, &column.name);
                                if seen.insert(insertion.clone()) {
                                    items.push(CompletionItem {
                                        label: column.name.clone(),
                                        detail: Some(column.data_type.clone()),
                                        kind: Some(CompletionItemKind::FIELD),
                                        filter_text: Some(prefix.to_owned()),
                                        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                                            range,
                                            new_text: insertion,
                                        })),
                                        ..Default::default()
                                    });
                                    if items.len() >= MAX_SUGGESTIONS {
                                        return items;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            for table in &schema.tables {
                let table_schema = table.schema.as_deref().unwrap_or(default_schema);
                let lower = table.name.to_lowercase();
                if qualifier.is_none_or(|q| q.eq_ignore_ascii_case(table_schema))
                    && !lower.starts_with(prefix)
                    && lower.contains(prefix)
                {
                    let kind = if table.is_view() { "View" } else { "Table" };
                    let insertion = if qualifier.is_none() {
                        format!(
                            "{}.{}",
                            completion_identifier(engine, table_schema),
                            completion_identifier(engine, &table.name)
                        )
                    } else {
                        completion_identifier(engine, &table.name)
                    };
                    if seen.insert(insertion.clone()) {
                        items.push(CompletionItem {
                            label: table.name.clone(),
                            detail: Some(format!("{kind} · {table_schema}")),
                            kind: Some(CompletionItemKind::CLASS),
                            filter_text: Some(prefix.to_owned()),
                            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                                range,
                                new_text: insertion,
                            })),
                            ..Default::default()
                        });
                        if items.len() >= MAX_SUGGESTIONS {
                            return items;
                        }
                    }
                }
            }
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::highlighter::{HighlightTheme, SyntaxHighlighter};

    #[test]
    fn automatic_completion_follows_identifiers_qualification_and_deletion() {
        for edit in ["a", "ệ", "_", "@", "#", ".", " ", ""] {
            assert!(triggers_sql_completion(edit), "{edit:?}");
        }
        for edit in [";", "(", ")", "'", ",", "\n", "SELECT", "a b"] {
            assert!(!triggers_sql_completion(edit), "{edit:?}");
        }
    }

    #[test]
    fn sql_language_highlights_select() {
        register_sql_language();
        let text = "SELECT 1;";
        let mut highlighter = SyntaxHighlighter::new("sql");
        highlighter.update(None, &Rope::from_str(text));
        let styles = highlighter.styles(&(0..text.len()), &HighlightTheme::default_light());
        assert!(
            styles
                .iter()
                .any(|(range, style)| *range == (0..6) && style.color.is_some())
        );
    }

    #[test]
    fn highlighting_survives_deleting_a_table_name_from_a_qualified_reference() {
        register_sql_language();
        // Use a multi-chunk rope, where an out-of-range Tree-sitter byte offset can panic.
        let mut sql = "SELECT 1;\n".repeat(200);
        sql.push_str("SELECT * FROM StressTest.BigOrders");
        let mut highlighter = SyntaxHighlighter::new("sql");
        highlighter.update(None, &Rope::from_str(&sql));

        for suffix in ["BigOrders", ".", "StressTest"] {
            let old_len = sql.len();
            let start = old_len - suffix.len();
            sql.truncate(start);
            highlighter.update_after_edit(start..old_len, start, &Rope::from_str(&sql));
            let styles = highlighter.styles(&(0..sql.len()), &HighlightTheme::default_light());
            assert!(styles.iter().all(|(range, _)| range.end <= sql.len()));
        }
        let context =
            completion_context(&MsSqlDialect {}, "SELECT * FROM StressTest.", "").unwrap();
        assert_eq!(context.qualifier.as_deref(), Some("StressTest"));
        assert!(context.relation_position);
    }

    #[test]
    fn sql_palette_uses_readable_dark_category_colors() {
        register_sql_language();
        let source = "SELECT COUNT(*) FROM sys.objects WHERE name = 'report'; -- comment";
        let theme =
            crate::ui::theme::appearance_highlight_theme(crate::appearance::ThemeChoice::DarkPlus);
        let mut highlighter = SyntaxHighlighter::new("sql");
        highlighter.update(None, &Rope::from_str(source));
        let styles = highlighter.styles(&(0..source.len()), &theme);
        for (token, rgb) in [
            ("SELECT", 0x569cd6),
            ("COUNT", 0xdcdcaa),
            ("sys", 0x4ec9b0),
            ("'report'", 0xce9178),
            ("-- comment", 0x74a065),
        ] {
            let start = source.find(token).unwrap();
            assert!(
                styles.iter().any(|(range, style)| {
                    range.start <= start
                        && range.end >= start + token.len()
                        && style.color.is_some_and(|color| {
                            let expected: gpui::Hsla = gpui::rgb(rgb).into();
                            (color.h - expected.h).abs() < 0.001
                                && (color.s - expected.s).abs() < 0.001
                                && (color.l - expected.l).abs() < 0.001
                        })
                }),
                "missing muted category color for {token}"
            );
        }
    }

    #[test]
    fn sql_server_top_highlights_the_limit_and_from_clause() {
        register_sql_language();
        let mut theme = HighlightTheme::default_light();
        std::sync::Arc::make_mut(&mut theme).style.syntax.number =
            Some(serde_json::from_value(serde_json::json!({ "color": "#75601e" })).unwrap());
        let mut highlighter = SyntaxHighlighter::new("sql");
        for sql in [
            "select top 100 * from StressTest.BigOrders",
            "SELECT TOP (100) * FROM dbo.Users WHERE Active = 1",
        ] {
            let lower = sql.to_ascii_lowercase();
            highlighter.update(None, &Rope::from_str(sql));
            let styles = highlighter.styles(&(0..sql.len()), &theme);
            for (word, kind) in [("top", "keyword"), ("100", "number"), ("from", "keyword")] {
                let start = lower.find(word).unwrap();
                let end = start + word.len();
                let expected = theme.style(kind).unwrap().color;
                assert!(expected.is_some());
                assert!(
                    styles.iter().any(|(range, style)| {
                        range.start <= start && range.end >= end && style.color == expected
                    }),
                    "missing {kind} color for {word} in {sql}",
                );
            }
        }
    }

    #[test]
    fn sql_server_colors_every_keyword_in_consecutive_selects_without_semicolons() {
        register_sql_language();
        let sql = concat!(
            "select * from SalesLT.ProductDescription\n",
            "select top 1000 * from StressTest.BigOrders\n",
            "select * from SalesLT.ProductDescription\n",
            "select * from SalesLT.ProductDescription\n",
            "select top 1000 * from StressTest.BigOrders\n",
            "select top 1000 * from StressTest.BigOrders where OrderID > 10 order by OrderID desc",
        );
        let mut highlighter = SyntaxHighlighter::new("sql");
        highlighter.update(None, &Rope::from_str(sql));
        let theme =
            crate::ui::theme::appearance_highlight_theme(crate::appearance::ThemeChoice::DarkPlus);
        let keyword_color = theme.style("keyword").unwrap().color;
        let mut start = 0;
        for line in sql.lines() {
            let end = start + line.len();
            let styles = highlighter.styles(&(start..end), &theme);
            for keyword in ["select", "top", "from", "where", "order", "by", "desc"] {
                if let Some(offset) = line.find(keyword) {
                    let offset = start + offset;
                    assert!(
                        styles.iter().any(|(span, style)| {
                            span.start <= offset
                                && span.end >= offset + keyword.len()
                                && style.color == keyword_color
                        }),
                        "missing {keyword} color on {line} at {offset}"
                    );
                }
            }
            start = end + 1;
        }
    }

    #[test]
    fn keyword_recovery_keeps_comments_strings_and_quoted_identifiers_out() {
        let sql = "SELECT 'đỏ top from', [select] FROM t -- select top from\n/* from */ SELECT TOP 1 * FROM t";
        let keywords: Vec<_> = recover_query_keywords(&Rope::from_str(sql))
            .into_iter()
            .map(|range| &sql[range])
            .collect();
        assert_eq!(keywords, ["SELECT", "FROM", "SELECT", "TOP", "FROM"]);
    }

    #[test]
    fn joins_prioritize_foreign_keys_and_complete_composite_conditions_with_aliases() {
        let schema: DatabaseSchema = serde_json::from_str(
            r#"{
            "tables":[
                {"id":"x","name":"Audit","schema":"dbo"},
                {"id":"o","name":"Orders","schema":"dbo","columns":[
                    {"id":"o:1","name":"CustomerId","type":"int"},
                    {"id":"o:2","name":"RegionId","type":"int"}]},
                {"id":"c","name":"Customers","schema":"dbo","columns":[
                    {"id":"c:1","name":"Id","type":"int"},
                    {"id":"c:2","name":"RegionId","type":"int"}]}
            ],
            "relationships":[{"id":"fk","sourceTable":"o","targetTable":"c",
                "sourceColumns":["o:1","o:2"],"targetColumns":["c:1","c:2"]}]
        }"#,
        )
        .unwrap();
        let dialect = MsSqlDialect {};
        let before_join =
            completion_context(&dialect, "SELECT * FROM dbo.Orders o JOIN ", "").unwrap();
        assert!(before_join.join_position);
        let tables = collect_items(
            Some((DbEngine::Mssql, Some(&schema))),
            "",
            None,
            true,
            &before_join.relations,
            true,
            Range::default(),
        );
        assert_eq!(tables[0].label, "Customers");
        let before_on = completion_context(
            &dialect,
            "SELECT * FROM dbo.Orders o JOIN dbo.Customers AS c ON ",
            "",
        )
        .unwrap();
        assert!(before_on.on_position);
        let conditions = join_conditions(
            DbEngine::Mssql,
            &schema,
            &before_on.relations,
            "",
            Range::default(),
        );
        assert_eq!(
            conditions[0].label,
            "o.CustomerId = c.Id AND o.RegionId = c.RegionId"
        );
    }

    #[test]
    fn finds_exact_snippets_after_vietnamese_telex_input() {
        let mut snippet = crate::models::default_sql_snippets().remove(0);
        snippet.prefix = "ij".into();
        let snippets = [snippet];

        for abbreviation in ["ij", "ị", "i\u{0323}", "ịij"] {
            let source = format!("SELECT '😀';\n  {abbreviation}");
            let text = Rope::from_str(&source);
            let (range, snippet) =
                exact_snippet(&text, source.len(), &snippets, DbEngine::Postgres).unwrap();
            assert_eq!(&source[range], abbreviation);
            assert_eq!(snippet.prefix, "ij");
        }
        for source in ["i", "SELECT ị", "-- ị", "FROM\n  ị", "/*\nị"] {
            let text = Rope::from_str(source);
            assert!(exact_snippet(&text, source.len(), &snippets, DbEngine::Postgres).is_none());
        }
        let text = Rope::from_str("ij trailing");
        assert!(exact_snippet(&text, 2, &snippets, DbEngine::Postgres).is_none());
    }

    #[test]
    fn snippet_completion_expands_dbforge_abbreviations_and_keeps_custom_sql() {
        let defaults = crate::models::default_sql_snippets();
        let preview = defaults
            .iter()
            .find(|snippet| snippet.prefix == "ssf")
            .unwrap();
        let replacement = |snippets: &[SqlSnippet], prefix: &str, engine| {
            exact_snippet(&Rope::from_str(prefix), prefix.len(), snippets, engine)
                .unwrap()
                .1
                .body_for_engine(engine)
                .to_owned()
        };
        assert_eq!(
            replacement(&defaults, "ssf", DbEngine::Mssql),
            "SELECT * FROM "
        );
        assert_eq!(
            replacement(&defaults, "ssf", DbEngine::Postgres),
            preview.body
        );
        assert_eq!(
            replacement(&defaults, "addcolumn", DbEngine::Mssql),
            "ALTER TABLE table_name\nADD column_name varchar(100);"
        );

        let mut custom = preview.clone();
        custom.body = "SELECT 1;".into();
        assert_eq!(replacement(&[custom], "ssf", DbEngine::Mssql), "SELECT 1;");
        assert!(matches_snippet_prefix(&defaults, "ss"));
        assert!(matches_snippet_prefix(&defaults, "ssf"));
        assert!(!matches_snippet_prefix(&defaults, "ssx"));
    }

    #[test]
    fn completions_filter_keywords_and_respect_the_catalog_context() {
        let range = Range::default();
        let keywords = collect_items(None, "sel", None, false, &[], false, range);
        assert_eq!(
            keywords.first().map(|item| item.label.as_str()),
            Some("SELECT")
        );

        let schema: DatabaseSchema = serde_json::from_str(
            r#"{
            "schemas":["public"],
            "tables":[{"id":"public.Users","name":"Users","schema":"public",
                       "columns":[{"id":"name","name":"name","type":"text"}]}]
        }"#,
        )
        .unwrap();
        let target = Some((DbEngine::Postgres, Some(&schema)));
        let tables = collect_items(target, "us", Some("public"), true, &[], false, range);
        assert_eq!(tables.len(), 1);
        let Some(CompletionTextEdit::Edit(edit)) = &tables[0].text_edit else {
            panic!("missing edit")
        };
        assert_eq!(edit.new_text, "\"Users\"");
        let unqualified = collect_items(target, "us", None, true, &[], false, range);
        let Some(CompletionTextEdit::Edit(edit)) = &unqualified[0].text_edit else {
            panic!("missing qualified edit")
        };
        assert_eq!(edit.new_text, "public.\"Users\"");

        let mut two_schemas = schema.clone();
        let mut other_table = schema.tables[0].clone();
        other_table.schema = Some("audit".into());
        two_schemas.tables.push(other_table);
        let matching = collect_items(
            Some((DbEngine::Mssql, Some(&two_schemas))),
            "us",
            None,
            true,
            &[],
            false,
            range,
        );
        let edits: Vec<_> = matching
            .iter()
            .filter_map(|item| match item.text_edit.as_ref()? {
                CompletionTextEdit::Edit(edit) => Some(edit.new_text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(edits, ["public.Users", "audit.Users"]);
        let columns = collect_items(target, "", Some("Users"), false, &[], false, range);
        assert_eq!(
            columns.first().map(|item| item.label.as_str()),
            Some("name")
        );
        let context = completion_context(
            &PostgreSqlDialect {},
            "SELECT u.",
            " FROM public.\"Users\" AS u;",
        )
        .unwrap();
        let columns = collect_items(
            target,
            "",
            context.qualifier.as_deref(),
            false,
            &context.relations,
            false,
            range,
        );
        assert_eq!(
            columns.first().map(|item| item.label.as_str()),
            Some("name")
        );
        assert!(completion_context(&PostgreSqlDialect {}, "SELECT 1; -- ", "").is_none());
        assert!(completion_context(&PostgreSqlDialect {}, "/* comment\n", "").is_none());
        assert!(
            completion_context(&PostgreSqlDialect {}, "SELECT '--' FROM ", "")
                .unwrap()
                .relation_position
        );
    }
}
