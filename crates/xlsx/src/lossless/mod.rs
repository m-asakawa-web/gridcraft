//! Saving over the file that was opened without losing anything it held.
//!
//! GridCraft's writer builds a package from its model, and the model holds what GridCraft
//! understands, not everything a file can say. Saving a file by writing the model drops the rest
//! (workbook flags, colour palettes, shape effects, phonetic readings, extension lists…). That is
//! not acceptable for a file someone else made, so [`save_over`] works from the original instead:
//!
//! 1. The workbook as it was opened (`base`) and as it is now (`current`) are both written with the
//!    ordinary writer. A part that is the same in both was not touched by the user.
//! 2. Nothing changed: the original bytes are the result.
//! 3. Only cells changed (value, formula, an existing style): the changed cells are spliced into
//!    the original sheet XML; every other byte of the package stays, and the shared strings,
//!    document properties and calculation chain are adjusted just enough.
//! 4. Anything else changed: the new package is built and what the original held and the writer
//!    cannot say is put back into it ([`restore`]).
//! 5. In every case the result is compared with the original ([`verify`]). A part, element or
//!    attribute the user did not change that is missing or different stops the save: the caller
//!    gets [`Error::Blocked`] with the list. A save is never silently lossy.

pub(crate) mod dom;
mod patch;
pub(crate) mod pkg;
mod restore;
mod verify;

use gridcraft_model::Workbook;

use crate::IoError;
use pkg::{Parts, Roles};

/// How a save was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Nothing changed: the original bytes.
    Unchanged,
    /// The original with only the changed cells written into it.
    Patched,
    /// The new package, with what the original held put back.
    Rebuilt,
}

#[derive(Debug)]
pub struct Saved {
    pub bytes: Vec<u8>,
    pub mode: Mode,
    /// Why the cheaper way was not taken, and other remarks.
    pub notes: Vec<String>,
}

#[derive(Debug)]
pub enum Error {
    Write(IoError),
    /// The save would have lost or changed things the user did not touch. Nothing was produced.
    Blocked(Vec<String>),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Write(e) => write!(f, "{e}"),
            Error::Blocked(lost) => {
                write!(
                    f,
                    "Not saved: saving would have lost or changed content of the original file that you did not edit ({} item(s)): ",
                    lost.len()
                )?;
                write!(f, "{}", lost.iter().take(5).cloned().collect::<Vec<_>>().join("; "))?;
                if lost.len() > 5 {
                    write!(f, "; …")?;
                }
                Ok(())
            }
        }
    }
}

/// Who and when, for the document properties of a changed file.
#[derive(Clone, Debug, Default)]
pub struct Stamp {
    pub author: String,
    /// `2026-12-07T12:34:56Z`; `None` leaves the original's time alone.
    pub now: Option<String>,
}

impl Stamp {
    /// The current time in the form the properties part holds it.
    pub fn now_iso() -> Option<String> {
        let ms = gridcraft_core::date::unix_now_ms()?;
        let secs = (ms / 1000.0).floor() as i64;
        let (y, m, d) = gridcraft_core::date::civil_from_days(secs.div_euclid(86_400));
        let rem = secs.rem_euclid(86_400);
        Some(format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60))
    }
}

type Writer<'a> = &'a dyn Fn(&Workbook) -> Result<Vec<u8>, IoError>;

/// Saves `current` over `original` (the bytes of the file `base` was read from).
/// `write` is the ordinary writer, with whatever wrapping the caller's own save has.
pub fn save_over(original: &[u8], base: &Workbook, current: &Workbook, stamp: &Stamp, write: Writer<'_>) -> Result<Saved, Error> {
    let o = pkg::unzip(original).map_err(|e| Error::Blocked(vec![format!("the original file cannot be read again: {e}")]))?;
    let b_bytes = write(base).map_err(Error::Write)?;
    let f_bytes = write(current).map_err(Error::Write)?;
    let b = pkg::unzip(&b_bytes).map_err(|e| Error::Write(IoError::Zip(e)))?;
    let f = pkg::unzip(&f_bytes).map_err(|e| Error::Write(IoError::Zip(e)))?;
    let mut notes = Vec::new();
    if same_parts(&b, &f) {
        return Ok(Saved { bytes: original.to_vec(), mode: Mode::Unchanged, notes });
    }
    let (ro, rb, rf) = (pkg::roles(&o), pkg::roles(&b), pkg::roles(&f));
    if let (Some(ro), Some(rb), Some(rf)) = (&ro, &rb, &rf) {
        match try_patch(&o, &b, &f, ro, rb, rf, stamp) {
            Ok((parts, changed)) => {
                let lost = verify::patched(&o, &parts, ro, &changed);
                let lost = if lost.is_empty() { verify::read_back(&parts, &f, Some((&o, &changed, ro))) } else { lost };
                if !lost.is_empty() {
                    return Err(Error::Blocked(lost));
                }
                let bytes = pkg::zip(&parts).map_err(Error::Write)?;
                return Ok(Saved { bytes, mode: Mode::Patched, notes });
            }
            Err(why) => notes.push(format!("rebuilt, not patched: {why}")),
        }
    } else {
        notes.push("rebuilt, not patched: the package layout is not the usual one".into());
    }
    let mut parts = restore::rebuild(&o, &b, &f, ro.as_ref(), rb.as_ref(), rf.as_ref(), stamp);
    if let Some(rf) = &rf
        && let Some(wb) = parts.get(&rf.workbook)
        && let Ok(out) = with_full_calc(wb)
    {
        parts.set(&rf.workbook, out);
    }
    let lost = verify::rebuilt(&o, &parts, &b, ro.as_ref(), rb.as_ref());
    let lost = if lost.is_empty() { verify::read_back(&parts, &f, None) } else { lost };
    if !lost.is_empty() {
        return Err(Error::Blocked(lost));
    }
    let bytes = pkg::zip(&parts).map_err(Error::Write)?;
    Ok(Saved { bytes, mode: Mode::Rebuilt, notes })
}

