use crate::{
    models::{DbEngine, SqlResultSet},
    sql::{
        excel_import::{SqlMode, string_literal},
        utils::quote_identifier,
    },
};
use serde_json::Value;
use sqlparser::{
    ast::{SetExpr, Statement, TableFactor},
    dialect::{Dialect, MsSqlDialect, PostgreSqlDialect},
    parser::Parser,
};
use std::{collections::HashSet, fmt::Write, ops::Range};

pub(crate) fn source_table(sql: &str, engine: DbEngine) -> Option<(String, String)> {
    let dialect: &dyn Dialect = match engine {
        DbEngine::Postgres => &PostgreSqlDialect {},
        DbEngine::Mssql => &MsSqlDialect {},
    };
    let statements = Parser::parse_sql(dialect, sql).ok()?;
    let [Statement::Query(query)] = statements.as_slice() else {
        return None;
    };
    let SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    let [source] = select.from.as_slice() else {
        return None;
    };
    if query.with.is_some() || !source.joins.is_empty() {
        return None;
    }
    let TableFactor::Table {
        name, args: None, ..
    } = &source.relation
    else {
        return None;
    };
    let part = |id: &sqlparser::ast::Ident| {
        if engine == DbEngine::Postgres && id.quote_style.is_none() {
            id.value.to_ascii_lowercase()
        } else {
            id.value.clone()
        }
    };
    match name.0.as_slice() {
        [table] => Some((String::new(), part(table))),
        [schema, table] => Some((part(schema), part(table))),
        _ => None,
    }
}

pub(crate) struct ResultCopyOptions<'a> {
    pub engine: DbEngine,
    pub mode: SqlMode,
    pub schema: &'a str,
    pub table: &'a str,
    pub rows: Range<usize>,
    pub columns: Range<usize>,
    pub keys: &'a [usize],
}

pub(crate) fn generate_sql(
    set: &SqlResultSet,
    options: ResultCopyOptions<'_>,
) -> Result<String, String> {
    let ResultCopyOptions {
        engine,
        mode,
        schema,
        table,
        rows,
        columns,
        keys,
    } = options;
    let (schema, table) = (schema.trim(), table.trim());
    if table.is_empty() || schema.contains('\0') || table.contains('\0') {
        return Err("Enter a valid destination table.".into());
    }
    if rows.is_empty()
        || columns.is_empty()
        || rows.end > set.rows.len()
        || columns.end > set.columns.len()
    {
        return Err("Select cells or rows to copy.".into());
    }
    let keys = if mode == SqlMode::Update { keys } else { &[] };
    let values: Vec<_> = columns.filter(|column| !keys.contains(column)).collect();
    if mode == SqlMode::Update && (keys.is_empty() || values.is_empty()) {
        return Err("Choose a WHERE key and select at least one column to update.".into());
    }
    let mut names = HashSet::new();
    for &column in values.iter().chain(keys) {
        let name = set
            .columns
            .get(column)
            .ok_or("The key column is unavailable.")?;
        let identity = if engine == DbEngine::Mssql {
            name.to_ascii_lowercase()
        } else {
            name.clone()
        };
        if name.trim().is_empty() || name.contains('\0') || !names.insert(identity) {
            return Err("Result columns must have distinct, nonempty names.".into());
        }
    }
    let quote = |name: &str| quote_identifier(engine, name);
    let target = if schema.is_empty() {
        quote(table)
    } else {
        format!("{}.{}", quote(schema), quote(table))
    };
    let column_names = values
        .iter()
        .map(|&i| quote(&set.columns[i]))
        .collect::<Vec<_>>()
        .join(", ");
    let mut seen_keys = HashSet::new();
    let mut sql = String::new();
    for index in rows {
        let row = &set.rows[index];
        let cell = |column: usize| {
            row.get(&set.columns[column]).ok_or_else(|| {
                format!(
                    "Row {} is missing column {}.",
                    index + 1,
                    set.columns[column]
                )
            })
        };
        let literal = |column| {
            let kind = set
                .column_types
                .get(column)
                .map(String::as_str)
                .unwrap_or("");
            result_literal(engine, cell(column)?, kind)
        };
        match mode {
            SqlMode::Insert => {
                let literals = values
                    .iter()
                    .map(|&column| literal(column))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ");
                writeln!(
                    sql,
                    "INSERT INTO {target} ({column_names}) VALUES ({literals});"
                )
                .unwrap();
            }
            SqlMode::Update => {
                let mut predicates = Vec::new();
                for &key in keys {
                    if cell(key)?.is_null() {
                        return Err(format!("Row {} has a NULL in its WHERE key.", index + 1));
                    }
                    predicates.push(format!("{} = {}", quote(&set.columns[key]), literal(key)?));
                }
                let predicate = predicates.join(" AND ");
                if !seen_keys.insert(predicate.clone()) {
                    return Err(format!(
                        "Row {} repeats a WHERE key. Choose a unique key.",
                        index + 1
                    ));
                }
                let assignments = values
                    .iter()
                    .map(|&column| {
                        Ok(format!(
                            "{} = {}",
                            quote(&set.columns[column]),
                            literal(column)?
                        ))
                    })
                    .collect::<Result<Vec<_>, String>>()?
                    .join(", ");
                writeln!(sql, "UPDATE {target} SET {assignments} WHERE {predicate};").unwrap();
            }
        }
        if sql.len() > 20 * 1024 * 1024 {
            return Err("Generated SQL exceeds 20 MB. Select fewer rows.".into());
        }
    }
    Ok(sql)
}

