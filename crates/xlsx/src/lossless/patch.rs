//! Tier 1: the original package with only the changed cells written into it.
//!
//! `base` is what GridCraft writes for the workbook as it was opened, `new` what it writes now.
//! Cells that differ between the two are the user's changes; they are spliced, as text, into the
//! original sheet XML. Every other byte of the original stays. When the change is anything but a
//! cell's value, formula or an existing style, this gives up (`Err(reason)`) and the caller goes
//! to the rebuild path, which is checked before it is saved.

use std::collections::{BTreeMap, HashMap};

use super::dom::{self, Node};
use crate::xml::esc;

type Cells<'a> = BTreeMap<(u32, u32), &'a Node>;

pub fn parse_ref(r: &str) -> Option<(u32, u32)> {
    let digits = r.find(|c: char| c.is_ascii_digit())?;
    let (letters, num) = r.split_at(digits);
    if letters.is_empty() {
        return None;
    }
    let mut col: u32 = 0;
    for ch in letters.bytes() {
        if !ch.is_ascii_uppercase() {
            return None;
        }
        col = col.checked_mul(26)?.checked_add(u32::from(ch - b'A') + 1)?;
    }
    Some((num.parse::<u32>().ok()?, col))
}

pub fn a1(row: u32, col: u32) -> String {
    let mut letters = Vec::new();
    let mut n = col;
    while n > 0 {
        letters.push(b'A' + ((n - 1) % 26) as u8);
        n = (n - 1) / 26;
    }
    letters.reverse();
    format!("{}{}", String::from_utf8_lossy(&letters), row)
}

fn sheet_data(root: &Node) -> Option<&Node> {
    root.child("sheetData")
}

/// A patched sheet's XML and the cells (row, column) written into it.
pub type Patched = (Vec<u8>, Vec<(u32, u32)>);

type Rows<'a> = BTreeMap<u32, &'a Node>;

fn cells_of(root: &Node) -> Result<(Cells<'_>, Rows<'_>), String> {
    let mut cells = BTreeMap::new();
    let mut rows = BTreeMap::new();
    let Some(sd) = sheet_data(root) else { return Ok((cells, rows)) };
    for row in sd.els().filter(|n| n.local == "row") {
        let r = row.attr("r").and_then(|v| v.parse::<u32>().ok());
        let mut last_row = r;
        if let Some(r) = r {
            rows.insert(r, row);
        }
        for c in row.els().filter(|n| n.local == "c") {
            let (cr, cc) = c.attr("r").and_then(parse_ref).ok_or("a cell without a reference")?;
            if last_row.is_some_and(|lr| lr != cr) {
                return Err("a cell outside its row".into());
            }
            last_row = Some(cr);
            cells.insert((cr, cc), c);
        }
    }
    Ok((cells, rows))
}

/// What a cell holds, independent of shared string numbering.
fn sig(c: &Node, sst: &[String]) -> String {
    let t = c.attr("t").unwrap_or("n");
    let t = if t == "n" { "" } else { t };
    let mut s = format!("s={}|t={t}", c.attr("s").unwrap_or("0"));
    let mut others: Vec<String> =
        c.attrs.iter().filter(|a| !matches!(a.local.as_str(), "r" | "s" | "t")).map(|a| format!("{}={}", a.local, a.value)).collect();
    others.sort();
    s.push_str(&format!("|{}", others.join(",")));
    for k in c.els() {
        match k.local.as_str() {
            "v" if t == "s" => {
                let idx = k.text().trim().parse::<usize>().ok();
                s.push_str(&format!("|v:{}", idx.and_then(|i| sst.get(i)).map_or("?", String::as_str)));
            }
            "v" => s.push_str(&format!("|v:{}", k.text())),
            _ => s.push_str(&format!("|{}", dom::canon(k))),
        }
    }
    s
}

