use crate::{models::SqlResultSet, sql::utils::format_cell_raw};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionKind {
    Cells,
    Rows,
    Columns,
    All,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSelection {
    pub anchor: Cell,
    pub focus: Cell,
    pub kind: SelectionKind,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellRect {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
}

impl CellSelection {
    pub fn new(row: usize, column: usize, kind: SelectionKind) -> Self {
        Self {
            anchor: Cell { row, column },
            focus: Cell { row, column },
            kind,
        }
    }

    pub fn extend_drag(&mut self, row: Option<usize>, column: Option<usize>) -> bool {
        let next = match (self.kind, row, column) {
            (SelectionKind::Cells, Some(row), Some(column)) => Cell { row, column },
            (SelectionKind::Rows, Some(row), _) => Cell { row, ..self.focus },
            (SelectionKind::Columns, _, Some(column)) => Cell {
                column,
                ..self.focus
            },
            _ => return false,
        };
        if self.focus == next {
            return false;
        }
        self.focus = next;
        true
    }

    pub fn bounds(self, rows: usize, columns: usize) -> Option<CellRect> {
        if rows == 0 || columns == 0 {
            return None;
        }
        let range =
            |a: usize, b: usize, limit: usize| a.min(b).min(limit - 1)..a.max(b).min(limit - 1) + 1;
        Some(CellRect {
            rows: if matches!(self.kind, SelectionKind::Columns | SelectionKind::All) {
                0..rows
            } else {
                range(self.anchor.row, self.focus.row, rows)
            },
            columns: if matches!(self.kind, SelectionKind::Rows | SelectionKind::All) {
                0..columns
            } else {
                range(self.anchor.column, self.focus.column, columns)
            },
        })
    }
}

pub fn copy_region(
    set: &SqlResultSet,
    selection: CellSelection,
    headers: bool,
    csv: bool,
) -> String {
    let Some(rect) = selection.bounds(set.rows.len(), set.columns.len()) else {
        return String::new();
    };
    // A single cell pastes exactly as returned by the server, including newlines.
    if !headers && !csv && rect.rows.len() == 1 && rect.columns.len() == 1 {
        return set.rows[rect.rows.start]
            .get(&set.columns[rect.columns.start])
            .map(format_cell_raw)
            .unwrap_or_default();
    }
    let delimiter = if csv { ',' } else { '\t' };
    let mut output = String::new();
    if headers {
        for (index, column) in rect.columns.clone().enumerate() {
            if index > 0 {
                output.push(delimiter);
            }
            append_escaped(&mut output, &set.columns[column], delimiter);
        }
    }
    for (index, row) in rect.rows.enumerate() {
        if headers || index > 0 {
            output.push('\n');
        }
        for (index, column) in rect.columns.clone().enumerate() {
            if index > 0 {
                output.push(delimiter);
            }
            match set.rows[row].get(&set.columns[column]) {
                Some(serde_json::Value::String(value)) => {
                    append_escaped(&mut output, value, delimiter);
                }
                Some(value) => append_escaped(&mut output, &format_cell_raw(value), delimiter),
                None => {}
            }
        }
    }
    output
}

fn append_escaped(output: &mut String, value: &str, delimiter: char) {
    if value.contains([delimiter, '\r', '\n', '"']) {
        output.push('"');
        // Copy spans between quotes without allocating an escaped cell string.
        for (index, part) in value.split('"').enumerate() {
            if index > 0 {
                output.push_str("\"\"");
            }
            output.push_str(part);
        }
        output.push('"');
    } else {
        output.push_str(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exports_escape_headers_empty_cells_and_delimiters_exactly() {
        let set = SqlResultSet {
            columns: vec!["a\"b".into(), "missing".into(), "value".into()],
            rows: vec![
                json!({"a\"b": "x,y", "value": "\"hello\"\nViệt"})
                    .as_object()
                    .unwrap()
                    .clone(),
                json!({"a\"b": null, "value": true})
                    .as_object()
                    .unwrap()
                    .clone(),
            ],
            ..Default::default()
        };
        let selection = CellSelection::new(0, 0, SelectionKind::All);
        assert_eq!(
            copy_region(&set, selection, true, true),
            "\"a\"\"b\",missing,value\n\"x,y\",,\"\"\"hello\"\"\nViệt\"\n,,true"
        );
        assert_eq!(
            copy_region(&set, selection, false, false),
            "x,y\t\t\"\"\"hello\"\"\nViệt\"\n\t\ttrue"
        );
    }

    #[test]
    fn dragging_only_updates_axes_supported_by_the_selection_and_pointer_target() {
        let mut cells = CellSelection::new(4, 5, SelectionKind::Cells);
        assert!(!cells.extend_drag(Some(2), None));
        assert!(!cells.extend_drag(None, Some(2)));
        assert!(cells.extend_drag(Some(2), Some(2)));
        assert!(!cells.extend_drag(Some(2), Some(2)));
        assert_eq!(cells.anchor, Cell { row: 4, column: 5 });
        assert_eq!(cells.focus, Cell { row: 2, column: 2 });

        let mut rows = CellSelection::new(4, 0, SelectionKind::Rows);
        assert!(rows.extend_drag(Some(2), Some(5)));
        assert_eq!(rows.focus, Cell { row: 2, column: 0 });

        let mut columns = CellSelection::new(0, 4, SelectionKind::Columns);
        assert!(!columns.extend_drag(Some(5), None));
        assert!(columns.extend_drag(Some(5), Some(2)));
        assert_eq!(columns.focus, Cell { row: 0, column: 2 });
    }
    #[test]
    fn reverse_drag_rows_columns_and_empty_results_have_correct_bounds() {
        let mut selection = CellSelection::new(8, 6, SelectionKind::Cells);
        selection.focus = Cell { row: 2, column: 1 };
        assert_eq!(
            selection.bounds(10, 8),
            Some(CellRect {
                rows: 2..9,
                columns: 1..7
            })
        );
        selection.kind = SelectionKind::Rows;
        assert_eq!(selection.bounds(10, 8).unwrap().columns, 0..8);
        selection.kind = SelectionKind::Columns;
        assert_eq!(selection.bounds(10, 8).unwrap().rows, 0..10);
        assert_eq!(selection.bounds(0, 8), None);
        selection.focus = Cell {
            row: usize::MAX,
            column: usize::MAX,
        };
        assert_eq!(selection.bounds(3, 2).unwrap().columns, 1..2);
    }
    #[test]
    fn copy_preserves_null_unicode_precision_newlines_and_only_selected_cells() {
        let long = "Tiếng Việt 😀\n\t\"quoted\"".repeat(100);
        let set = SqlResultSet {
            columns: vec!["id".into(), "text".into(), "amount".into()],
            rows: vec![
                json!({"id":1,"text":long,"amount":"9999999999999999.0001"})
                    .as_object()
                    .unwrap()
                    .clone(),
                json!({"id":2,"text":null,"amount":"0.01"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ],
            ..Default::default()
        };
        let mut selection = CellSelection::new(0, 1, SelectionKind::Cells);
        assert_eq!(copy_region(&set, selection, false, false), long);
        selection.focus = Cell { row: 1, column: 2 };
        let copied = copy_region(&set, selection, true, false);
        assert!(copied.starts_with("text\tamount\n\""));
        assert!(copied.contains("9999999999999999.0001"));
        assert!(copied.ends_with("\n\t0.01"));
        assert!(!copied.starts_with("id"));
        assert!(copy_region(&set, selection, true, true).starts_with("text,amount\n"));
    }
}
