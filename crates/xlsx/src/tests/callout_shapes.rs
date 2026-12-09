//! Callouts (吹き出し): the preset and its adjust values, the outline and fill a shape's style
//! takes from the theme, and where a two-cell anchor puts the shape in a Japanese workbook.

use gridcraft_model::{Color, Workbook};

use crate::{read_xlsx, write_xlsx};

const RELS: &str = r#"<Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#;

const STYLES: &str = r#"<?xml version="1.0"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="ＭＳ Ｐゴシック"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs></styleSheet>"#;

/// A theme whose second line style is 2.25 pt (28575 EMU), not Office's 2 pt.
const THEME: &str = r#"<?xml version="1.0"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="T"><a:themeElements><a:clrScheme name="T"><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2><a:accent1><a:srgbClr val="4F81BD"/></a:accent1><a:accent2><a:srgbClr val="C0504D"/></a:accent2><a:accent3><a:srgbClr val="9BBB59"/></a:accent3><a:accent4><a:srgbClr val="8064A2"/></a:accent4><a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6><a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink></a:clrScheme><a:fontScheme name="T"><a:majorFont><a:latin typeface="Cambria"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme><a:fmtScheme name="T"><a:fillStyleLst/><a:lnStyleLst><a:ln w="9525"/><a:ln w="28575"/><a:ln w="38100"/></a:lnStyleLst></a:fmtScheme></a:themeElements></a:theme>"#;

/// 「業務単位」 as Excel saved it: a rectangular callout whose outline and fill come from its
/// style (theme line 2 in accent 2, fill lt1), anchored past three hidden columns.
const DRAWING: &str = r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><xdr:twoCellAnchor><xdr:from><xdr:col>4</xdr:col><xdr:colOff>30480</xdr:colOff><xdr:row>18</xdr:row><xdr:rowOff>79059</xdr:rowOff></xdr:from><xdr:to><xdr:col>5</xdr:col><xdr:colOff>186625</xdr:colOff><xdr:row>19</xdr:row><xdr:rowOff>53372</xdr:rowOff></xdr:to><xdr:sp macro="" textlink=""><xdr:nvSpPr><xdr:cNvPr id="4" name="c"/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x="706755" y="4403409"/><a:ext cx="841945" cy="260063"/></a:xfrm><a:prstGeom prst="wedgeRectCallout"><a:avLst><a:gd name="adj1" fmla="val -65179"/><a:gd name="adj2" fmla="val -132597"/></a:avLst></a:prstGeom><a:ln/></xdr:spPr><xdr:style><a:lnRef idx="2"><a:schemeClr val="accent2"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="lt1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent2"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="dk1"/></a:fontRef></xdr:style><xdr:txBody><a:bodyPr anchor="ctr"/><a:lstStyle/><a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="ja-JP" sz="1100"><a:solidFill><a:sysClr val="windowText" lastClr="000000"/></a:solidFill></a:rPr><a:t>業務単位</a:t></a:r></a:p></xdr:txBody></xdr:sp><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#;

fn book() -> Workbook {
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#;
    let mut rows = String::new();
    for r in 1..=20 {
        let ht = if r <= 15 { "18" } else if r <= 17 { "24" } else { "22.5" };
        rows.push_str(&format!(r#"<row r="{r}" ht="{ht}" customHeight="1"/>"#));
    }
    let body = format!(
        r#"<sheetFormatPr defaultColWidth="8.875" defaultRowHeight="13.5"/><cols><col min="1" max="1" width="8.875"/><col min="2" max="4" width="0" hidden="1" customWidth="1"/><col min="5" max="7" width="9" customWidth="1"/></cols><sheetData>{rows}</sheetData><drawing r:id="rId1"/>"#
    );
    let bytes = crate::tests::minimal(
        &body,
        &[
            ("xl/styles.xml", STYLES),
            ("xl/theme/theme1.xml", THEME),
            ("xl/worksheets/_rels/sheet1.xml.rels", rels),
            ("xl/drawings/drawing1.xml", DRAWING),
        ],
        RELS,
        "",
    );
    read_xlsx(&bytes).unwrap().0
}

#[test]
fn a_callout_keeps_its_tail_and_its_styled_outline() {
    let wb = book();
    let sp = &wb.sheet(0).unwrap().shapes[0];
    let c = sp.format.callout.as_ref().expect("a callout");
    assert_eq!(c.prst, "wedgeRectCallout");
    assert_eq!(c.adj, vec![-65179.0, -132597.0]);
    // The outline is the theme's second line style in accent 2; the fill is lt1.
    assert_eq!(sp.line, Color::Theme(5, 0));
    assert_eq!(sp.format.line_width, Some(2.25));
    assert!(!sp.format.no_line);
    assert_eq!(sp.fill, Color::Theme(0, 0));
    // Excel's text insets apply to a callout: wider than GridCraft's own 4 px.
    assert!(sp.format.insets.is_some_and(|i| i[0] > 4.0));
}

#[test]
fn a_two_cell_anchor_lands_where_excel_drew_the_shape() {
    // Excel wrote where it drew the shape in `a:xfrm` (EMU): the anchor must land there too, in
    // a workbook whose columns are measured in ＭＳ Ｐゴシック's 8 px digits.
    let wb = book();
    let sh = wb.sheet(0).unwrap();
    let a = &sh.shapes[0].anchor;
    let x = sh.col_left(a.cell.col) + a.dx as f64;
    let y = sh.row_top(a.cell.row) + a.dy as f64;
    assert!((x - 706755.0 / 9525.0).abs() < 0.5, "left {x}");
    assert!((y - 4403409.0 / 9525.0).abs() < 0.5, "top {y}");
    assert!((a.width as f64 - 841945.0 / 9525.0).abs() < 1.0, "width {}", a.width);
    assert!((a.height as f64 - 260063.0 / 9525.0).abs() < 1.0, "height {}", a.height);
}

#[test]
fn a_saved_callout_reads_back_the_same() {
    let wb = book();
    let (back, _) = read_xlsx(&write_xlsx(&wb).unwrap()).unwrap();
    let (a, b) = (&wb.sheet(0).unwrap().shapes[0], &back.sheet(0).unwrap().shapes[0]);
    assert_eq!(a.format.callout, b.format.callout);
    assert_eq!(a.format.line_width, b.format.line_width);
    assert_eq!(a.format.insets, b.format.insets);
}