pub fn sst_canon(sst: Option<&Node>) -> Vec<String> {
    sst.map(|r| r.els().filter(|n| n.local == "si").map(dom::canon).collect()).unwrap_or_default()
}

fn rest_canon(root: &Node) -> String {
    let mut s = String::new();
    s.push_str(&format!("<{}", root.qname()));
    for a in &root.attrs {
        s.push_str(&format!(" {{{}}}{}={}", a.ns, a.local, a.value));
    }
    for k in root.els() {
        match k.local.as_str() {
            "sheetData" | "dimension" => {}
            "sheetViews" => s.push_str(&dom::canon(&without_view_position(k))),
            _ => s.push_str(&dom::canon(k)),
        }
    }
    s
}

/// Attributes that say how the file was last looked at, not what it holds: where the window was
/// scrolled to, the zoom, the selected tab and the active pane.
const VIEW_POSITION: &[(&str, &str)] = &[
    ("sheetView", "topLeftCell"),
    ("sheetView", "tabSelected"),
    ("sheetView", "zoomScale"),
    ("sheetView", "zoomScaleNormal"),
    ("sheetView", "zoomScalePageLayoutView"),
    ("sheetView", "zoomScaleSheetLayoutView"),
    ("pane", "topLeftCell"),
    ("pane", "activePane"),
    ("workbookView", "activeTab"),
    ("workbookView", "firstSheet"),
];

/// The element without the view position ([`VIEW_POSITION`]) and the selected cells. A patch keeps
/// the original's views byte for byte, so scrolling, clicking a cell, zooming or switching sheets
/// before a save is no reason to rebuild the package (and loses nothing the file held). Panes,
/// split sizes, gridlines and the other view settings still count.
pub fn without_view_position(n: &Node) -> Node {
    fn strip(n: &mut Node) {
        let local = n.local.clone();
        n.attrs.retain(|a| !VIEW_POSITION.contains(&(local.as_str(), a.local.as_str())));
        n.kids.retain(|k| !matches!(k, dom::Kid::El(e) if e.local == "selection"));
        for k in &mut n.kids {
            if let dom::Kid::El(e) = k {
                strip(e);
            }
        }
    }
    let mut c = n.clone();
    strip(&mut c);
    c
}

struct Op {
    start: usize,
    end: usize,
    text: String,
}

/// The shared strings of the original, with what this save appends.
pub struct OSst {
    pub part: Option<String>,
    first: HashMap<String, usize>,
    base_len: usize,
    appended: Vec<String>,
    appended_canon: HashMap<String, usize>,
    pub refs_added: usize,
}

impl OSst {
    pub fn new(part: Option<String>, root: Option<&Node>) -> OSst {
        let mut first = HashMap::new();
        let mut n = 0;
        if let Some(r) = root {
            for si in r.els().filter(|n| n.local == "si") {
                first.entry(dom::canon(si)).or_insert(n);
                n += 1;
            }
        }
        OSst { part, first, base_len: n, appended: vec![], appended_canon: HashMap::new(), refs_added: 0 }
    }
}

pub struct Ctx<'a> {
    pub osst: OSst,
    pub bsst: Vec<String>,
    pub fsst: Vec<&'a Node>,
    pub fsst_canon: Vec<String>,
    pub style_map: HashMap<String, String>,
    pub formulas_changed: bool,
}

fn is_plain_si(si: &Node) -> bool {
    si.els().count() == 1 && si.child("t").is_some_and(|t| !t.has_els())
}