/// The workbook part with `fullCalcOnLoad="1"` on `calcPr`, so a spreadsheet application opening
/// the saved file recalculates every formula. Everything else of the part stays as written.
pub(crate) fn with_full_calc(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "a workbook part that is not UTF-8".to_string())?;
    let root = dom::parse(bytes)?;
    if !root.prefix.is_empty() {
        return Err("a workbook written with a namespace prefix".into());
    }
    let (start, end, new) = match root.child("calcPr") {
        Some(c) => {
            if c.attr("fullCalcOnLoad") == Some("1") || c.attr("fullCalcOnLoad") == Some("true") {
                return Ok(bytes.to_vec());
            }
            let mut n = c.clone();
            n.set_attr("fullCalcOnLoad", "1");
            (c.span.0, c.span.1, dom::to_string(&n))
        }
        None => {
            // After definedNames, before the elements the schema puts later.
            const LATER: &[&str] = &[
                "oleSize",
                "customWorkbookViews",
                "pivotCaches",
                "smartTagPr",
                "smartTagTypes",
                "webPublishing",
                "fileRecoveryPr",
                "webPublishObjects",
                "extLst",
            ];
            let at = match root.els().find(|n| LATER.contains(&n.local.as_str())) {
                Some(n) => n.span.0,
                None => text.rfind("</").ok_or("an odd workbook part")?,
            };
            let mut n = dom::Node::new(&root.ns, "", "calcPr");
            n.set_attr("fullCalcOnLoad", "1");
            (at, at, dom::to_string(&n))
        }
    };
    let mut out = text.to_string();
    out.replace_range(start..end, &new);
    Ok(out.into_bytes())
}

/// Whether two workbook parts differ only in the view position ([`patch::without_view_position`]).
fn same_but_view(a: &[u8], b: Option<&[u8]>) -> bool {
    match (dom::parse(a), b.map(dom::parse)) {
        (Ok(a), Some(Ok(b))) => dom::canon(&patch::without_view_position(&a)) == dom::canon(&patch::without_view_position(&b)),
        _ => false,
    }
}

fn same_parts(a: &Parts, b: &Parts) -> bool {
    a.list == b.list
}

