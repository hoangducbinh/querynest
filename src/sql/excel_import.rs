//! Read Excel values and generate reviewable SQL without executing it.
use crate::{models::DbEngine, sql::utils::quote_identifier};
use calamine::{Data, Reader, open_workbook_auto};
use std::{collections::HashSet, fmt::Write, path::Path};

const MAX_CELLS: usize = 1_000_000;
const MAX_SQL_BYTES: usize = 20 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum CellValue {
    Empty,
    Text(String),
    Number(String),
    Bool(bool),
    DateTime(String),
}

impl CellValue {
    pub fn display(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Text(s) | Self::Number(s) | Self::DateTime(s) => s.clone(),
            Self::Bool(v) => v.to_string(),
        }
    }
}

#[derive(Debug)]
pub struct ExcelSheet {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<(usize, Vec<CellValue>)>,
}

pub fn sheet_names(path: &Path) -> Result<Vec<String>, String> {
    check_file_size(path)?;
    Ok(open_workbook_auto(path)
        .map_err(|e| e.to_string())?
        .sheet_names())
}

pub fn read_sheet(path: &Path, selected: Option<&str>) -> Result<ExcelSheet, String> {
    check_file_size(path)?;
    read_sheet_inner(path, selected)
}

fn check_file_size(path: &Path) -> Result<(), String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > 50 * 1024 * 1024 {
        return Err("Excel file exceeds the 50 MB import limit.".into());
    }
    Ok(())
}

fn read_sheet_inner(path: &Path, selected: Option<&str>) -> Result<ExcelSheet, String> {
    let mut workbook = open_workbook_auto(path).map_err(|e| e.to_string())?;
    let names = workbook.sheet_names();
    let name = selected
        .or_else(|| names.first().map(String::as_str))
        .ok_or("Workbook has no worksheets.")?
        .to_owned();
    let range = workbook.worksheet_range(&name).map_err(|e| e.to_string())?;
    let (height, width) = range.get_size();
    if height.saturating_mul(width) > MAX_CELLS {
        return Err(
            "Worksheet exceeds the 1,000,000 cell import limit. Split it into smaller sheets."
                .into(),
        );
    }
    let start_row = range.start().map_or(0, |(row, _)| row as usize);
    let mut source = range.rows();
    let header = source.next().ok_or("Worksheet is empty.")?;
    let headers: Vec<_> = header
        .iter()
        .map(|cell| cell.to_string().trim().to_owned())
        .collect();
    if headers.iter().any(String::is_empty) {
        return Err("The first data row must contain a non-empty header for every column.".into());
    }
    let formulas = workbook
        .worksheet_formula(&name)
        .map_err(|e| e.to_string())?;
    let start_column = range.start().map_or(0, |(_, col)| col as usize);
    let mut rows = Vec::new();
    for (index, row) in source.enumerate() {
        let row_number = start_row + index + 2;
        let mut values = Vec::with_capacity(width);
        for (col, value) in row.iter().enumerate() {
            let has_formula = formulas
                .get_value(((row_number - 1) as u32, (start_column + col) as u32))
                .is_some_and(|formula| !formula.is_empty());
            if has_formula && matches!(value, Data::Empty) {
                return Err(format!(
                    "Row {row_number}, column {} has a formula without a cached value. Recalculate and save it in Excel first.",
                    col + 1
                ));
            }
            values.push(
                convert_cell(value)
                    .map_err(|e| format!("Row {row_number}, column {}: {e}", col + 1))?,
            );
        }
        if values.iter().all(|cell| *cell == CellValue::Empty) {
            continue;
        }
        rows.push((row_number, values));
    }
    if rows.is_empty() {
        return Err("Worksheet has headers but no data rows.".into());
    }
    Ok(ExcelSheet {
        name,
        headers,
        rows,
    })
}