/// The string cell's content in the original's form: `(t, children xml)`.
fn string_form(ctx: &mut Ctx<'_>, idx: usize) -> Result<(&'static str, String), String> {
    let canon = ctx.fsst_canon.get(idx).ok_or("a string index outside the table")?.clone();
    let si = *ctx.fsst.get(idx).ok_or("a string index outside the table")?;
    ctx.osst.refs_added += 1;
    if let Some(&i) = ctx.osst.first.get(&canon) {
        return Ok(("s", format!("<v>{i}</v>")));
    }
    if !is_plain_si(si) {
        return Err("a string with formatting or readings that the original does not hold".into());
    }
    if ctx.osst.part.is_some() {
        let i = match ctx.osst.appended_canon.get(&canon) {
            Some(&i) => i,
            None => {
                let i = ctx.osst.base_len + ctx.osst.appended.len();
                ctx.osst.appended.push(dom::to_string(si));
                ctx.osst.appended_canon.insert(canon, i);
                i
            }
        };
        Ok(("s", format!("<v>{i}</v>")))
    } else {
        let t = si.child("t").ok_or("a string without text")?;
        let mut s = String::from("<is>");
        dom::write(t, &[], &mut s);
        s.push_str("</is>");
        Ok(("inlineStr", s))
    }
}

/// Whether two formula cells cache the same result. Numbers compare as numbers, so `1E-3` and
/// `0.001` are the same.
fn cached_equal(o: &Node, f: &Node) -> bool {
    fn kind(c: &Node) -> &str {
        c.attr("t").unwrap_or("n")
    }
    if kind(o) != kind(f) {
        return false;
    }
    let (ov, fv) = (o.child("v").map(Node::text).unwrap_or_default(), f.child("v").map(Node::text).unwrap_or_default());
    if kind(o) == "n" {
        match (ov.trim().parse::<f64>(), fv.trim().parse::<f64>()) {
            (Ok(a), Ok(b)) => a == b || (a - b).abs() <= 1e-12 * a.abs().max(b.abs()),
            _ => ov == fv,
        }
    } else {
        ov == fv
    }
}

