//! Saving over the opened file (`save_over`): nothing the file held may disappear, whatever the
//! writer does not model. Packages are built in code; the files of a real folder are checked too
//! when `GRIDCRAFT_LOSSLESS_FIXTURES` names one.

use std::collections::BTreeMap;
use std::sync::Arc;

use gridcraft_core::{CellRef, Value};
use gridcraft_model::{Cell, StyleId, Workbook};

use super::make_zip;
use crate::lossless::{dom, pkg};
use crate::{SaveOverError, SaveOverMode, SaveStamp, read_xlsx, save_over, write_xlsx};

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn at(a: &str) -> CellRef {
    CellRef::parse(a).unwrap()
}

fn stamp() -> SaveStamp {
    SaveStamp { author: "Someone".into(), now: Some("2030-01-02T03:04:05Z".into()) }
}

fn writer(w: &Workbook) -> Result<Vec<u8>, crate::IoError> {
    write_xlsx(w)
}

const CORE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:creator>Alice</dc:creator><cp:lastModifiedBy>Bob</cp:lastModifiedBy><cp:lastPrinted>2020-01-01T00:00:00Z</cp:lastPrinted><dcterms:created xsi:type="dcterms:W3CDTF">2019-05-05T05:05:05Z</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">2020-02-02T02:02:02Z</dcterms:modified></cp:coreProperties>"#;
const APP: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Microsoft Excel</Application><AppVersion>16.0300</AppVersion></Properties>"#;
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy/mm/dd"/></numFmts><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="49" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" quotePrefix="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles><colors><mruColors><color rgb="FF123456"/></mruColors></colors></styleSheet>"#;

struct Book {
    workbook_pr: &'static str,
    sheet_body: String,
    sst: Option<String>,
    drawing: Option<&'static str>,
}

fn build(b: &Book) -> Vec<u8> {
    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#,
    );
    if b.sst.is_some() {
        ct.push_str(r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>"#);
    }
    if b.drawing.is_some() {
        ct.push_str(r#"<Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>"#);
    }
    ct.push_str("</Types>");
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/></Relationships>"#;
    let mut wb_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{NS_R}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{NS_R}/styles" Target="styles.xml"/>"#
    );
    if b.sst.is_some() {
        wb_rels.push_str(&format!(r#"<Relationship Id="rId3" Type="{NS_R}/sharedStrings" Target="sharedStrings.xml"/>"#));
    }
    wb_rels.push_str("</Relationships>");
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{NS}" xmlns:r="{NS_R}"><fileVersion appName="xl" lastEdited="7" lowestEdited="7" rupBuild="22228"/>{}<bookViews><workbookView xWindow="120" yWindow="240" windowWidth="20000" windowHeight="9000" tabRatio="777"/></bookViews><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets><calcPr calcId="152511" iterate="1"/></workbook>"#,
        b.workbook_pr
    );
    let drawing_el = if b.drawing.is_some() { r#"<drawing r:id="rId1"/>"# } else { "" };
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{NS}" xmlns:r="{NS_R}"><dimension ref="A1:C3"/><sheetData>{}</sheetData>{drawing_el}</worksheet>"#,
        b.sheet_body
    );
    let mut parts: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), ct.into_bytes()),
        ("_rels/.rels".into(), root_rels.as_bytes().to_vec()),
        ("docProps/core.xml".into(), CORE.as_bytes().to_vec()),
        ("docProps/app.xml".into(), APP.as_bytes().to_vec()),
        ("xl/workbook.xml".into(), workbook.into_bytes()),
        ("xl/_rels/workbook.xml.rels".into(), wb_rels.into_bytes()),
        ("xl/styles.xml".into(), STYLES.as_bytes().to_vec()),
        ("xl/worksheets/sheet1.xml".into(), sheet.into_bytes()),
    ];
    if let Some(s) = &b.sst {
        parts.push(("xl/sharedStrings.xml".into(), s.clone().into_bytes()));
    }
    if let Some(d) = b.drawing {
        parts.push((
            "xl/worksheets/_rels/sheet1.xml.rels".into(),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{NS_R}/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#).into_bytes(),
        ));
        parts.push(("xl/drawings/drawing1.xml".into(), d.as_bytes().to_vec()));
    }
    let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    make_zip(&refs)
}

