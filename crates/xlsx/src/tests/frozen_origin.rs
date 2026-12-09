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

#[test]
fn saving_puts_the_scrolled_away_column_back_as_the_file_had_it() {
    let body = r#"<sheetViews><sheetView topLeftCell="B1"><pane xSplit="1" ySplit="17" topLeftCell="C18" activePane="bottomRight" state="frozen"/></sheetView></sheetViews>
      <cols><col min="1" max="1" width="3.5" customWidth="1"/><col min="2" max="2" width="5.5" customWidth="1"/></cols>
      <sheetData><row r="1"><c r="B1"><v>1</v></c></row></sheetData>"#;
    let (wb, _) = read_xlsx(&minimal(body, &[], "", "")).unwrap();
    let out = crate::write_xlsx(&wb).unwrap();
    let sheet = part_text(&out, "xl/worksheets/sheet1.xml");
    let cols = &sheet[sheet.find("<cols>").unwrap()..sheet.find("</cols>").unwrap()];
    assert!(!cols.contains("hidden"), "column A is shown in the file, as it was: {cols}");
    assert!(sheet.contains(r#"topLeftCell="B1""#) && sheet.contains(r#"xSplit="1""#), "{sheet}");
    // Read again, it is the same frozen view.
    let (back, _) = read_xlsx(&out).unwrap();
    let s = back.sheet(0).unwrap();
    assert_eq!(s.freeze, wb.sheet(0).unwrap().freeze);
    assert!(s.is_col_hidden(0) && !s.is_col_hidden(1));
}

#[test]
fn a_column_the_user_unhid_is_saved_shown_with_the_pane_from_column_a() {
    let body = r#"<sheetViews><sheetView topLeftCell="B1"><pane xSplit="1" ySplit="2" topLeftCell="C3" activePane="bottomRight" state="frozen"/></sheetView></sheetViews>
      <sheetData><row r="1"><c r="B1"><v>1</v></c></row></sheetData>"#;
    let (mut wb, _) = read_xlsx(&minimal(body, &[], "", "")).unwrap();
    std::sync::Arc::make_mut(&mut wb.sheets[0]).cols.get_mut(&0).unwrap().hidden = false;
    let out = crate::write_xlsx(&wb).unwrap();
    let sheet = part_text(&out, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains(r#"xSplit="2""#), "what the user sees is what is saved: {sheet}");
}

fn part_text(bytes: &[u8], name: &str) -> String {
    use std::io::Read as _;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}