fn convert_cell(cell: &Data) -> Result<CellValue, String> {
    Ok(match cell {
        Data::Empty => CellValue::Empty,
        Data::String(s) => CellValue::Text(s.clone()),
        Data::Int(n) => CellValue::Number(n.to_string()),
        Data::Float(n) if n.is_finite() => CellValue::Number(n.to_string()),
        Data::Bool(v) => CellValue::Bool(*v),
        Data::DateTime(value) if !value.is_duration() => CellValue::DateTime(
            value
                .as_datetime()
                .ok_or("Invalid Excel date/time.")?
                .format("%Y-%m-%dT%H:%M:%S%.3f")
                .to_string(),
        ),
        Data::DateTimeIso(s) => CellValue::DateTime(s.clone()),
        Data::DurationIso(_) | Data::DateTime(_) => {
            return Err(
                "Elapsed durations are not supported. Convert the cell to text in Excel first."
                    .into(),
            );
        }
        Data::Error(e) => return Err(format!("Excel cell error: {e}")),
        Data::Float(_) => return Err("Non-finite number.".into()),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlMode {
    Insert,
    Update,
}

#[derive(Clone, Debug)]
pub struct ColumnMapping {
    pub source: usize,
    pub target: String,
    pub include: bool,
    pub key: bool,
    pub as_text: bool,
}

pub struct SqlImportOptions {
    pub engine: DbEngine,
    pub schema: String,
    pub table: String,
    pub mode: SqlMode,
    pub columns: Vec<ColumnMapping>,
}

pub(crate) fn string_literal(engine: DbEngine, value: &str) -> Result<String, String> {
    if value.contains('\0') {
        return Err("NUL characters cannot be represented as SQL text literals.".into());
    }
    let escaped = value.replace('\'', "''");
    Ok(match engine {
        DbEngine::Mssql => format!("N'{escaped}'"),
        DbEngine::Postgres => format!("E'{}'", escaped.replace('\\', "\\\\")),
    })
}

fn literal(engine: DbEngine, cell: &CellValue, as_text: bool) -> Result<String, String> {
    if matches!(cell, CellValue::Empty) {
        return Ok("NULL".into());
    }
    if as_text {
        return string_literal(engine, &cell.display());
    }
    match cell {
        CellValue::Text(s) | CellValue::DateTime(s) => string_literal(engine, s),
        CellValue::Number(n) => Ok(n.clone()),
        CellValue::Bool(v) => Ok(match engine {
            DbEngine::Mssql => {
                if *v {
                    "1"
                } else {
                    "0"
                }
            }
            DbEngine::Postgres => {
                if *v {
                    "TRUE"
                } else {
                    "FALSE"
                }
            }
        }
        .into()),
        CellValue::Empty => unreachable!(),
    }
}

pub fn generate_sql(sheet: &ExcelSheet, options: &SqlImportOptions) -> Result<String, String> {
    if options.table.contains('\0') || options.schema.contains('\0') {
        return Err("Destination identifiers cannot contain NUL characters.".into());
    }
    if sheet.rows.is_empty() {
        return Err("Worksheet has no data rows.".into());
    }
    if options.table.trim().is_empty() {
        return Err("Choose or enter a destination table.".into());
    }
    let columns: Vec<_> = options
        .columns
        .iter()
        .filter(|column| column.include)
        .collect();
    if columns.is_empty() {
        return Err("Select at least one column.".into());
    }
    let mut seen = HashSet::new();
    for column in &columns {
        let name = column.target.trim();
        let identity = if options.engine == DbEngine::Mssql {
            name.to_ascii_lowercase()
        } else {
            name.to_owned()
        };
        if name.is_empty() || name.contains('\0') || !seen.insert(identity) {
            return Err("Destination column names must be non-empty and unique.".into());
        }
        if column.source >= sheet.headers.len() {
            return Err("Column mapping is no longer valid.".into());
        }
    }
    let keys: Vec<_> = columns
        .iter()
        .filter(|column| column.key)
        .copied()
        .collect();
    let values: Vec<_> = columns
        .iter()
        .filter(|column| !column.key)
        .copied()
        .collect();
    if options.mode == SqlMode::Update && (keys.is_empty() || values.is_empty()) {
        return Err("UPDATE requires at least one key column and one non-key column.".into());
    }
    let quote = |name: &str| quote_identifier(options.engine, name.trim());
    let table = if options.schema.trim().is_empty() {
        quote(&options.table)
    } else {
        format!("{}.{}", quote(&options.schema), quote(&options.table))
    };
    let column_names = columns
        .iter()
        .map(|column| quote(&column.target))
        .collect::<Vec<_>>()
        .join(", ");
    let mut sql = String::from("-- Generated from Excel. Review before executing.\n");
    let mut seen_keys = HashSet::new();
    for (row_number, row) in &sheet.rows {
        let cell = |column: &ColumnMapping| row.get(column.source).unwrap_or(&CellValue::Empty);
        let render = |column: &ColumnMapping| {
            literal(options.engine, cell(column), column.as_text)
                .map_err(|e| format!("Excel row {row_number}, {}: {e}", column.target))
        };
        match options.mode {
            SqlMode::Insert => {
                let values = columns
                    .iter()
                    .map(|column| render(column))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ");
                writeln!(
                    sql,
                    "INSERT INTO {table} ({column_names}) VALUES ({values});"
                )
                .unwrap();
            }
            SqlMode::Update => {
                if keys
                    .iter()
                    .any(|column| matches!(cell(column), CellValue::Empty))
                {
                    return Err(format!(
                        "Excel row {row_number} has an empty key. UPDATE was not generated."
                    ));
                }
                let predicate = keys
                    .iter()
                    .map(|column| Ok(format!("{} = {}", quote(&column.target), render(column)?)))
                    .collect::<Result<Vec<_>, String>>()?
                    .join(" AND ");
                if !seen_keys.insert(predicate.clone()) {
                    return Err(format!("Duplicate UPDATE key at Excel row {row_number}."));
                }
                let assignments = values
                    .iter()
                    .map(|column| Ok(format!("{} = {}", quote(&column.target), render(column)?)))
                    .collect::<Result<Vec<_>, String>>()?
                    .join(", ");
                writeln!(sql, "UPDATE {table} SET {assignments} WHERE {predicate};").unwrap();
            }
        }
        if sql.len() > MAX_SQL_BYTES {
            return Err(
                "Generated SQL exceeds 20 MB. Split the worksheet into smaller sheets.".into(),
            );
        }
    }
    Ok(sql)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlparser::{
        dialect::{MsSqlDialect, PostgreSqlDialect},
        parser::Parser,
    };

    fn fixture() -> ExcelSheet {
        read_sheet(
            Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/excel-import.xlsx"
            )),
            Some("Customers"),
        )
        .unwrap()
    }

    fn options(sheet: &ExcelSheet, engine: DbEngine, mode: SqlMode) -> SqlImportOptions {
        SqlImportOptions {
            engine,
            schema: "weird]schema\"".into(),
            table: "table.name]x\"".into(),
            mode,
            columns: sheet
                .headers
                .iter()
                .enumerate()
                .map(|(source, target)| ColumnMapping {
                    source,
                    target: target.clone(),
                    include: true,
                    key: source == 0,
                    as_text: false,
                })
                .collect(),
        }
    }

    #[test]
    fn reads_real_workbook_sheets_unicode_types_and_cached_formulas() {
        let path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/excel-import.xlsx"
        ));
        assert_eq!(sheet_names(path).unwrap(), ["Empty", "Customers"]);
        assert!(read_sheet(path, Some("Empty")).is_err());
        let sheet = fixture();
        assert_eq!(sheet.rows.len(), 3);
        assert_eq!(sheet.rows[0].0, 2);
        assert_eq!(sheet.rows[0].1[0], CellValue::Text("001".into()));
        assert_eq!(
            sheet.rows[0].1[1],
            CellValue::Text("O'Brien Việt 😀".into())
        );
        assert_eq!(sheet.rows[0].1[2], CellValue::Number("12.5".into()));
        assert_eq!(sheet.rows[0].1[3], CellValue::Bool(true));
        assert!(
            matches!(&sheet.rows[0].1[4], CellValue::DateTime(s) if s.starts_with("2026-11-28"))
        );
        assert_eq!(sheet.rows[0].1[5], CellValue::Number("25".into()));
        assert_eq!(sheet.rows[2].1[1], CellValue::Empty);
    }

    #[test]
    fn inserts_escape_values_and_identifiers_and_parse_in_both_dialects() {
        let sheet = fixture();
        for engine in [DbEngine::Mssql, DbEngine::Postgres] {
            let sql = generate_sql(&sheet, &options(&sheet, engine, SqlMode::Insert)).unwrap();
            assert_eq!(sql.matches("INSERT INTO").count(), 3);
            assert!(sql.contains("O''Brien Việt 😀"));
            assert!(sql.contains("NULL"));
            assert!(sql.contains("12.5"));
            let statements = match engine {
                DbEngine::Mssql => {
                    assert!(sql.contains("N'001'"));
                    assert!(sql.contains("[weird]]schema\"].[table.name]]x\"]"));
                    Parser::parse_sql(&MsSqlDialect {}, &sql).unwrap()
                }
                DbEngine::Postgres => {
                    assert!(sql.contains("E'001'"));
                    assert!(sql.contains("C:\\\\imports\\\\new"));
                    Parser::parse_sql(&PostgreSqlDialect {}, &sql).unwrap()
                }
            };
            assert_eq!(statements.len(), 3);
        }
    }

    #[test]
    fn updates_require_keys_and_never_set_key_columns() {
        let sheet = fixture();
        let mut opts = options(&sheet, DbEngine::Mssql, SqlMode::Update);
        let sql = generate_sql(&sheet, &opts).unwrap();
        assert!(sql.contains("WHERE [Id] = N'001'"));
        assert!(!sql.contains("SET [Id]"));
        opts.columns[0].key = false;
        assert!(
            generate_sql(&sheet, &opts)
                .unwrap_err()
                .contains("key column")
        );
        opts.columns.iter_mut().for_each(|column| column.key = true);
        assert!(generate_sql(&sheet, &opts).is_err());
    }

    #[test]
    fn composite_keys_reject_null_and_duplicate_rows_and_mapping_rejects_duplicates() {
        let mut sheet = fixture();
        let mut opts = options(&sheet, DbEngine::Postgres, SqlMode::Update);
        opts.columns[3].key = true;
        let sql = generate_sql(&sheet, &opts).unwrap();
        assert!(sql.contains("\"Id\" = E'001' AND \"Active\" = TRUE"));
        sheet.rows[1].1[0] = CellValue::Empty;
        assert!(generate_sql(&sheet, &opts).unwrap_err().contains("row 3"));
        sheet.rows[1].1 = sheet.rows[0].1.clone();
        assert!(
            generate_sql(&sheet, &opts)
                .unwrap_err()
                .contains("Duplicate UPDATE key")
        );
        opts.mode = SqlMode::Insert;
        opts.columns[1].target = opts.columns[0].target.clone();
        assert!(generate_sql(&sheet, &opts).unwrap_err().contains("unique"));
    }

    #[test]
    fn text_override_skip_columns_and_invalid_excel_values_are_handled() {
        let sheet = fixture();
        let mut opts = options(&sheet, DbEngine::Mssql, SqlMode::Insert);
        opts.columns[2].as_text = true;
        opts.columns[5].include = false;
        let sql = generate_sql(&sheet, &opts).unwrap();
        assert!(sql.contains("N'12.5'"));
        assert!(!sql.contains("Computed"));
        assert!(convert_cell(&Data::Float(f64::NAN)).is_err());
        assert!(convert_cell(&Data::Error(calamine::CellErrorType::Div0)).is_err());
        assert!(string_literal(DbEngine::Postgres, "bad\0text").is_err());
        opts.columns
            .iter_mut()
            .for_each(|column| column.include = false);
        assert!(generate_sql(&sheet, &opts).is_err());
    }
}
