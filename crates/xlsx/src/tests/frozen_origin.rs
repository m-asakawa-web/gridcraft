//! A frozen pane that starts at the sheet view's `topLeftCell`, not at column A.

use super::minimal;
use crate::read_xlsx;

#[test]
fn frozen_pane_starting_at_column_b_hides_the_scrolled_away_column_a() {
    let body = r#"<sheetViews><sheetView topLeftCell="B1"><pane xSplit="1" ySplit="17" topLeftCell="C18" activePane="bottomRight" state="frozen"/></sheetView></sheetViews>
      <cols><col min="1" max="1" width="3.5" customWidth="1"/><col min="2" max="2" width="5.5" customWidth="1"/></cols>
      <sheetData><row r="1"><c r="B1"><v>1</v></c></row></sheetData>"#;
    let (wb, _) = read_xlsx(&minimal(body, &[], "", "")).unwrap();
    let s = wb.sheet(0).unwrap();
    assert_eq!(s.freeze, Some((17, 2)), "column B is the frozen one; A sits left of it");
    assert!(s.is_col_hidden(0), "A is scrolled away");
    assert!(!s.is_col_hidden(1), "B stays shown with its stored width");
    assert!(s.col_width(1) > 30.0);
}

#[test]
fn frozen_pane_from_column_a_is_unchanged() {
    let body = r#"<sheetViews><sheetView><pane xSplit="1" ySplit="2" topLeftCell="B3" state="frozen"/></sheetView></sheetViews><sheetData/>"#;
    let (wb, _) = read_xlsx(&minimal(body, &[], "", "")).unwrap();
    let s = wb.sheet(0).unwrap();
    assert_eq!(s.freeze, Some((2, 1)));
    assert!(!s.is_col_hidden(0));
}
