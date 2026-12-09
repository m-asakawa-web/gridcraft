//! Column widths are stored in units of the Normal font's digit width, so a Japanese workbook in
//! MS PGothic 11 (8 px digits) is wider than the same numbers in Calibri 11 (7 px digits).

use crate::{read_xlsx, write_xlsx};

const STYLES_REL: &str =
    r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#;

fn styles(font: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="{font}"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs></styleSheet>"#
    )
}

fn book(font: &str, format_pr: &str, cols: &str) -> Vec<u8> {
    let body = format!(r#"{format_pr}<cols>{cols}</cols><sheetData/>"#);
    let styles = styles(font);
    crate::tests::minimal(&body, &[("xl/styles.xml", styles.as_str())], STYLES_REL, "")
}

fn widths(bytes: &[u8]) -> (f32, Vec<f32>) {
    let (wb, _) = read_xlsx(bytes).unwrap();
    let sheet = wb.sheet(0).unwrap();
    (sheet.default_col_width, (1..=3).map(|c| sheet.col_width(c - 1)).collect())
}

#[test]
fn ms_pgothic_widths_are_measured_in_eight_pixel_digits() {
    // Excel's own file for a Japanese book: baseColWidth 8 and defaultColWidth 9 are 72 px.
    let japanese = book(
        "ＭＳ Ｐゴシック",
        r#"<sheetFormatPr baseColWidth="8" defaultColWidth="9" defaultRowHeight="18"/>"#,
        r#"<col min="1" max="1" width="6.625" customWidth="1"/><col min="2" max="2" width="2.625" customWidth="1"/>"#,
    );
    let (default, cols) = widths(&japanese);
    assert_eq!(default, 72.0);
    assert_eq!(cols[0], 53.0);
    assert_eq!(cols[1], 21.0);
    assert_eq!(cols[2], 72.0, "an unlisted column takes the default");

    // The same numbers in Calibri 11 keep the 7 px reading.
    let english = book(
        "Calibri",
        r#"<sheetFormatPr baseColWidth="8" defaultColWidth="9.140625" defaultRowHeight="15"/>"#,
        r#"<col min="1" max="1" width="6.625" customWidth="1"/><col min="2" max="2" width="2.625" customWidth="1"/>"#,
    );
    let (default, cols) = widths(&english);
    assert_eq!(default, 64.0);
    assert_eq!(cols[0], 46.0);
    assert_eq!(cols[1], 18.0);
}

#[test]
fn a_sheet_with_no_default_width_gets_excels_default_for_the_font() {
    let none = r#"<sheetFormatPr defaultRowHeight="18"/>"#;
    assert_eq!(widths(&book("ＭＳ Ｐゴシック", none, "")).0, 72.0, "8 chars of 8 px digits plus padding, to a multiple of 8");
    assert_eq!(widths(&book("Calibri", none, "")).0, 64.0);
    // baseColWidth alone is converted with the same digit width.
    assert_eq!(widths(&book("ＭＳ Ｐゴシック", r#"<sheetFormatPr baseColWidth="10"/>"#, "")).0, 88.0);
    assert_eq!(widths(&book("Calibri", r#"<sheetFormatPr baseColWidth="10"/>"#, "")).0, 80.0);
}

#[test]
fn stored_widths_survive_a_save_in_either_font() {
    for (font, default, col) in [("ＭＳ Ｐゴシック", "9", "6.625"), ("Calibri", "9.140625", "6.625")] {
        let format_pr = format!(r#"<sheetFormatPr baseColWidth="8" defaultColWidth="{default}" defaultRowHeight="18"/>"#);
        let bytes = book(font, &format_pr, &format!(r#"<col min="1" max="1" width="{col}" customWidth="1"/>"#));
        let (wb, _) = read_xlsx(&bytes).unwrap();
        let saved = write_xlsx(&wb).unwrap();
        let sheet_xml = {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(saved.clone())).unwrap();
            let mut s = String::new();
            std::io::Read::read_to_string(&mut z.by_name("xl/worksheets/sheet1.xml").unwrap(), &mut s).unwrap();
            s
        };
        assert!(sheet_xml.contains(&format!(r#"width="{col}""#)), "{font}: the column's stored width is written back as it was: {sheet_xml}");
        assert!(sheet_xml.contains(&format!(r#"defaultColWidth="{default}""#)), "{font}: so is the default: {sheet_xml}");
        assert_eq!(widths(&saved), widths(&bytes), "{font}: and reads back to the same pixels");
    }
}