fn date_book() -> Vec<u8> {
    build(&Book {
        workbook_pr: r#"<workbookPr date1904="1" defaultThemeVersion="124226" codeName="ThisWorkbook" backupFile="1"/>"#,
        sheet_body: r#"<row r="1"><c r="A1" s="1"><v>1000</v></c><c r="B1"><v>5</v></c></row><row r="2"><c r="A2" s="1"><v>2000.5</v></c></row>"#
            .into(),
        sst: None,
        drawing: None,
    })
}

const SST_DUP: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="3" uniqueCount="3"><si><t>東京</t><rPh sb="0" eb="2"><t>トウキョウ</t></rPh><phoneticPr fontId="0"/></si><si><t>東京</t><rPh sb="0" eb="2"><t>ヒガシキョウ</t></rPh><phoneticPr fontId="0"/></si><si><t>大阪</t></si></sst>"#;

fn phonetic_book() -> Vec<u8> {
    build(&Book {
        workbook_pr: "<workbookPr/>",
        sheet_body: r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row>"#.into(),
        sst: Some(SST_DUP.into()),
        drawing: None,
    })
}

const DRAWING: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><xdr:twoCellAnchor><xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>3</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>4</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:sp macro="" textlink=""><xdr:nvSpPr><xdr:cNvPr id="2" name="Box"/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:effectLst><a:glow rad="101600"><a:srgbClr val="00B0F0"><a:alpha val="40000"/></a:srgbClr></a:glow><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw></a:effectLst></xdr:spPr><xdr:style><a:lnRef idx="2"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></xdr:style><xdr:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="ja-JP" altLang="en-US"/><a:t>Hi</a:t></a:r></a:p></xdr:txBody></xdr:sp><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#;