fn result_literal(engine: DbEngine, value: &Value, kind: &str) -> Result<String, String> {
    match value {
        Value::Null => Ok("NULL".into()),
        Value::Bool(value) => Ok(match (engine, value) {
            (DbEngine::Postgres, true) => "TRUE",
            (DbEngine::Postgres, false) => "FALSE",
            (DbEngine::Mssql, true) => "1",
            (DbEngine::Mssql, false) => "0",
        }
        .into()),
        Value::Number(number) => Ok(number.to_string()),
        Value::String(value)
            if engine == DbEngine::Mssql
                && matches!(
                    kind.to_ascii_lowercase().as_str(),
                    "binary" | "varbinary" | "image"
                ) =>
        {
            if value
                .strip_prefix("0x")
                .is_some_and(|hex| hex.len() % 2 == 0 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                Ok(value.clone())
            } else {
                Err("The binary value could not be converted to SQL.".into())
            }
        }
        Value::String(value) => string_literal(engine, value),
        value => string_literal(engine, &value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn result() -> SqlResultSet {
        SqlResultSet {
            columns: vec!["record id".into(), "payload]".into(), "active".into()],
            column_types: vec!["bigint".into(), "nvarchar".into(), "bit".into()],
            rows: [
                json!({"record id": 1, "payload]": "O'Brien\\Việt", "active": true}),
                json!({"record id": 2, "payload]": null, "active": false}),
            ]
            .into_iter()
            .map(|row| row.as_object().unwrap().clone())
            .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn copies_selected_cells_as_insert_with_dialect_escaping() {
        let set = result();
        let sql = generate_sql(
            &set,
            ResultCopyOptions {
                engine: DbEngine::Postgres,
                mode: SqlMode::Insert,
                schema: "public",
                table: "Items",
                rows: 0..2,
                columns: 1..3,
                keys: &[],
            },
        )
        .unwrap();
        assert_eq!(
            sql,
            "INSERT INTO \"public\".\"Items\" (\"payload]\", \"active\") VALUES (E'O''Brien\\\\Việt', TRUE);\n\
             INSERT INTO \"public\".\"Items\" (\"payload]\", \"active\") VALUES (NULL, FALSE);\n"
        );
        assert_eq!(
            Parser::parse_sql(&PostgreSqlDialect {}, &sql)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn updates_only_selected_values_and_requires_unique_non_null_keys() {
        let mut set = result();
        let copy = |set: &SqlResultSet, keys: &[usize]| {
            generate_sql(
                set,
                ResultCopyOptions {
                    engine: DbEngine::Mssql,
                    mode: SqlMode::Update,
                    schema: "dbo",
                    table: "Items",
                    rows: 0..2,
                    columns: 1..3,
                    keys,
                },
            )
        };
        let sql = copy(&set, &[0, 2]).unwrap();
        assert!(sql.contains("UPDATE [dbo].[Items] SET [payload]]] = N'O''Brien\\Việt' WHERE [record id] = 1 AND [active] = 1;"));
        assert!(sql.contains("SET [payload]]] = NULL WHERE [record id] = 2 AND [active] = 0;"));
        assert_eq!(Parser::parse_sql(&MsSqlDialect {}, &sql).unwrap().len(), 2);
        assert!(copy(&set, &[]).is_err());
        set.rows[1].insert("record id".into(), json!(1));
        assert!(copy(&set, &[0]).is_err());
        set.rows[1].insert("record id".into(), Value::Null);
        assert!(copy(&set, &[0]).is_err());
    }

    #[test]
    fn suggests_a_destination_only_for_a_single_source_table() {
        assert_eq!(
            source_table("SELECT * FROM PUBLIC.\"Items\"", DbEngine::Postgres),
            Some(("public".into(), "Items".into()))
        );
        assert!(
            source_table("SELECT * FROM x JOIN y ON x.id = y.id", DbEngine::Postgres).is_none()
        );
        assert!(source_table("SELECT 1", DbEngine::Mssql).is_none());
    }
}