fn build_cell(ctx: &mut Ctx<'_>, o: Option<(&Node, &str)>, b: Option<&Node>, f: &Node) -> Result<String, String> {
    if f.attrs.iter().any(|a| !matches!(a.local.as_str(), "r" | "s" | "t")) {
        return Err("a cell with extra properties (dynamic array, metadata)".into());
    }
    let r = f.attr("r").ok_or("a cell without a reference")?;
    let f_s = f.attr("s").unwrap_or("0");
    let b_s = b.map(|b| b.attr("s").unwrap_or("0"));
    // The style: the original's own number when the style did not change.
    let s_out: Option<String> = if b_s == Some(f_s) {
        o.and_then(|(o, _)| o.attr("s").map(str::to_string))
    } else if f_s == "0" {
        Some("0".to_string())
    } else {
        Some(ctx.style_map.get(f_s).cloned().ok_or_else(|| format!("a style the original does not have (cell {r}, style {f_s}, was {b_s:?})"))?)
    };
    let s_out = s_out.filter(|s| !(s == "0" && o.is_none_or(|(o, _)| o.attr("s").is_none())));
    // The value.
    let ft = f.attr("t").unwrap_or("n");
    let mut children = String::new();
    let f_el = f.child("f");
    if let Some(fe) = f_el
        && (fe.attrs.iter().any(|a| a.local == "t" && a.value != "normal") || fe.attr("si").is_some())
    {
        return Err("a shared, array or table formula was written".into());
    }
    let b_f = b.and_then(|b| b.child("f"));
    let f_same = match (f_el, b_f) {
        (Some(x), Some(y)) => dom::canon(x) == dom::canon(y),
        (None, None) => true,
        _ => false,
    };
    let o_f = o.and_then(|(o, _)| o.child("f"));
    if let Some(of) = o_f {
        let shared = of.attr("t") == Some("shared") || of.attr("t") == Some("array");
        if shared && !f_same && (of.attr("ref").is_some() || of.attr("t") == Some("array")) {
            return Err("the formula edited is the head of a shared or array formula".into());
        }
    }
    if o.is_some_and(|(o, _)| o.attrs.iter().any(|a| !matches!(a.local.as_str(), "r" | "s" | "t"))) && !f_same {
        return Err("an edited formula in a cell with metadata".into());
    }
    if let Some(fe) = f_el {
        match (f_same, o_f, o) {
            (true, Some(_), Some((_, text))) => children.push_str(&slice_of(text, o_f)),
            _ => dom::write(fe, &[], &mut children),
        }
    }
    let mut t_out: Option<&str> = match ft {
        "n" => None,
        "inlineStr" => Some("inlineStr"),
        other => Some(match other {
            "b" => "b",
            "e" => "e",
            "str" => "str",
            "d" => "d",
            "s" => "s",
            _ => return Err("an unknown cell type".into()),
        }),
    };
    if ft == "s" {
        let idx = f.child("v").and_then(|v| v.text().trim().parse::<usize>().ok()).ok_or("a string without an index")?;
        let (t, xml) = string_form(ctx, idx)?;
        t_out = Some(t);
        children.push_str(&xml);
    } else if ft == "inlineStr" {
        if let Some(is) = f.child("is") {
            dom::write(is, &[], &mut children);
        }
    } else if let Some(v) = f.child("v") {
        children.push_str(&format!("<v>{}</v>", esc(&v.text())));
    }
    if let Some((o, text)) = o
        && let Some(ext) = o.child("extLst")
    {
        children.push_str(&text_of(text, ext));
    }
    // Start tag.
    let mut tag = String::from("<c");
    let mut wrote_s = false;
    let mut wrote_t = false;
    let attrs: Vec<(String, String)> = match o {
        Some((o, _)) => o.attrs.iter().map(|a| (a.local.clone(), a.value.clone())).collect(),
        None => vec![("r".into(), r.into())],
    };
    for (k, v) in attrs {
        match k.as_str() {
            "s" => {
                wrote_s = true;
                if let Some(s) = &s_out {
                    tag.push_str(&format!(" s=\"{}\"", crate::xml::esc_attr(s)));
                }
            }
            "t" => {
                wrote_t = true;
                if let Some(t) = t_out {
                    tag.push_str(&format!(" t=\"{t}\""));
                } else if v == "n" {
                    tag.push_str(" t=\"n\"");
                }
            }
            _ => tag.push_str(&format!(" {k}=\"{}\"", crate::xml::esc_attr(&v))),
        }
    }
    if !wrote_s && let Some(s) = &s_out {
        tag.push_str(&format!(" s=\"{}\"", crate::xml::esc_attr(s)));
    }
    if !wrote_t && let Some(t) = t_out {
        tag.push_str(&format!(" t=\"{t}\""));
    }
    if children.is_empty() {
        tag.push_str("/>");
        Ok(tag)
    } else {
        tag.push('>');
        tag.push_str(&children);
        tag.push_str("</c>");
        Ok(tag)
    }
}

fn slice_of(text: &str, n: Option<&Node>) -> String {
    n.map(|n| text_of(text, n)).unwrap_or_default()
}

fn text_of(text: &str, n: &Node) -> String {
    text.get(n.span.0..n.span.1).unwrap_or_default().to_string()
}

fn strip_attr(tag: &str, name: &str) -> String {
    let pat = format!(" {name}=\"");
    if let Some(i) = tag.find(&pat) {
        let rest = &tag[i + pat.len()..];
        if let Some(j) = rest.find('"') {
            return format!("{}{}", &tag[..i], &rest[j + 1..]);
        }
    }
    tag.to_string()
}

fn range_union(a: &str, b: &str) -> Option<String> {
    let rect = |s: &str| -> Option<(u32, u32, u32, u32)> {
        let (x, y) = s.split_once(':').unwrap_or((s, s));
        let (r0, c0) = parse_ref(x)?;
        let (r1, c1) = parse_ref(y)?;
        Some((r0.min(r1), c0.min(c1), r0.max(r1), c0.max(c1)))
    };
    let (a, b) = (rect(a)?, rect(b)?);
    let (r0, c0, r1, c1) = (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3));
    Some(if (r0, c0) == (r1, c1) { a1(r0, c0) } else { format!("{}:{}", a1(r0, c0), a1(r1, c1)) })
}

