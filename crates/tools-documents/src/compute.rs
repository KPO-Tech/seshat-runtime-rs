//! The values of the formulas of a workbook, computed with the formula engine, so that the file carries them.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use super::xlsx::{Cell, SheetSpec};
use seshat_tools_calc::{Context, ErrorCode, Value, evaluate, parse};

/// The cells of a workbook being described, as a context the engine reads.
pub(super) struct Grid<'a> {
    sheets: &'a [SheetSpec],
    values: RefCell<HashMap<(usize, u32, u16), Value>>,
    active: RefCell<HashSet<(usize, u32, u16)>>,
}

impl<'a> Grid<'a> {
    pub(super) fn new(sheets: &'a [SheetSpec]) -> Self {
        Self {
            sheets,
            values: RefCell::default(),
            active: RefCell::default(),
        }
    }

    /// The text of the formula in a cell, if it holds one.
    pub(super) fn formula_of(cell: &Cell) -> Option<&str> {
        match cell {
            Cell::Text(text) if text.starts_with('=') => Some(text),
            _ => None,
        }
    }

    /// The value of a cell of sheet number `index`: what it holds, or what its formula computes.
    pub(super) fn value(&self, index: usize, row: u32, column: u16) -> Value {
        let Some(cell) = self
            .sheets
            .get(index)
            .and_then(|sheet| sheet.rows.get(usize::try_from(row).ok()?))
            .and_then(|cells| cells.get(usize::from(column)))
        else {
            return Value::Empty;
        };
        match cell {
            Cell::Number(number) => Value::Number(*number),
            Cell::Bool(value) => Value::Bool(*value),
            Cell::Empty(()) => Value::Empty,
            Cell::Text(text) if !text.starts_with('=') => Value::Text(text.clone()),
            Cell::Text(text) => self.compute(index, row, column, text),
        }
    }

    fn compute(&self, index: usize, row: u32, column: u16, text: &str) -> Value {
        let key = (index, row, column);
        if let Some(value) = self.values.borrow().get(&key) {
            return value.clone();
        }
        if !self.active.borrow_mut().insert(key) {
            return Value::Error(ErrorCode::Circular);
        }
        let value = match parse(text) {
            Ok(formula) => evaluate(&formula, self, &self.sheets[index].name),
            Err(_) => Value::Error(ErrorCode::Value),
        };
        self.active.borrow_mut().remove(&key);
        self.values.borrow_mut().insert(key, value.clone());
        value
    }
}

impl Context for Grid<'_> {
    fn cell(&self, sheet: &str, row: u32, column: u16) -> Value {
        let wanted = sheet.to_lowercase();
        match self.sheets.iter().position(|spec| spec.name.to_lowercase() == wanted) {
            Some(index) => self.value(index, row, column),
            None => Value::Error(ErrorCode::Ref),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Grid;
    use seshat_tools_calc::{ErrorCode, Value};

    fn sheets(json: serde_json::Value) -> Vec<super::SheetSpec> {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn formulas_read_each_other_across_sheets_and_cycles_are_caught() {
        let all = sheets(serde_json::json!([
            {"name": "Inputs", "rows": [["Rate", 0.08], ["Capital", 1000]]},
            {"name": "My Plan", "rows": [
                ["Gain", "=Inputs!B2*Inputs!B1", "=B1*2", "=D1"],
                ["Loop", "=C2", "=B2", "=SUM(B1:C1)"]
            ]}
        ]));
        let grid = Grid::new(&all);
        assert_eq!(grid.value(1, 0, 1), Value::Number(80.0));
        assert_eq!(grid.value(1, 0, 2), Value::Number(160.0));
        assert_eq!(grid.value(1, 1, 1), Value::Error(ErrorCode::Circular));
        assert_eq!(grid.value(1, 1, 3), Value::Number(240.0));
        assert_eq!(grid.value(1, 0, 0), Value::Text("Gain".into()));
        assert_eq!(grid.value(0, 40, 40), Value::Empty);
    }
}