fn try_patch(o: &Parts, b: &Parts, f: &Parts, ro: &Roles, rb: &Roles, rf: &Roles, stamp: &Stamp) -> Result<(Parts, Changed), String> {
    use std::collections::BTreeMap;
    let names = |r: &Roles| r.sheets.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    if names(ro) != names(rb) || names(rb) != names(rf) {
        return Err("the sheets differ".into());
    }
    if b.names() != f.names() {
        return Err("the parts differ".into());
    }
    let sheet_parts_b: Vec<&str> = rb.sheets.iter().map(|(_, p)| p.as_str()).collect();
    let mut touched: Vec<usize> = Vec::new();
    for (n, bytes) in &b.list {
        if f.get(n) == Some(bytes.as_slice()) {
            continue;
        }
        if let Some(i) = sheet_parts_b.iter().position(|p| p == n) {
            touched.push(i);
        } else if Some(n) == rb.sst.as_ref() {
            // Follows from the sheets.
        } else if n == &rb.workbook && same_but_view(bytes, f.get(n)) {
            // Only the active sheet changed: the original's workbook part is kept.
        } else {
            return Err(format!("{n} changed"));
        }
    }
    // A changed string moves no index, so a sheet's own bytes can match while its text differs. And
    // the engine recalculates formulas the user never touched, so a cached value in the original
    // may be stale on any sheet: every sheet is examined.
    touched = (0..rb.sheets.len()).collect();
    let osst_root = ro.sst.as_ref().and_then(|p| pkg::node_of(o, p));
    let bsst_node = rb.sst.as_ref().and_then(|p| pkg::node_of(b, p));
    let fsst_node = rf.sst.as_ref().and_then(|p| pkg::node_of(f, p));
    let fsst: Vec<&dom::Node> = fsst_node.as_ref().map(|r| r.els().filter(|n| n.local == "si").collect()).unwrap_or_default();
    let attempt = |style_map: std::collections::HashMap<String, String>| -> Result<(Parts, Changed), String> {
        let mut ctx = patch::Ctx {
            osst: patch::OSst::new(ro.sst.clone(), osst_root.as_ref()),
            bsst: patch::sst_canon(bsst_node.as_ref()),
            fsst_canon: fsst.iter().map(|n| dom::canon(n)).collect(),
            fsst: fsst.clone(),
            style_map,
            formulas_changed: false,
        };
        let mut r = o.clone();
        let mut changed: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
        for &i in &touched {
            let (ob, bb, fb) = (
                o.get(&ro.sheets[i].1).ok_or("a sheet part is missing")?,
                b.get(&rb.sheets[i].1).ok_or("a sheet part is missing")?,
                f.get(&rf.sheets[i].1).ok_or("a sheet part is missing")?,
            );
            let (bytes, cells) = patch::patch_sheet(&mut ctx, ob, bb, fb)?;
            r.set(&ro.sheets[i].1, bytes);
            changed.insert(ro.sheets[i].1.clone(), cells);
        }
        if let Some(p) = &ro.sst {
            let ob = o.get(p).ok_or("the shared strings are missing")?;
            r.set(p, patch::extend_sst(ob, &ctx.osst)?);
        }
        if ctx.formulas_changed
            && let Some(cc) = &ro.calc_chain
        {
            drop_calc_chain(&mut r, ro, cc)?;
        }
        if let Some(core) = &ro.core
            && let Some(bytes) = o.get(core)
        {
            r.set(core, restore::stamp_core(bytes, stamp));
        }
        let wrote = changed.values().any(|c| !c.is_empty()) || ctx.osst.refs_added > 0;
        if wrote && let Some(wb) = o.get(&ro.workbook) {
            r.set(&ro.workbook, with_full_calc(wb)?);
        }
        Ok((r, changed))
    };
    match attempt(Default::default()) {
        Err(e) if e.contains("style") => {
            let mut pairs = Vec::new();
            for i in 0..ro.sheets.len() {
                if let (Some(ob), Some(bb)) = (o.get(&ro.sheets[i].1), b.get(&rb.sheets[i].1))
                    && let (Ok(on), Ok(bn)) = (dom::parse(ob), dom::parse(bb))
                {
                    pairs.push((on, bn));
                }
            }
            attempt(patch::style_map(&pairs))
        }
        other => other,
    }
}

/// What a patch wrote: sheet part → cells (row, column).
pub type Changed = std::collections::BTreeMap<String, Vec<(u32, u32)>>;

fn drop_calc_chain(r: &mut Parts, ro: &Roles, cc: &str) -> Result<(), String> {
    r.remove(cc);
    let ct = String::from_utf8(r.get("[Content_Types].xml").ok_or("no content types")?.to_vec()).map_err(|e| e.to_string())?;
    let needle = format!("PartName=\"/{cc}\"");
    if let Some(i) = ct.find(&needle) {
        let start = ct[..i].rfind('<').ok_or("odd content types")?;
        let end = ct[i..].find("/>").ok_or("odd content types")? + i + 2;
        let mut t = ct.clone();
        t.replace_range(start..end, "");
        r.set("[Content_Types].xml", t.into_bytes());
    }
    let rn = pkg::rels_name(&ro.workbook);
    let rel = String::from_utf8(r.get(&rn).ok_or("no workbook relationships")?.to_vec()).map_err(|e| e.to_string())?;
    if let Some(i) = rel.find("/calcChain\"") {
        let start = rel[..i].rfind('<').ok_or("odd relationships")?;
        let end = rel[i..].find("/>").ok_or("odd relationships")? + i + 2;
        let mut t = rel.clone();
        t.replace_range(start..end, "");
        r.set(&rn, t.into_bytes());
    }
    Ok(())
}

/// Which member of the SpreadsheetML family a package is, from the content type of its workbook
/// part; `None` when it is none of them.
pub fn package_kind(bytes: &[u8]) -> Option<crate::XlsxKind> {
    use crate::XlsxKind::*;
    let p = pkg::unzip(bytes).ok()?;
    let ct = pkg::node_of(&p, "[Content_Types].xml")?;
    ct.els()
        .filter(|n| n.local == "Override")
        .filter_map(|n| n.attr("ContentType"))
        .find_map(|ty| [Workbook, MacroWorkbook, Template, MacroTemplate].into_iter().find(|k| k.main_content_type() == ty))
}