/// Patches one sheet. Returns the new XML and the cells written.
pub fn patch_sheet(ctx: &mut Ctx<'_>, o_bytes: &[u8], b_bytes: &[u8], f_bytes: &[u8]) -> Result<Patched, String> {
    let o = dom::parse(o_bytes)?;
    let b = dom::parse(b_bytes)?;
    let f = dom::parse(f_bytes)?;
    if !o.prefix.is_empty() || !f.prefix.is_empty() {
        return Err("a sheet written with a namespace prefix".into());
    }
    if rest_canon(&b) != rest_canon(&f) {
        return Err("something besides cells changed on the sheet".into());
    }
    let otext = String::from_utf8_lossy(crate::xml::to_utf8(o_bytes).as_ref()).into_owned();
    // The spans are byte offsets into the original text.
    let (ocells, orows) = cells_of(&o)?;
    let (bcells, brows) = cells_of(&b)?;
    let (fcells, frows) = cells_of(&f)?;
    // Rows: attributes other than the spans hint must not differ. A height that follows the
    // content (no `customHeight`) is not one: an edit refits it, and the original's row, height
    // included, is what the patch keeps.
    let row_attrs = |n: &Node| -> Vec<(String, String)> {
        let custom = matches!(n.attr("customHeight"), Some("1" | "true"));
        let mut v: Vec<_> = n
            .attrs
            .iter()
            .filter(|a| !matches!(a.local.as_str(), "r" | "spans") && !(a.local == "ht" && !custom))
            .map(|a| (a.local.clone(), a.value.clone()))
            .collect();
        v.sort();
        v
    };
    for (r, fr) in &frows {
        match brows.get(r) {
            Some(br) if row_attrs(br) != row_attrs(fr) => return Err(format!("the properties of row {r} changed ({:?} → {:?})", row_attrs(br), row_attrs(fr))),
            None if !row_attrs(fr).is_empty() => return Err("a row with properties was added".into()),
            _ => {}
        }
    }
    for (r, br) in &brows {
        if !frows.contains_key(r) && !row_attrs(br).is_empty() {
            return Err("a row with properties was removed".into());
        }
    }
    let mut keys: Vec<(u32, u32)> = bcells.keys().chain(fcells.keys()).copied().collect();
    keys.sort_unstable();
    keys.dedup();
    let mut ops: Vec<Op> = Vec::new();
    let mut changed = Vec::new();
    // New cells per row with no cell element of the original to replace.
    let mut inserts: BTreeMap<u32, Vec<(u32, String)>> = BTreeMap::new();
    let ostr = |n: &Node| text_of(&otext, n);
    for k in keys {
        let (bc, fc) = (bcells.get(&k).copied(), fcells.get(&k).copied());
        let same = match (bc, fc) {
            (Some(x), Some(y)) => sig(x, &ctx.bsst) == sig(y, &ctx.fsst_canon),
            (None, None) => true,
            _ => false,
        };
        let oc = ocells.get(&k).copied();
        // A formula nobody edited whose cached value in the original is not what the engine now
        // computes: the cache is stale and is brought up to date (formula and format stay).
        let stale = same
            && match (oc, fc) {
                (Some(o), Some(f)) => o.child("f").is_some() && f.child("f").is_some() && !cached_equal(o, f),
                _ => false,
            };
        if same && !stale {
            continue;
        }
        if bc.is_some_and(|c| c.child("f").is_some()) != fc.is_some_and(|c| c.child("f").is_some()) {
            ctx.formulas_changed = true;
        }
        changed.push(k);
        match fc {
            None => {
                if let Some(oc) = oc {
                    if let Some(of) = oc.child("f") {
                        if of.attr("t") == Some("array") || (of.attr("t") == Some("shared") && of.attr("ref").is_some()) {
                            return Err("the head of a shared or array formula was cleared".into());
                        }
                        ctx.formulas_changed = true;
                    }
                    ops.push(Op { start: oc.span.0, end: oc.span.1, text: String::new() });
                }
            }
            Some(fc) => {
                let text = build_cell(ctx, oc.map(|n| (n, otext.as_str())), bc, fc)?;
                match oc {
                    Some(oc) => ops.push(Op { start: oc.span.0, end: oc.span.1, text }),
                    None => inserts.entry(k.0).or_default().push((k.1, text)),
                }
            }
        }
    }
    let sd = sheet_data(&o);
    let sd_close = "</sheetData>".len();
    let mut new_rows: Vec<(u32, String)> = Vec::new();
    for (row, cells) in &inserts {
        match orows.get(row) {
            Some(orow) => {
                let empty_el = orow.span == orow.open;
                if empty_el {
                    let tag = ostr_open(&otext, orow);
                    let tag = strip_attr(tag.trim_end_matches("/>").trim_end(), "spans");
                    let body: String = cells.iter().map(|(_, t)| t.as_str()).collect();
                    ops.push(Op { start: orow.span.0, end: orow.span.1, text: format!("{tag}>{body}</row>") });
                } else {
                    let tag = ostr_open(&otext, orow);
                    if tag.contains(" spans=\"") {
                        ops.push(Op { start: orow.open.0, end: orow.open.1, text: strip_attr(&tag, "spans") });
                    }
                    let ocols: Vec<&Node> = orow.els().filter(|n| n.local == "c").collect();
                    let end_tag = orow.span.1.checked_sub("</row>".len()).ok_or("a row without an end tag")?;
                    if otext.get(end_tag..orow.span.1) != Some("</row>") {
                        return Err("a row written with a namespace prefix".into());
                    }
                    for (col, text) in cells {
                        let next = ocols.iter().find(|c| c.attr("r").and_then(parse_ref).is_some_and(|(_, cc)| cc > *col));
                        let pos = next.map_or(end_tag, |c| c.span.0);
                        ops.push(Op { start: pos, end: pos, text: text.clone() });
                    }
                }
            }
            None => {
                let body: String = cells.iter().map(|(_, t)| t.as_str()).collect();
                new_rows.push((*row, format!("<row r=\"{row}\">{body}</row>")));
            }
        }
    }
    if !new_rows.is_empty() {
        let sd = sd.ok_or("a sheet without cell data")?;
        if sd.span == sd.open {
            let body: String = new_rows.iter().map(|(_, t)| t.as_str()).collect();
            let tag = ostr_open(&otext, sd);
            let tag = tag.trim_end_matches("/>").trim_end().to_string();
            ops.push(Op { start: sd.span.0, end: sd.span.1, text: format!("{tag}>{body}</sheetData>") });
        } else {
            let end_tag = sd.span.1.checked_sub(sd_close).ok_or("no end tag")?;
            for (row, text) in new_rows {
                let pos = orows.range((row + 1)..).next().map_or(end_tag, |(_, n)| n.span.0);
                ops.push(Op { start: pos, end: pos, text });
            }
        }
    }
    // The used range grows with new cells.
    if let (Some(od), Some(bd), Some(fd)) = (o.child("dimension"), b.child("dimension"), f.child("dimension"))
        && bd.attr("ref") != fd.attr("ref")
    {
        let u = range_union(od.attr("ref").unwrap_or("A1"), fd.attr("ref").unwrap_or("A1")).ok_or("an unreadable dimension")?;
        let mut nd = od.clone();
        nd.set_attr("ref", &u);
        ops.push(Op { start: od.span.0, end: od.span.1, text: dom::to_string(&nd) });
    }
    ops.sort_by_key(|o| (o.start, o.end));
    let mut text = otext.clone();
    let _ = ostr;
    let mut last_start = usize::MAX;
    for op in ops.iter().rev() {
        if op.end > last_start {
            return Err("two edits overlap".into());
        }
        last_start = op.start;
        text.replace_range(op.start..op.end, &op.text);
    }
    Ok((text.into_bytes(), changed))
}

