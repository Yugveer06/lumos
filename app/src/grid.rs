//! Pages that show their items as tiles: where each goes, and which is next.

use crate::{GridRow, GridTile, LauncherWindow, LumosTheme, ResultItem, ResultSource, Results};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;

pub const COLUMNS: usize = 10;
/// Rows that Page Up and Page Down go.
const PAGE: i32 = 4;

/// First item and number of items.
type Row = (usize, usize);

thread_local! {
    static ROWS: RefCell<Vec<Row>> = const { RefCell::new(Vec::new()) };
}

/// Sections start a new row each. Expects their names on every item.
fn rows<'a>(sections: impl Iterator<Item = &'a SharedString>) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut previous = None;
    for (index, section) in sections.enumerate() {
        match rows.last_mut() {
            Some((_, count)) if previous == Some(section) && *count < COLUMNS => *count += 1,
            _ => rows.push((index, 1)),
        }
        previous = Some(section);
    }
    rows
}

pub fn lay_out(window: &LauncherWindow, items: &[ResultItem]) {
    let theme = window.global::<LumosTheme>();
    let (tile, gap) = (theme.get_tile_height(), theme.get_tile_gap());
    let rows = rows(items.iter().map(|item| &item.section));
    let mut top = 0.0;
    let mut previous = None;
    let shown: Vec<GridRow> = rows
        .iter()
        .map(|&(first, count)| {
            let section = &items[first].section;
            let starts_section = previous != Some(section);
            previous = Some(section);
            let tiles = items[first..first + count].iter().map(|item| GridTile {
                font: font(item.source).into(),
                text: item.icon_name.clone(),
            });
            let mut row = GridRow {
                top,
                first: first as i32,
                tiles: ModelRc::new(tiles.collect::<VecModel<_>>()),
                ..GridRow::default()
            };
            if starts_section {
                let rest = items[first..].iter();
                row.section_size = rest.take_while(|item| item.section == *section).count() as i32;
                row.section = section.clone();
                top += theme.get_section_height();
            }
            top += tile + gap;
            row
        })
        .collect();
    let results = window.global::<Results>();
    results.set_height(top);
    results.set_grid_rows(ModelRc::new(VecModel::from(shown)));
    ROWS.set(rows);
}

pub fn clear(window: &LauncherWindow) {
    if !ROWS.take().is_empty() {
        let results = window.global::<Results>();
        results.set_grid_rows(ModelRc::default());
    }
}

/// Left to choose a font, Windows draws some emoji without colour and many
/// symbols as empty boxes. An empty name stands for the usual font.
fn font(source: ResultSource) -> &'static str {
    match source {
        ResultSource::Emoji => "Segoe UI Emoji",
        ResultSource::Symbol => "Segoe UI Symbol",
        _ => "",
    }
}

pub fn row_of(index: usize) -> usize {
    ROWS.with_borrow(|rows| {
        rows.partition_point(|(first, _)| *first <= index)
            .saturating_sub(1)
    })
}

/// The item that many places away. Only single steps continue at the other end.
pub fn neighbor(index: i32, across: i32, down: i32) -> i32 {
    ROWS.with_borrow(|rows| next(rows, index, across, down))
}

pub fn page(direction: i32) -> i32 {
    direction * PAGE
}

fn next(rows: &[Row], index: i32, across: i32, down: i32) -> i32 {
    let Some(&(last_first, last_count)) = rows.last() else {
        return 0;
    };
    let count = (last_first + last_count) as i32;
    if across != 0 {
        return (index + across).rem_euclid(count);
    }
    let index = index.clamp(0, count - 1) as usize;
    let row = rows
        .partition_point(|(first, _)| *first <= index)
        .saturating_sub(1);
    let column = index - rows[row].0;
    let target = row as i32 + down;
    let last = rows.len() as i32 - 1;
    let target = if down.abs() == 1 {
        target.rem_euclid(last + 1)
    } else {
        target.clamp(0, last)
    };
    let (first, count) = rows[target as usize];
    (first + column.min(count - 1)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_start_new_rows() {
        let sections: Vec<SharedString> = [("a", 12), ("b", 3)]
            .into_iter()
            .flat_map(|(name, count)| std::iter::repeat_n(name.into(), count))
            .collect();
        assert_eq!(rows(sections.iter()), [(0, 10), (10, 2), (12, 3)]);
        assert!(rows([].iter()).is_empty());
    }

    #[test]
    fn moves_between_uneven_rows() {
        let rows = [(0, 10), (10, 2), (12, 3)];
        for (from, across, down, expected) in [
            (0, 1, 0, 1),
            (0, -1, 0, 14),
            (14, 1, 0, 0),
            (9, 1, 0, 10),
            (7, 0, 1, 11),
            (11, 0, 1, 13),
            (13, 0, 1, 1),
            (1, 0, -1, 13),
            (5, 0, 4, 14),
            (14, 0, -4, 2),
        ] {
            assert_eq!(next(&rows, from, across, down), expected, "{from}");
        }
        assert_eq!(next(&[], 0, 0, 1), 0);
    }
}
