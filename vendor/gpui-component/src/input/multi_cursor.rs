//! Byte-based edit planning shared by the editor and its regression tests.
use std::ops::Range;

/// Build a vertical set of carets with the pointer's row as the active one.
/// The caller resolves the desired column in each row, clamping short lines.
pub(super) fn vertical_carets(
    anchor_row: usize,
    pointer_row: usize,
    mut offset_at: impl FnMut(usize) -> usize,
) -> Vec<Range<usize>> {
    let primary = offset_at(pointer_row);
    std::iter::once(primary..primary)
        .chain(
            (anchor_row.min(pointer_row)..=anchor_row.max(pointer_row))
                .filter(|row| *row != pointer_row)
                .map(|row| {
                    let offset = offset_at(row);
                    offset..offset
                }),
        )
        .collect()
}

/// Keep the active range first and merge overlapping edits, but not adjacent selections.
pub(super) fn normalize(ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let Some(primary) = ranges.first() else {
        return Vec::new();
    };
    let mut sorted = ranges.to_vec();
    sorted.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in sorted {
        if let Some(last) = merged.last_mut()
            && (range.start < last.end
                || range == *last
                || (range.is_empty() && range.start == last.end)
                || (last.start == last.end && last.start == range.start))
        {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    if let Some(index) = merged
        .iter()
        .position(|range| range.start <= primary.start && range.end >= primary.end)
    {
        let active = merged.remove(index);
        merged.insert(0, active);
    }
    merged
}

/// Replace selected ranges in one contiguous span, preserving text in between.
/// `base` is the span's byte offset in the original document.
pub(super) fn replacement(
    span: &str,
    base: usize,
    ranges: &[Range<usize>],
    inserted: &str,
) -> (String, Vec<Range<usize>>) {
    let mut ordered: Vec<_> = ranges.iter().enumerate().collect();
    ordered.sort_by_key(|(_, range)| range.start);
    let mut output = String::with_capacity(span.len());
    let mut inserted_ranges = vec![0..0; ranges.len()];
    let mut previous = base;
    for (index, range) in ordered {
        output.push_str(&span[previous - base..range.start - base]);
        let start = base + output.len();
        output.push_str(inserted);
        inserted_ranges[index] = start..start + inserted.len();
        previous = range.end;
    }
    output.push_str(&span[previous - base..]);
    (output, inserted_ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_drag_adds_semicolons_without_selecting_intervening_text() {
        let original = ["SELECT 1", "SELECT 2", "SELECT 3", "SELECT 4", "SELECT 5"].join("\n");
        let carets = vertical_carets(0, 4, |row| row * 9 + 8);
        assert_eq!(carets.len(), 5);
        assert_eq!(carets[0], 44..44);
        assert_eq!(
            replacement(&original, 0, &carets, ";").0,
            [
                "SELECT 1;",
                "SELECT 2;",
                "SELECT 3;",
                "SELECT 4;",
                "SELECT 5;"
            ]
            .join("\n")
        );
        assert_eq!(vertical_carets(4, 0, |row| row * 9 + 8)[0], 8..8);
    }

    #[test]
    fn vertical_drag_handles_empty_short_and_unicode_lines_and_shrinks_on_reverse() {
        let lines = ["Việt 😀", "a", "", "longer line"];
        let mut offset = 0;
        let starts: Vec<_> = lines
            .iter()
            .map(|line| {
                let start = offset;
                offset += line.len() + 1;
                start
            })
            .collect();
        let at_column = |row: usize| {
            starts[row]
                + lines[row]
                    .chars()
                    .take(6)
                    .map(char::len_utf8)
                    .sum::<usize>()
        };
        let carets = vertical_carets(3, 0, at_column);
        let text = lines.join("\n");
        assert_eq!(
            replacement(&text, 0, &carets, ";").0,
            "Việt 😀;\na;\n;\nlonger; line"
        );
        assert_eq!(vertical_carets(3, 2, at_column).len(), 2);
        assert_eq!(vertical_carets(3, 3, at_column).len(), 1);
    }

    #[test]
    fn inserts_semicolons_on_five_sql_lines_and_keeps_all_carets() {
        let sql = ["SELECT * FROM public.test"; 5].join("\n");
        let ranges: Vec<_> = sql
            .match_indices("test")
            .map(|(start, _)| start + 4..start + 4)
            .collect();
        let (edited, inserted) = replacement(&sql, 0, &ranges, ";");
        assert_eq!(edited, ["SELECT * FROM public.test;"; 5].join("\n"));
        assert_eq!(inserted.len(), 5);
        let carets: Vec<_> = inserted.iter().map(|range| range.end..range.end).collect();
        let (edited, _) = replacement(&edited, 0, &carets, " -- done");
        assert_eq!(edited, ["SELECT * FROM public.test; -- done"; 5].join("\n"));
    }

    #[test]
    fn unicode_multiline_paste_and_ime_replace_each_composing_range() {
        let original = "😀 a\nViệt a";
        let mut ranges = vec![original.len()..original.len(), 6..6];
        let (composing, marked) = replacement(original, 0, &ranges, "a");
        let (composed, marks) = replacement(&composing, 0, &marked, "ế");
        assert_eq!(composed, "😀 aế\nViệt aế");
        ranges = marks.iter().map(|range| range.end..range.end).collect();
        let (pasted, _) = replacement(&composed, 0, &ranges, "\nSQL");
        assert_eq!(pasted, "😀 aế\nSQL\nViệt aế\nSQL");
    }

    #[test]
    fn overlapping_deletions_merge_but_adjacent_replacements_stay_distinct() {
        assert_eq!(normalize(&[4..4, 3..5, 0..1, 0..1]), [3..5, 0..1]);
        let ranges = normalize(&[0..1, 1..2]);
        assert_eq!(replacement("aa", 0, &ranges, "X").0, "XX");
        let merged = normalize(&[3..3, 3..3]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0], 3..3);
        assert_eq!(replacement("abc", 10, &[12..13, 10..11], "").0, "b");
    }

    #[test]
    fn edit_spans_keep_absolute_offsets_when_primary_is_not_first() {
        let (new, inserted) = replacement("a--b", 100, &[104..104, 100..100], "😀");
        assert_eq!(new, "😀a--b😀");
        assert_eq!(inserted, [108..112, 100..104]);
        let merged = normalize(&[0..0, 0..1]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0], 0..1);
    }
}