fn ostr_open(text: &str, n: &Node) -> String {
    text.get(n.open.0..n.open.1).unwrap_or_default().to_string()
}

/// The shared strings part with the appended items, counts raised.
pub fn extend_sst(bytes: &[u8], osst: &OSst) -> Result<Vec<u8>, String> {
    if osst.appended.is_empty() && osst.refs_added == 0 {
        return Ok(bytes.to_vec());
    }
    let root = dom::parse(bytes)?;
    if !root.prefix.is_empty() {
        return Err("shared strings written with a namespace prefix".into());
    }
    let mut text = String::from_utf8_lossy(crate::xml::to_utf8(bytes).as_ref()).into_owned();
    let close = "</sst>";
    if root.span.0 == root.open.0 && root.span == root.open {
        return Err("an empty shared string table".into());
    }
    let end = root.span.1.checked_sub(close.len()).ok_or("no end tag")?;
    if text.get(end..root.span.1) != Some(close) {
        return Err("shared strings end oddly".into());
    }
    text.insert_str(end, &osst.appended.concat());
    let tag = text.get(root.open.0..root.open.1).unwrap_or_default().to_string();
    let bump = |tag: String, name: &str, by: usize| -> String {
        let pat = format!(" {name}=\"");
        if let Some(i) = tag.find(&pat) {
            let rest = &tag[i + pat.len()..];
            if let Some(j) = rest.find('"')
                && let Ok(n) = rest[..j].parse::<usize>()
            {
                return format!("{}{}{}\"{}", &tag[..i], pat, n + by, &rest[j + 1..]);
            }
        }
        tag
    };
    let new_tag = bump(bump(tag.clone(), "count", osst.refs_added), "uniqueCount", osst.appended.len());
    text.replace_range(root.open.0..root.open.1, &new_tag);
    Ok(text.into_bytes())
}