fn shape_book() -> Vec<u8> {
    build(&Book { workbook_pr: "<workbookPr/>", sheet_body: r#"<row r="1"><c r="A1"><v>1</v></c></row>"#.into(), sst: None, drawing: Some(DRAWING) })
}

fn edit(bytes: &[u8], f: impl FnOnce(&mut Workbook)) -> (Workbook, Workbook) {
    let (m0, _) = read_xlsx(bytes).unwrap();
    let mut m1 = m0.clone();
    f(&mut m1);
    (m0, m1)
}

fn set_text(w: &mut Workbook, cell: &str, text: &str) {
    let sh = Arc::make_mut(&mut w.sheets[0]);
    let style = sh.cells.get(at(cell)).map(|c| c.style).unwrap_or(StyleId::DEFAULT);
    sh.cells.set(at(cell), Cell::styled(Value::text(text), style));
}

fn set_number(w: &mut Workbook, cell: &str, n: f64) {
    let sh = Arc::make_mut(&mut w.sheets[0]);
    let style = sh.cells.get(at(cell)).map(|c| c.style).unwrap_or(StyleId::DEFAULT);
    sh.cells.set(at(cell), Cell::styled(Value::number(n), style));
}

fn parts_of(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    pkg::unzip(bytes).unwrap().list.into_iter().collect()
}

/// Parts whose normalized XML differs between two packages (missing or new parts included).
fn differing(a: &[u8], b: &[u8]) -> Vec<String> {
    let (pa, pb) = (parts_of(a), parts_of(b));
    let canon = |n: &str, bytes: &[u8]| -> String {
        if n.ends_with(".xml") || n.ends_with(".rels") {
            dom::parse(bytes).map(|d| dom::canon(&d)).unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned())
        } else {
            format!("{bytes:?}")
        }
    };
    let mut out = Vec::new();
    for n in pa.keys().chain(pb.keys()).collect::<std::collections::BTreeSet<_>>() {
        match (pa.get(n), pb.get(n)) {
            (Some(x), Some(y)) if canon(n, x) == canon(n, y) => {}
            _ => out.push(n.clone()),
        }
    }
    out
}

fn cells_of(sheet_xml: &[u8]) -> BTreeMap<String, String> {
    let root = dom::parse(sheet_xml).unwrap();
    let mut m = BTreeMap::new();
    for row in root.child("sheetData").unwrap().els() {
        for c in row.els() {
            m.insert(c.attr("r").unwrap().to_string(), dom::canon(c));
        }
    }
    m
}

fn text_of(bytes: &[u8], part: &str) -> String {
    String::from_utf8_lossy(&parts_of(bytes)[part]).into_owned()
}

#[test]
fn nothing_edited_saves_the_original_bytes() {
    for bytes in [date_book(), phonetic_book(), shape_book()] {
        let (m0, m1) = edit(&bytes, |_| {});
        let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap();
        assert_eq!(saved.mode, SaveOverMode::Unchanged);
        assert_eq!(saved.bytes, bytes, "an unedited workbook is saved byte for byte");
    }
}

#[test]
fn one_edited_cell_changes_only_that_cell_and_what_follows_from_it() {
    for (name, bytes, cell) in [("date1904", date_book(), "B1"), ("furigana", phonetic_book(), "C1"), ("shape", shape_book(), "A1")] {
        let (m0, m1) = edit(&bytes, |w| set_number(w, cell, 99.0));
        let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(saved.mode, SaveOverMode::Patched, "{name}: {:?}", saved.notes);
        let diff = differing(&bytes, &saved.bytes);
        assert!(
            diff.iter().all(|p| p == "xl/worksheets/sheet1.xml" || p == "docProps/core.xml" || p == "xl/sharedStrings.xml" || p == "xl/workbook.xml"),
            "{name}: {diff:?}"
        );
        let (before, after) =
            (cells_of(&parts_of(&bytes)["xl/worksheets/sheet1.xml"]), cells_of(&parts_of(&saved.bytes)["xl/worksheets/sheet1.xml"]));
        let mut changed: Vec<_> = before.keys().chain(after.keys()).filter(|k| before.get(*k) != after.get(*k)).collect();
        changed.sort();
        changed.dedup();
        assert_eq!(changed, vec![&cell.to_string()], "{name}: only the edited cell differs");
        // The edit is there, and the properties say who saved when and keep the rest.
        let (back, _) = read_xlsx(&saved.bytes).unwrap();
        assert_eq!(back.sheets[0].cells.get(at(cell)).map(|c| c.value.clone()), Some(Value::number(99.0)));
        let core = text_of(&saved.bytes, "docProps/core.xml");
        assert!(
            core.contains("2030-01-02T03:04:05Z")
                && core.contains("Someone")
                && core.contains("2019-05-05T05:05:05Z")
                && core.contains("lastPrinted"),
            "{core}"
        );
    }
}

#[test]
fn an_edit_that_adds_a_string_keeps_every_original_string_and_its_readings() {
    let bytes = phonetic_book();
    let (m0, m1) = edit(&bytes, |w| set_text(w, "A2", "京都"));
    let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap();
    assert_eq!(saved.mode, SaveOverMode::Patched);
    let sst = text_of(&saved.bytes, "xl/sharedStrings.xml");
    assert!(sst.contains("トウキョウ") && sst.contains("ヒガシキョウ"), "both readings of the same text stay: {sst}");
    assert!(sst.contains("京都") && sst.contains("uniqueCount=\"4\""), "{sst}");
}

#[test]
fn a_date1904_workbook_keeps_its_date_system_when_saved() {
    let bytes = date_book();
    // Cell edit: the workbook part is the original's, but for the ask to recalculate on opening.
    let (m0, m1) = edit(&bytes, |w| set_number(w, "B1", 6.0));
    let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap();
    let wb = text_of(&saved.bytes, "xl/workbook.xml");
    assert!(wb.contains("fullCalcOnLoad=\"1\"") && wb.contains("date1904"), "{wb}");
    assert_eq!(wb.replace(" fullCalcOnLoad=\"1\"", "").replace("<calcPr/>", ""), text_of(&bytes, "xl/workbook.xml").replace("<calcPr/>", ""));
    // A change the patch cannot make (a sheet's name) rebuilds the package: the date system and
    // the other workbook flags are put back.
    let (m0, m1) = edit(&bytes, |w| Arc::make_mut(&mut w.sheets[0]).name = "Renamed".into());
    let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap();
    assert_eq!(saved.mode, SaveOverMode::Rebuilt);
    let wbx = text_of(&saved.bytes, "xl/workbook.xml");
    for kept in [
        "date1904=\"1\"",
        "codeName=\"ThisWorkbook\"",
        "backupFile=\"1\"",
        "defaultThemeVersion=\"124226\"",
        "xWindow=\"120\"",
        "iterate=\"1\"",
        "calcId=\"152511\"",
        "rupBuild=\"22228\"",
    ] {
        assert!(wbx.contains(kept), "{kept} is kept: {wbx}");
    }
    let (back, _) = read_xlsx(&saved.bytes).unwrap();
    assert_eq!(back.sheets[0].name, "Renamed");
    let styles = text_of(&saved.bytes, "xl/styles.xml");
    assert!(styles.contains("mruColors") && styles.contains("FF123456"), "{styles}");
    let app = text_of(&saved.bytes, "docProps/app.xml");
    assert!(app.contains("AppVersion") && app.contains("16.0300"), "{app}");
    let core = text_of(&saved.bytes, "docProps/core.xml");
    assert!(core.contains("lastPrinted") && core.contains("2019-05-05T05:05:05Z"), "{core}");
}

/// A save either keeps what the file held or is stopped; it is never smaller without saying so.
#[allow(dead_code)]
fn kept_or_blocked(bytes: &[u8], f: impl FnOnce(&mut Workbook), kept: impl FnOnce(&[u8])) {
    let (m0, m1) = edit(bytes, f);
    match save_over(bytes, &m0, &m1, &stamp(), &writer) {
        Ok(saved) => kept(&saved.bytes),
        Err(SaveOverError::Blocked(lost)) => assert!(!lost.is_empty()),
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn rebuilding_keeps_both_readings_of_a_text_that_appears_twice() {
    let bytes = phonetic_book();
    let (m0, m1) = edit(&bytes, |w| Arc::make_mut(&mut w.sheets[0]).name = "Renamed".into());
    let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(saved.mode, SaveOverMode::Rebuilt);
    let sst = text_of(&saved.bytes, "xl/sharedStrings.xml");
    assert!(sst.contains("トウキョウ") && sst.contains("ヒガシキョウ") && sst.contains("phoneticPr"), "{sst}");
    // Each cell still points at its own reading.
    let sheet = text_of(&saved.bytes, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains(r#"r="A1" t="s"><v>0</v>"#) && sheet.contains(r#"r="B1" t="s"><v>1</v>"#), "{sheet}");
}

fn quote_book() -> Vec<u8> {
    build(&Book {
        workbook_pr: "<workbookPr/>",
        sheet_body: r#"<row r="1"><c r="A1" s="2" t="s"><v>0</v></c><c r="B1"><v>1</v></c></row>"#.into(),
        sst: Some(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="1" uniqueCount="1"><si><t>00123</t></si></sst>"#.into()),
        drawing: None,
    })
}

#[test]
fn the_quote_prefix_of_a_cell_format_survives_a_rebuild() {
    let bytes = quote_book();
    let (m0, m1) = edit(&bytes, |w| Arc::make_mut(&mut w.sheets[0]).name = "Renamed".into());
    let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(saved.mode, SaveOverMode::Rebuilt);
    assert!(text_of(&saved.bytes, "xl/styles.xml").contains(r#"quotePrefix="1""#));
    let sheet = text_of(&saved.bytes, "xl/worksheets/sheet1.xml");
    let a1 = sheet.split("<c ").find(|c| c.starts_with(r#"r="A1""#)).unwrap();
    let s: usize = a1.split("s=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
    let styles = dom::parse(&parts_of(&saved.bytes)["xl/styles.xml"]).unwrap();
    let xf = styles.child("cellXfs").unwrap().els().nth(s).unwrap();
    assert_eq!(xf.attr("quotePrefix"), Some("1"), "cell A1 uses a format with the flag");
}

#[test]
fn shape_effects_survive_a_cell_edit_and_a_rebuild() {
    let bytes = shape_book();
    let (m0, m1) = edit(&bytes, |w| set_number(w, "A1", 2.0));
    let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap();
    assert_eq!(parts_of(&saved.bytes)["xl/drawings/drawing1.xml"], parts_of(&bytes)["xl/drawings/drawing1.xml"]);
    // A change the patch cannot make rebuilds the package; the effects, style and language
    // attributes of the shape are put back into the drawing the writer made.
    let (m0, m1) = edit(&bytes, |w| Arc::make_mut(&mut w.sheets[0]).name = "Renamed".into());
    let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(saved.mode, SaveOverMode::Rebuilt);
    let drawing = parts_of(&saved.bytes)
        .into_iter()
        .find(|(n, _)| n.contains("drawings/drawing"))
        .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
        .unwrap();
    for kept in ["glow", "outerShdw", "effectLst", "altLang", "lnRef", "effectRef"] {
        assert!(drawing.contains(kept), "{kept}: {drawing}");
    }
}

#[test]
fn a_save_that_would_lose_something_is_stopped_with_a_list() {
    // A writer that cannot say a part the file has: the rebuild refuses, and says what is lost.
    let lossy = |w: &Workbook| -> Result<Vec<u8>, crate::IoError> {
        let mut p = pkg::unzip(&write_xlsx(w)?).map_err(crate::IoError::Zip)?;
        p.remove("docProps/app.xml");
        pkg::zip(&p)
    };
    let bytes = date_book();
    let (m0, m1) = edit(&bytes, |w| Arc::make_mut(&mut w.sheets[0]).name = "Renamed".into());
    match save_over(&bytes, &m0, &m1, &stamp(), &lossy) {
        Err(SaveOverError::Blocked(lost)) => assert!(lost.iter().any(|l| l.contains("docProps/app.xml")), "{lost:?}"),
        other => panic!("expected the save to be stopped: {other:?}"),
    }
    // The same writer does not matter when only a cell changed: the original's parts are kept.
    let (m0, m1) = edit(&bytes, |w| set_number(w, "B1", 6.0));
    assert!(save_over(&bytes, &m0, &m1, &stamp(), &lossy).is_ok());
}

#[test]
fn files_of_a_real_folder_keep_everything_when_saved() {
    let Some(dir) = std::env::var_os("GRIDCRAFT_LOSSLESS_FIXTURES") else { return };
    let mut n = 0;
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("xlsx") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let (m0, m1) = edit(&bytes, |_| {});
        let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap();
        assert!(differing(&bytes, &saved.bytes).is_empty(), "{}: unedited save differs", path.display());
        // One cell: the first sheet's first empty cell below its used range.
        let (m0, m1) = edit(&bytes, |w| {
            let sh = Arc::make_mut(&mut w.sheets[0]);
            let row = sh.cells.used_range().map_or(0, |r| r.end.row + 2);
            sh.cells.set(CellRef { row, col: 0 }, Cell::value(Value::text("added by the test")));
        });
        match save_over(&bytes, &m0, &m1, &stamp(), &writer) {
            Ok(saved) => {
                assert_eq!(saved.mode, SaveOverMode::Patched, "{}: {:?}", path.display(), saved.notes);
                let diff = differing(&bytes, &saved.bytes);
                assert!(diff.len() <= 4, "{}: {diff:?}", path.display());
            }
            Err(e) => panic!("{}: {e}", path.display()),
        }
        n += 1;
    }
    assert!(n > 0);
}

/// What `<sheetData>` held, cell by cell, and everything of the sheet part around it.
fn split_sheet(xml: &[u8]) -> (String, String) {
    let t = String::from_utf8_lossy(xml).into_owned();
    let (a, b) = (t.find("<sheetData").unwrap(), t.rfind("</sheetData>").map(|i| i + "</sheetData>".len()).unwrap_or_else(|| t.len()));
    // `dimension` grows with a cell written outside the used range; nothing else may move.
    let head = t[..a].to_string();
    let head = match (head.find("<dimension "), head.find("<dimension ").and_then(|i| head[i..].find("/>").map(|j| i + j + 2))) {
        (Some(i), Some(j)) => format!("{}{}", &head[..i], &head[j..]),
        _ => head,
    };
    (head, t[b..].to_string())
}

fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    let i = xml.find(&open)?;
    let close = format!("</{name}>");
    let j = xml[i..].find(&close).map(|j| i + j + close.len()).or_else(|| xml[i..].find("/>").map(|j| i + j + 2))?;
    Some(&xml[i..j])
}

fn frozen_book() -> Vec<u8> {
    // Saved with column A scrolled away under a frozen pane: GridCraft hides A on reading.
    let mut bytes = build(&Book {
        workbook_pr: "<workbookPr/>",
        sheet_body: r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><f>A1+B1</f><v>3</v></c></row><row r="2" ht="30" customHeight="1"><c r="B2"><v>5</v></c></row>"#.into(),
        sst: None,
        drawing: None,
    });
    let mut p = pkg::unzip(&bytes).unwrap();
    let sheet = String::from_utf8(p.get("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap().replace(
        "<sheetData>",
        r#"<sheetViews><sheetView tabSelected="1" topLeftCell="B1" zoomScale="90" workbookViewId="0"><pane xSplit="1" ySplit="1" topLeftCell="C2" activePane="bottomRight" state="frozen"/><selection pane="bottomRight" activeCell="C2" sqref="C2"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight="13.5"/><cols><col min="1" max="1" width="3.5" customWidth="1"/><col min="2" max="3" width="12.625" customWidth="1"/></cols><sheetData>"#,
    );
    p.set("xl/worksheets/sheet1.xml", sheet.into_bytes());
    bytes = pkg::zip(&p).unwrap();
    bytes
}

#[test]
fn a_cell_edit_with_the_view_moved_keeps_the_original_columns_and_view() {
    let bytes = frozen_book();
    let (m0, _) = read_xlsx(&bytes).unwrap();
    assert!(m0.sheets[0].cols.get(&0).is_some_and(|c| c.hidden), "column A is hidden on reading (the frozen pane starts at B)");
    // As the web app saves: the edit, and where the user scrolled, clicked and zoomed.
    let (m0, m1) = edit(&bytes, |w| {
        set_number(w, "B2", 6.0);
        let sh = Arc::make_mut(&mut w.sheets[0]);
        sh.view_active = at("B2");
        sh.view_top_left = at("D5");
        sh.zoom = 150;
    });
    let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(saved.mode, SaveOverMode::Patched, "{:?}", saved.notes);
    let (o, s) = (parts_of(&bytes)["xl/worksheets/sheet1.xml"].clone(), parts_of(&saved.bytes)["xl/worksheets/sheet1.xml"].clone());
    assert_eq!(split_sheet(&o), split_sheet(&s), "columns, the view and the rest of the sheet stay as the file had them");
    let st = String::from_utf8_lossy(&s);
    assert!(!element(&st, "cols").unwrap().contains("hidden"), "column A is not written back hidden: {st}");
    let (before, after) = (cells_of(&o), cells_of(&s));
    let changed: Vec<_> = before.keys().filter(|k| before.get(*k) != after.get(*k)).collect();
    assert_eq!(changed, vec!["B2"], "{st}");
    assert!(st.contains(r#"<row r="2" ht="30" customHeight="1">"#), "the row height stays: {st}");
}

/// Real workbooks (`GRIDCRAFT_LOSSLESS_FIXTURES`): a few cells changed the way a person does it,
/// with the view moved; every other part is the original's bytes, and the sheet only differs in
/// those cells (and formula results that follow from them).
#[test]
fn real_workbooks_edited_in_a_few_cells_keep_every_other_byte() {
    let Some(dir) = std::env::var_os("GRIDCRAFT_LOSSLESS_FIXTURES") else { return };
    let mut n = 0;
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("xlsx") {
            continue;
        }
        let name = path.display().to_string();
        let bytes = std::fs::read(&path).unwrap();
        let (m0, _) = read_xlsx(&bytes).unwrap();
        let sh0 = &m0.sheets[0];
        let num = sh0.cells.iter().find(|(_, c)| c.formula.is_none() && c.value.is_number()).map(|(r, _)| r);
        let text = sh0.cells.iter().find(|(_, c)| c.formula.is_none() && c.value.is_text()).map(|(r, _)| r);
        let below = CellRef { row: sh0.cells.used_range().map_or(0, |r| r.end.row + 2), col: 1 };
        let mut edits: Vec<CellRef> = vec![below];
        edits.extend(num);
        edits.extend(text);
        let (m0, m1) = edit(&bytes, |w| {
            let many = w.sheets.len() > 1;
            let sh = Arc::make_mut(&mut w.sheets[0]);
            if let Some(r) = num {
                let c = sh.cells.get(r).unwrap().clone();
                sh.cells.set(r, Cell::styled(Value::number(c.value.as_f64().unwrap_or(0.0) + 1.0), c.style));
            }
            if let Some(r) = text {
                let st = sh.cells.get(r).unwrap().style;
                sh.cells.set(r, Cell::styled(Value::text("変更テスト（全角・ｶﾅ）"), st));
            }
            sh.cells.set(below, Cell::value(Value::text("追記した行")));
            sh.view_active = below;
            sh.view_top_left = CellRef { row: 3, col: 3 };
            if many {
                w.set_active_sheet(1);
            }
        });
        let saved = save_over(&bytes, &m0, &m1, &stamp(), &writer).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(saved.mode, SaveOverMode::Patched, "{name}: {:?}", saved.notes);
        let (po, ps) = (parts_of(&bytes), parts_of(&saved.bytes));
        let ro = pkg::roles(&pkg::unzip(&bytes).unwrap()).unwrap();
        let first = ro.sheets[0].1.clone();
        for (part, ob) in &po {
            let Some(sb) = ps.get(part) else {
                panic!("{name}: {part} is gone");
            };
            if part == &first || Some(part) == ro.sst.as_ref() || part == "docProps/core.xml" || part == &ro.workbook {
                continue;
            }
            assert!(ob == sb, "{name}: {part} differs");
        }
        assert_eq!(po.len(), ps.len(), "{name}: no part added");
        // The workbook part: only the ask to recalculate on opening.
        let wo = String::from_utf8_lossy(&po[&ro.workbook]).into_owned();
        let ws = String::from_utf8_lossy(&ps[&ro.workbook]).into_owned();
        assert_eq!(ws.replacen(" fullCalcOnLoad=\"1\"", "", 1), wo, "{name}");
        // The sheet: the same bytes around the cells; the cells differ only where edited, or in a
        // formula's cached result.
        let (so, ss) = (&po[&first], &ps[&first]);
        assert_eq!(split_sheet(so), split_sheet(ss), "{name}: the sheet outside its cells");
        let (co, cs) = (cells_of(so), cells_of(ss));
        let edited: Vec<String> = edits.iter().map(|r| r.a1()).collect();
        for k in co.keys().chain(cs.keys()) {
            if edited.contains(k) || co.get(k) == cs.get(k) {
                continue;
            }
            let (a, b) = (co.get(k).unwrap(), cs.get(k).expect("a cell is gone"));
            let strip_v = |s: &str| s.split("<v>").next().unwrap_or_default().to_string() + s.rsplit("</v>").next().unwrap_or_default();
            assert!(a.contains("<f") && strip_v(a) == strip_v(b), "{name}: {k} changed: {a} → {b}");
        }
        // Shared strings: the original's, in order, with the new ones after them.
        if let Some(sst) = &ro.sst {
            let si = |b: &[u8]| -> Vec<String> { dom::parse(b).unwrap().els().filter(|n| n.local == "si").map(dom::canon).collect() };
            let (a, b) = (si(&po[sst]), si(&ps[sst]));
            assert_eq!(&b[..a.len()], &a[..], "{name}: the original strings and their readings stay");
        }
        // Who saved when; the rest of the properties stay.
        let core = String::from_utf8_lossy(&ps["docProps/core.xml"]).into_owned();
        let core_o = String::from_utf8_lossy(&po["docProps/core.xml"]).into_owned();
        if let Some(created) = element(&core_o, "dcterms:created") {
            assert!(core.contains(created), "{name}: {core}");
        }
        let (back, _) = read_xlsx(&saved.bytes).unwrap();
        assert_eq!(back.sheets[0].cells.get(below).and_then(|c| c.value.as_text().map(str::to_string)).as_deref(), Some("追記した行"), "{name}");
        if let Some(r) = text {
            assert_eq!(back.sheets[0].cells.get(r).and_then(|c| c.value.as_text().map(str::to_string)).as_deref(), Some("変更テスト（全角・ｶﾅ）"));
        }
        n += 1;
    }
    assert!(n > 0);
}

/// Real workbooks: a change the patch cannot make goes through the rebuild, and a writer that
/// loses a part stops the save with a list instead of producing a smaller file.
#[test]
fn real_workbooks_stop_a_save_that_would_lose_a_part() {
    let Some(dir) = std::env::var_os("GRIDCRAFT_LOSSLESS_FIXTURES") else { return };
    let mut n = 0;
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("xlsx") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let victim = parts_of(&bytes).keys().find(|k| k.starts_with("xl/theme/") || k.starts_with("xl/drawings/")).cloned().unwrap();
        let lossy = |w: &Workbook| -> Result<Vec<u8>, crate::IoError> {
            let mut p = pkg::unzip(&write_xlsx(w)?).map_err(crate::IoError::Zip)?;
            let gone: Vec<String> = p.names().into_iter().filter(|n| n.starts_with("xl/theme/") || n.starts_with("xl/drawings/")).map(str::to_string).collect();
            for g in gone {
                p.remove(&g);
            }
            pkg::zip(&p)
        };
        let (m0, m1) = edit(&bytes, |w| Arc::make_mut(&mut w.sheets[0]).name = "名前を変えた".into());
        match save_over(&bytes, &m0, &m1, &stamp(), &lossy) {
            Err(SaveOverError::Blocked(lost)) => assert!(!lost.is_empty(), "{}: {victim}", path.display()),
            Ok(s) => {
                // Kept anyway (restored from the original): nothing may be missing.
                let ps = parts_of(&s.bytes);
                assert!(ps.contains_key(&victim), "{}: {victim} silently lost", path.display());
            }
            Err(e) => panic!("{e}"),
        }
        n += 1;
    }
    assert!(n > 0);
}

#[test]
fn a_rebuild_does_not_write_back_the_column_hidden_for_the_frozen_view() {
    let bytes = frozen_book();
    let (m0, m1) = edit(&bytes, |w| Arc::make_mut(&mut w.sheets[0]).name = "Renamed".into());
    match save_over(&bytes, &m0, &m1, &stamp(), &writer) {
        Ok(saved) => {
            let sheet = parts_of(&saved.bytes)
                .into_iter()
                .find(|(n, _)| n.starts_with("xl/worksheets/sheet"))
                .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
                .unwrap();
            let cols = element(&sheet, "cols").unwrap_or_default().to_string();
            assert!(!cols.contains("hidden"), "column A stays shown in the file: {cols}");
            let view = element(&sheet, "sheetView").unwrap_or_default().to_string();
            assert!(view.contains(r#"xSplit="1""#) && view.contains(r#"topLeftCell="B1""#), "the frozen pane as the file had it: {view}");
        }
        Err(SaveOverError::Blocked(lost)) => assert!(!lost.is_empty()),
        Err(e) => panic!("{e}"),
    }
}
