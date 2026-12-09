//! A workbook opened from an `.xlsx` is saved over that file's own content: what the file held and
//! the user did not edit stays, and a save that could not keep it is stopped and reported.

use std::io::{Read, Write};

use gridcraft_engine::Session;
use gridcraft_engine::io::base64_decode;
use serde_json::json;

fn zip_parts(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut b = Vec::new();
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().to_string(), b)
        })
        .collect()
}

fn make_zip(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (n, b) in parts {
        z.start_file(n.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// A workbook the way another program saved it: GridCraft's own file plus things GridCraft does
/// not model (a workbook flag, a colour palette, extra document properties).
fn foreign_file() -> Vec<u8> {
    let mut s = Session::new();
    s.new_workbook();
    s.execute("cell.set", json!({"cell": "A1", "input": "kept"})).unwrap();
    s.execute("cell.set", json!({"cell": "B2", "input": "7"})).unwrap();
    let saved = s.execute("file.saveBytes", json!({"format": "xlsx"})).unwrap();
    let bytes = base64_decode(saved["base64"].as_str().unwrap()).unwrap();
    let mut parts = zip_parts(&bytes);
    for (name, data) in parts.iter_mut() {
        let text = String::from_utf8(data.clone()).unwrap_or_default();
        match name.as_str() {
            "xl/workbook.xml" => *data = text.replace("<workbookPr", "<workbookPr codeName=\"Keep\" backupFile=\"1\"").into_bytes(),
            "xl/styles.xml" => {
                *data = text.replace("</styleSheet>", "<colors><mruColors><color rgb=\"FF123456\"/></mruColors></colors></styleSheet>").into_bytes()
            }
            "docProps/core.xml" => {
                *data = text.replace("</cp:coreProperties>", "<cp:lastPrinted>2020-01-01T00:00:00Z</cp:lastPrinted></cp:coreProperties>").into_bytes()
            }
            _ => {}
        }
    }
    make_zip(&parts)
}

fn open(file: &[u8]) -> Session {
    let mut s = Session::new();
    s.execute("file.open", json!({"name": "foreign.xlsx", "base64": gridcraft_engine::io::base64_encode(file)})).unwrap();
    s
}

fn saved(s: &mut Session) -> Vec<u8> {
    let r = s.execute("file.saveBytes", json!({"format": "xlsx"})).unwrap();
    base64_decode(r["base64"].as_str().unwrap()).unwrap()
}

#[test]
fn an_unedited_workbook_is_saved_as_the_file_it_was() {
    let file = foreign_file();
    let mut s = open(&file);
    assert_eq!(saved(&mut s), file);
}

#[test]
fn an_edit_keeps_what_the_file_held_that_the_writer_cannot_say() {
    let file = foreign_file();
    let mut s = open(&file);
    s.execute("cell.set", json!({"cell": "B2", "input": "8"})).unwrap();
    let out = saved(&mut s);
    let (before, after) = (zip_parts(&file), zip_parts(&out));
    let text = |parts: &[(String, Vec<u8>)], n: &str| String::from_utf8(parts.iter().find(|(p, _)| p == n).unwrap().1.clone()).unwrap();
    for needle in ["codeName=\"Keep\"", "backupFile=\"1\""] {
        assert!(text(&after, "xl/workbook.xml").contains(needle), "{needle}");
    }
    assert!(text(&after, "xl/styles.xml").contains("mruColors"));
    assert!(text(&after, "docProps/core.xml").contains("lastPrinted"));
    // Only the sheet and the document properties changed.
    for (name, data) in &before {
        let now = &after.iter().find(|(n, _)| n == name).unwrap().1;
        if now != data {
            assert!(name == "xl/worksheets/sheet1.xml" || name == "docProps/core.xml" || name == "xl/workbook.xml", "{name} changed");
        }
    }
    let mut again = open(&out);
    assert_eq!(again.execute("cell.get", json!({"cell": "B2"})).unwrap()["value"].as_f64(), Some(8.0));
}

#[test]
fn a_structural_edit_is_saved_with_the_original_content_put_back() {
    let file = foreign_file();
    let mut s = open(&file);
    s.execute("sheet.rename", json!({"name": "Renamed"})).unwrap_or_else(|e| panic!("{e}"));
    let out = saved(&mut s);
    let after = zip_parts(&out);
    let wb = String::from_utf8(after.iter().find(|(n, _)| n == "xl/workbook.xml").unwrap().1.clone()).unwrap();
    assert!(wb.contains("codeName=\"Keep\"") && wb.contains("Renamed"), "{wb}");
}

#[test]
fn a_save_that_cannot_keep_the_file_is_stopped_and_reported_to_the_host() {
    let file = foreign_file();
    let mut s = open(&file);
    s.execute("cell.set", json!({"cell": "B2", "input": "9"})).unwrap();
    // Nothing is lost here: no block is recorded.
    let _ = saved(&mut s);
    assert!(s.take_save_blocks().is_empty());
    // The original's package is damaged (its workbook part gone, as if it could not be read by
    // role again): the save is refused, says so, and is recorded for the host page. No file is
    // produced.
    let broken: Vec<(String, Vec<u8>)> = zip_parts(&file).into_iter().filter(|(n, _)| n == "[Content_Types].xml").collect();
    let doc = s.doc_mut().unwrap();
    let src = doc.source.as_ref().unwrap();
    doc.source =
        Some(std::sync::Arc::new(gridcraft_engine::io::Source { bytes: std::sync::Arc::from(make_zip(&broken).as_slice()), wb: src.wb.clone() }));
    let err = s.execute("file.saveBytes", json!({"format": "xlsx"})).unwrap_err().to_string();
    assert!(err.contains("Not saved"), "{err}");
    let blocks = s.take_save_blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].name, "foreign.xlsx");
    assert!(!blocks[0].lost.is_empty());
}

fn text_of(parts: &[(String, Vec<u8>)], n: &str) -> String {
    String::from_utf8(parts.iter().find(|(p, _)| p == n).unwrap().1.clone()).unwrap()
}

#[test]
fn an_edit_brings_the_cached_values_of_dependent_formulas_up_to_date() {
    let mut s = Session::new();
    s.new_workbook();
    s.execute("cell.set", json!({"cell": "A1", "input": "5"})).unwrap();
    s.execute("cell.set", json!({"cell": "B1", "input": "=A1*2"})).unwrap();
    s.execute("cell.set", json!({"cell": "C1", "input": "=B1+1"})).unwrap();
    let first = saved(&mut s);
    // Untouched: not a byte differs, and the file is not told to recalculate.
    let mut s = open(&first);
    let same = saved(&mut s);
    assert_eq!(same, first);
    // One cell edited: the formulas that depend on it show the new results in the file.
    s.execute("cell.set", json!({"cell": "A1", "input": "7"})).unwrap();
    let out = saved(&mut s);
    let parts = zip_parts(&out);
    let sheet = text_of(&parts, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<v>14</v>") && sheet.contains("<v>15</v>"), "{sheet}");
    assert!(!sheet.contains("<v>10</v>") && !sheet.contains("<v>11</v>"), "{sheet}");
    assert!(text_of(&parts, "xl/workbook.xml").contains("fullCalcOnLoad=\"1\""));
    // The formulas themselves are still there.
    assert!(sheet.contains("A1*2") && sheet.contains("B1+1"), "{sheet}");
}

#[test]
fn cell_values_mode_saves_cell_edits_and_stops_anything_more() {
    let file = foreign_file();
    let mut s = open(&file);
    s.cells_only = true;
    // Formatting is refused before it changes anything.
    assert!(s.execute("home.bold", json!({})).is_err());
    assert!(s.execute("sheet.rename", json!({"name": "Renamed"})).is_err());
    // Cell contents are entered and saved into the original.
    s.execute("cell.set", json!({"cell": "B2", "input": "日本語の値"})).unwrap();
    let out = saved(&mut s);
    assert!(s.take_save_blocks().is_empty());
    assert!(text_of(&zip_parts(&out), "xl/workbook.xml").contains("codeName=\"Keep\""));
    let mut again = open(&out);
    assert_eq!(again.execute("cell.get", json!({"cell": "B2"})).unwrap()["value"].as_str(), Some("日本語の値"));
    // A change that would rebuild the package (made here as a program would, past the mode) is
    // stopped and reported, not saved.
    s.cells_only = false;
    s.execute("sheet.rename", json!({"name": "Renamed"})).unwrap();
    s.cells_only = true;
    let err = s.execute("file.saveBytes", json!({"format": "xlsx"})).unwrap_err().to_string();
    assert!(err.contains("Not saved"), "{err}");
    let blocks = s.take_save_blocks();
    assert_eq!(blocks.len(), 1);
    assert!(blocks[0].lost[0].contains(gridcraft_engine::io::REBUILD_REFUSED), "{:?}", blocks[0].lost);
}

#[test]
fn cell_values_mode_does_not_save_a_workbook_that_was_not_opened_from_an_xlsx() {
    let mut s = Session::new();
    s.new_workbook();
    s.cells_only = true;
    s.execute("cell.set", json!({"cell": "A1", "input": "1"})).unwrap();
    assert!(s.execute("file.saveBytes", json!({"format": "xlsx"})).is_err());
    assert_eq!(s.take_save_blocks().len(), 1);
}

/// Real workbooks (`GRIDCRAFT_LOSSLESS_FIXTURES`), edited as a person does in cell-values mode:
/// Japanese text and numbers typed into cells, the selection and the view moved. The saved file
/// differs from the original only in that sheet's cells (and formula results that follow), the
/// shared strings it appends to, who saved when, and the ask to recalculate on opening.
#[test]
fn real_workbooks_edited_in_cell_values_mode_keep_every_other_part() {
    let Some(dir) = std::env::var_os("GRIDCRAFT_LOSSLESS_FIXTURES") else { return };
    let mut n = 0;
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("xlsx") {
            continue;
        }
        let name = path.display().to_string();
        let file = std::fs::read(&path).unwrap();
        let mut s = open(&file);
        s.cells_only = true;
        // The first constant text and number cells of the first sheet, and a cell below the data.
        let sheet = s.doc().unwrap().wb.sheets[0].clone();
        let text = sheet.cells.iter().find(|(_, c)| c.formula.is_none() && c.value.is_text()).map(|(r, _)| r.a1());
        let num = sheet.cells.iter().find(|(_, c)| c.formula.is_none() && c.value.is_number()).map(|(r, _)| r.a1());
        let below = gridcraft_engine::cell(sheet.cells.used_range().map_or(0, |r| r.end.row + 2), 1).a1();
        if let Some(t) = &text {
            s.execute("cell.set", json!({"cell": t, "input": "調査票の直し（ﾃｽﾄ）"})).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        if let Some(c) = &num {
            s.execute("cell.set", json!({"cell": c, "input": "12345"})).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        s.execute("cell.set", json!({"cell": below, "input": "追記"})).unwrap();
        s.execute("selection.set", json!({"range": "D10"})).ok();
        s.doc_mut().unwrap().store_view(&[(0, gridcraft_engine::cell(20, 5))]);
        let out = s.execute("file.saveBytes", json!({"format": "xlsx"})).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(s.take_save_blocks().is_empty(), "{name}");
        let out = base64_decode(out["base64"].as_str().unwrap()).unwrap();
        let (before, after) = (zip_parts(&file), zip_parts(&out));
        assert_eq!(before.len(), after.len(), "{name}: the same parts");
        for (part, data) in &before {
            let now = &after.iter().find(|(n, _)| n == part).unwrap_or_else(|| panic!("{name}: {part} is gone")).1;
            if now != data {
                assert!(
                    part == "xl/worksheets/sheet1.xml" || part == "docProps/core.xml" || part == "xl/workbook.xml" || part == "xl/sharedStrings.xml",
                    "{name}: {part} changed"
                );
            }
        }
        let mut again = open(&out);
        assert_eq!(again.execute("cell.get", json!({"cell": below})).unwrap()["value"].as_str(), Some("追記"), "{name}");
        if let Some(t) = &text {
            assert_eq!(again.execute("cell.get", json!({"cell": t})).unwrap()["value"].as_str(), Some("調査票の直し（ﾃｽﾄ）"), "{name}");
        }
        n += 1;
    }
    assert!(n > 0);
}