/// Maps a number in the writer's cell styles to the original's, by cells both have.
pub fn style_map(pairs: &[(Node, Node)]) -> HashMap<String, String> {
    let mut votes: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for (o, b) in pairs {
        let (Ok((oc, _)), Ok((bc, _))) = (cells_of(o), cells_of(b)) else { continue };
        for (k, bn) in &bc {
            if let Some(on) = oc.get(k) {
                *votes.entry(bn.attr("s").unwrap_or("0").to_string()).or_default().entry(on.attr("s").unwrap_or("0").to_string()).or_default() += 1;
            }
        }
        // A cell typed into an empty cell takes its column's format, which no cell may use yet.
        let cols = |n: &Node| -> Vec<(u32, u32, String)> {
            n.child("cols")
                .map(|c| {
                    c.els()
                        .filter(|e| e.local == "col")
                        .filter_map(|e| Some((e.attr("min")?.parse().ok()?, e.attr("max")?.parse().ok()?, e.attr("style").unwrap_or("0").to_string())))
                        .collect()
                })
                .unwrap_or_default()
        };
        let ocols = cols(o);
        for (b0, b1, bs) in cols(b) {
            for (o0, o1, os) in &ocols {
                if b0 <= *o1 && *o0 <= b1 {
                    *votes.entry(bs.clone()).or_default().entry(os.clone()).or_default() += 1;
                }
            }
        }
    }
    votes.into_iter().filter_map(|(b, v)| v.into_iter().max_by_key(|(s, n)| (*n, std::cmp::Reverse(s.clone()))).map(|(o, _)| (b, o))).collect()
}
