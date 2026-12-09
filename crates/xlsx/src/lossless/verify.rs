//! The check made before a save is let out: what the original held and the user did not edit must
//! still be there. Anything missing is returned as a sentence; an empty list means nothing was lost.

use std::collections::{BTreeMap, BTreeSet};

use super::Changed;
use super::dom::{self, Node};
use super::patch::{a1, parse_ref, sst_canon};
use super::pkg::{self, Parts, Roles};

fn cap(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    if v.len() > 50 {
        let n = v.len() - 50;
        v.truncate(50);
        v.push(format!("… and {n} more"));
    }
    v
}

fn is_xml(name: &str) -> bool {
    name.ends_with(".xml") || name.ends_with(".rels") || name.ends_with(".vml")
}

/// A patched package against the original: only what was written may differ.
pub fn patched(o: &Parts, r: &Parts, ro: &Roles, changed: &Changed) -> Vec<String> {
    let mut lost = Vec::new();
    let osst = sst_canon(ro.sst.as_ref().and_then(|p| pkg::node_of(o, p)).as_ref());
    let rsst = sst_canon(ro.sst.as_ref().and_then(|p| pkg::node_of(r, p)).as_ref());
    for (n, ob) in &o.list {
        let Some(rb) = r.get(n) else {
            if Some(n) != ro.calc_chain.as_ref() {
                lost.push(format!("the part {n} is missing"));
            }
            continue;
        };
        if rb == ob.as_slice() {
            continue;
        }
        if let Some(cells) = changed.get(n) {
            sheet_same(n, ob, rb, cells, (&osst, &rsst), &mut lost);
        } else if Some(n) == ro.sst.as_ref() {
            sst_same(n, ob, rb, &mut lost);
        } else if Some(n) == ro.core.as_ref() {
            core_same(ob, rb, &mut lost);
        } else if *n == ro.workbook {
            // Only `fullCalcOnLoad="1"` on `calcPr` may have been added.
            let norm = |b: &[u8]| -> Option<String> {
                let mut root = dom::parse(b).ok()?;
                for k in root.kids.iter_mut() {
                    if let dom::Kid::El(c) = k
                        && c.local == "calcPr"
                    {
                        c.attrs.retain(|a| a.local != "fullCalcOnLoad");
                    }
                }
                root.kids.retain(|k| !matches!(k, dom::Kid::El(c) if c.local == "calcPr" && c.attrs.is_empty()));
                Some(dom::canon(&root))
            };
            if norm(ob) != norm(rb) {
                lost.push(format!("the part {n} changed"));
            }
        } else if n == "[Content_Types].xml" || Some(n.as_str()) == Some(pkg::rels_name(&ro.workbook).as_str()) {
            if ro.calc_chain.is_none() {
                lost.push(format!("{n} changed"));
            }
        } else {
            lost.push(format!("the part {n} changed"));
        }
    }
    cap(lost)
}

fn rest(root: &Node) -> String {
    let mut s = String::new();
    for k in root.els() {
        if !matches!(k.local.as_str(), "sheetData" | "dimension") {
            s.push_str(&dom::canon(k));
        }
    }
    s
}

type RowAttrs = BTreeMap<u32, Vec<(String, String)>>;

fn cell_sigs(root: &Node, sst: &[String]) -> (BTreeMap<(u32, u32), String>, RowAttrs) {
    let mut cells = BTreeMap::new();
    let mut rows = BTreeMap::new();
    if let Some(sd) = root.child("sheetData") {
        for row in sd.els().filter(|n| n.local == "row") {
            let rn = row.attr("r").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            let mut at: Vec<_> =
                row.attrs.iter().filter(|a| !matches!(a.local.as_str(), "r" | "spans")).map(|a| (a.local.clone(), a.value.clone())).collect();
            at.sort();
            rows.insert(rn, at);
            for c in row.els().filter(|n| n.local == "c") {
                if let Some(k) = c.attr("r").and_then(parse_ref) {
                    cells.insert(k, cell_sig(c, sst));
                }
            }
        }
    }
    (cells, rows)
}

fn cell_sig(c: &Node, sst: &[String]) -> String {
    let t = c.attr("t").unwrap_or("n");
    let t = if t == "n" { "" } else { t };
    let mut s = format!("s={}|t={t}", c.attr("s").unwrap_or("0"));
    let mut others: Vec<String> =
        c.attrs.iter().filter(|a| !matches!(a.local.as_str(), "r" | "s" | "t")).map(|a| format!("{}={}", a.local, a.value)).collect();
    others.sort();
    s.push_str(&format!("|{}", others.join(",")));
    for k in c.els() {
        if k.local == "v" && t == "s" {
            let idx = k.text().trim().parse::<usize>().ok();
            s.push_str(&format!("|v:{}", idx.and_then(|i| sst.get(i)).map_or("?", String::as_str)));
        } else if k.local == "v" {
            s.push_str(&format!("|v:{}", k.text()));
        } else {
            s.push_str(&format!("|{}", dom::canon(k)));
        }
    }
    s
}

fn sheet_same(name: &str, o: &[u8], r: &[u8], changed: &[(u32, u32)], sst: (&[String], &[String]), lost: &mut Vec<String>) {
    let (Ok(on), Ok(rn)) = (dom::parse(o), dom::parse(r)) else {
        lost.push(format!("{name} is not readable XML after saving"));
        return;
    };
    if rest(&on) != rest(&rn) {
        lost.push(format!("{name}: something besides the cells changed"));
    }
    lost.extend(cell_diff(name, &on, &rn, changed, sst.0, sst.1));
}

fn cell_diff(name: &str, on: &Node, rn: &Node, changed: &[(u32, u32)], osst: &[String], rsst: &[String]) -> Vec<String> {
    let mut lost = Vec::new();
    let skip: BTreeSet<(u32, u32)> = changed.iter().copied().collect();
    let (oc, orows) = cell_sigs(on, osst);
    let (rc, rrows) = cell_sigs(rn, rsst);
    for (k, v) in &oc {
        if skip.contains(k) {
            continue;
        }
        match rc.get(k) {
            None => lost.push(format!("{name}: cell {} is missing", a1(k.0, k.1))),
            Some(x) if x != v => lost.push(format!("{name}: cell {} changed", a1(k.0, k.1))),
            _ => {}
        }
    }
    for k in rc.keys() {
        if !oc.contains_key(k) && !skip.contains(k) {
            lost.push(format!("{name}: cell {} appeared", a1(k.0, k.1)));
        }
    }
    for (r, at) in &orows {
        match rrows.get(r) {
            None => lost.push(format!("{name}: row {r} is missing")),
            Some(x) if x != at => lost.push(format!("{name}: row {r}'s properties changed")),
            _ => {}
        }
    }
    lost
}

fn sst_same(name: &str, o: &[u8], r: &[u8], lost: &mut Vec<String>) {
    let (Ok(on), Ok(rn)) = (dom::parse(o), dom::parse(r)) else {
        lost.push(format!("{name} is not readable XML after saving"));
        return;
    };
    let (a, b) = (sst_canon(Some(&on)), sst_canon(Some(&rn)));
    if b.len() < a.len() || a.iter().zip(b.iter()).any(|(x, y)| x != y) {
        lost.push(format!("{name}: strings of the original changed"));
    }
}

fn core_same(o: &[u8], r: &[u8], lost: &mut Vec<String>) {
    let (Ok(on), Ok(rn)) = (dom::parse(o), dom::parse(r)) else {
        lost.push("the document properties are not readable XML after saving".into());
        return;
    };
    let have: BTreeSet<String> = rn.els().map(dom::canon).collect();
    for k in on.els() {
        if matches!(k.local.as_str(), "modified" | "lastModifiedBy") {
            continue;
        }
        if !have.contains(&dom::canon(k)) {
            lost.push(format!("document property {} changed or is missing", k.local));
        }
    }
}

// ------------------------------------------------------------------ rebuilt packages

/// Signatures of the structure of a part: every element's path (with names and extension uris),
/// and which attributes appear at each path. Cell data and tables numbered by the writer are left out.
fn structure(root: &Node, out: &mut BTreeSet<String>) {
    fn walk(n: &Node, path: &str, out: &mut BTreeSet<String>) {
        let mut seg = n.qname();
        if let Some(v) = n.attr("uri") {
            seg.push_str(&format!("[uri={v}]"));
        }
        let here = format!("{path}/{seg}");
        out.insert(here.clone());
        for a in &n.attrs {
            // References between parts and numbers the writer assigns are not compared.
            if a.ns.ends_with("/relationships") || matches!(a.local.as_str(), "s" | "style" | "xfId" | "dxfId" | "sheetId" | "localSheetId") {
                continue;
            }
            out.insert(format!("{here}@{{{}}}{}", a.ns, a.local));
        }
        if matches!(
            n.local.as_str(),
            "sheetData" | "fonts" | "fills" | "borders" | "cellXfs" | "cellStyleXfs" | "cellStyles" | "dxfs" | "numFmts" | "sst"
        ) {
            return;
        }
        for k in n.els() {
            walk(k, &here, out);
        }
    }
    walk(root, "", out);
}

/// Parts of a rebuilt package against the original, by role; the rest by content type.
pub fn rebuilt(o: &Parts, r: &Parts, b: &Parts, ro: Option<&Roles>, rb: Option<&Roles>) -> Vec<String> {
    let _ = (b, rb);
    let mut lost = Vec::new();
    let Some(ro) = ro else { return vec!["the original package could not be read by role".into()] };
    let Some(rr) = pkg::roles(r) else { return vec!["the saved package could not be read by role".into()] };
    let mut pairs: Vec<(String, String)> = vec![(ro.workbook.clone(), rr.workbook.clone())];
    for (x, y) in [(&ro.styles, &rr.styles), (&ro.core, &rr.core), (&ro.app, &rr.app), (&ro.theme, &rr.theme)] {
        match (x, y) {
            (Some(x), Some(y)) => pairs.push((x.clone(), y.clone())),
            (Some(x), None) => lost.push(format!("the part {x} is missing")),
            _ => {}
        }
    }
    for (i, k) in pkg::pair_sheets(ro, &rr) {
        let (name, op) = &ro.sheets[i];
        let rp = &rr.sheets[k].1;
        pairs.push((op.clone(), rp.clone()));
        let pick = |p: &Parts, s: &str| -> Vec<String> { pkg::rels(p, s).into_iter().filter(|r| r.kind == "drawing").map(|r| r.target).collect() };
        let (od, rd) = (pick(o, op), pick(r, rp));
        if od.len() == 1 && rd.len() == 1 {
            pairs.push((od[0].clone(), rd[0].clone()));
        } else if od.len() > rd.len() {
            lost.push(format!("sheet '{name}': its drawing is missing"));
        }
    }
    for (op, rp) in pairs {
        let (Some(ob), Some(rb)) = (o.get(&op), r.get(&rp)) else {
            lost.push(format!("the part {op} is missing"));
            continue;
        };
        let (Ok(on), Ok(rn)) = (dom::parse(ob), dom::parse(rb)) else {
            lost.push(format!("{rp} is not readable XML"));
            continue;
        };
        let (mut a, mut c) = (BTreeSet::new(), BTreeSet::new());
        structure(&on, &mut a);
        structure(&rn, &mut c);
        let is_core = Some(&op) == ro.core.as_ref();
        for sig in a.difference(&c) {
            // The time of the save and its author are the save's own.
            if is_core && (sig.contains("modified") || sig.contains("lastModifiedBy")) {
                continue;
            }
            lost.push(format!("{op}: {}", short(sig)));
        }
        if is_core || Some(&op) == ro.app.as_ref() {
            let have: BTreeSet<String> = rn.els().map(dom::canon).collect();
            for k in on.els() {
                if matches!(k.local.as_str(), "modified" | "lastModifiedBy") && is_core {
                    continue;
                }
                if !have.contains(&dom::canon(k)) {
                    lost.push(format!("{op}: property {} changed", k.local));
                }
            }
        }
    }
    // Cell format flags the model cannot hold.
    if let (Some(os), Some(rs)) = (&ro.styles, &rr.styles)
        && let (Some(a), Some(b)) = (pkg::node_of(o, os), pkg::node_of(r, rs))
    {
        // Formats the original's cells use.
        let mut used: BTreeSet<usize> = BTreeSet::new();
        for (_, p) in &ro.sheets {
            if let Some(sn) = pkg::node_of(o, p)
                && let Some(sd) = sn.child("sheetData")
            {
                for c in sd.els().flat_map(|row| row.els()) {
                    if let Some(x) = c.attr("s").and_then(|s| s.parse::<usize>().ok()) {
                        used.insert(x);
                    }
                }
            }
        }
        let used_with = |n: &Node, flag: &str| {
            n.child("cellXfs").map_or(0, |x| x.els().enumerate().filter(|(i, xf)| used.contains(i) && xf.attr(flag) == Some("1")).count())
        };
        let any_with = |n: &Node, flag: &str| n.child("cellXfs").map_or(0, |x| x.els().filter(|xf| xf.attr(flag) == Some("1")).count());
        for flag in ["quotePrefix", "pivotButton"] {
            if used_with(&a, flag) > 0 && any_with(&b, flag) == 0 {
                lost.push(format!("{os}: the {flag} flag of cell formats is missing"));
            }
        }
    }
    // Shared strings: every string (with its readings) the original held.
    if let (Some(os), Some(rs)) = (&ro.sst, &rr.sst)
        && let (Some(a), Some(b)) = (pkg::node_of(o, os), pkg::node_of(r, rs))
    {
        let have: BTreeSet<String> = b.els().filter(|n| n.local == "si").map(si_meaning).collect();
        let mut n = 0;
        for si in a.els().filter(|n| n.local == "si") {
            if !have.contains(&si_meaning(si)) {
                n += 1;
            }
        }
        if n > 0 {
            lost.push(format!("{os}: {n} shared string(s) (with phonetic readings or formatting) were written differently"));
        }
    }
    // Other parts by content type.
    let (oc, rc) = (content_counts(o), content_counts(r));
    for (ct, n) in &oc {
        if ct.contains("calcChain") || ct.contains("sharedStrings") || ct.contains("relationships+xml") {
            continue;
        }
        let have = rc.get(ct).copied().unwrap_or(0);
        if have < *n && !role_covered(ct) {
            lost.push(format!("{} part(s) of type {ct} were not kept ({n} before, {have} now)", n - have));
        }
    }
    cap(lost)
}

/// What a shared string means: its text, its phonetic readings and whether it has formatted runs.
fn si_meaning(si: &Node) -> String {
    let mut s = String::new();
    let mut rich = false;
    for k in si.els() {
        match k.local.as_str() {
            "t" => s.push_str(&k.text()),
            "r" => {
                rich = true;
                for t in k.els().filter(|t| t.local == "t") {
                    s.push_str(&t.text());
                }
            }
            "rPh" => s.push_str(&format!(
                "|rPh {}-{} {}",
                k.attr("sb").unwrap_or(""),
                k.attr("eb").unwrap_or(""),
                k.els().map(|t| t.text()).collect::<String>()
            )),
            "phoneticPr" => s.push_str("|phoneticPr"),
            _ => {}
        }
    }
    if rich {
        s.push_str("|rich");
    }
    s
}

fn role_covered(ct: &str) -> bool {
    ct.contains("worksheet+xml") || ct.contains("sheet.main") || ct.contains("template.main") || ct.contains("styles+xml") || ct.contains("theme+xml")
}

fn short(sig: &str) -> String {
    let strip = |s: &str| -> String {
        // `{ns}local` → local, for reading.
        let mut out = String::new();
        let mut depth = 0;
        for ch in s.chars() {
            match ch {
                '{' => depth += 1,
                '}' => depth -= 1,
                c if depth == 0 => out.push(c),
                _ => {}
            }
        }
        out
    };
    let s = strip(sig);
    match s.rsplit_once('@') {
        Some((p, a)) => format!("attribute '{a}' on {} is missing", p.rsplit('/').next().unwrap_or(p)),
        None => format!("element {} is missing", s.trim_start_matches('/')),
    }
}

fn content_counts(p: &Parts) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    let Some(ct) = pkg::node_of(p, "[Content_Types].xml") else { return m };
    let mut defaults: BTreeMap<String, String> = BTreeMap::new();
    let mut overrides: BTreeMap<String, String> = BTreeMap::new();
    for n in ct.els() {
        match n.local.as_str() {
            "Default" => {
                defaults.insert(n.attr("Extension").unwrap_or("").to_ascii_lowercase(), n.attr("ContentType").unwrap_or("").to_string());
            }
            "Override" => {
                overrides
                    .insert(n.attr("PartName").unwrap_or("").trim_start_matches('/').to_string(), n.attr("ContentType").unwrap_or("").to_string());
            }
            _ => {}
        }
    }
    for name in p.names() {
        if name == "[Content_Types].xml" || name.ends_with(".rels") {
            continue;
        }
        let ty = overrides.get(name).cloned().or_else(|| name.rsplit_once('.').and_then(|(_, e)| defaults.get(&e.to_ascii_lowercase()).cloned()));
        if let Some(t) = ty {
            *m.entry(t).or_default() += 1;
        }
    }
    let _ = is_xml;
    m
}

// ------------------------------------------------------------------ reading back

/// The saved package must read as the workbook GridCraft means to write: every sheet's cells
/// (value and formula) equal those read from the writer's own package. With `exact_styles` (a
/// rebuilt package, whose styles are the writer's) the resolved styles must match too; a patched
/// package keeps the original's styles, so there the cells it did not touch must read, styles
/// included, as they do in the original.
pub fn read_back(saved: &Parts, f: &Parts, original: Option<(&Parts, &Changed, &Roles)>) -> Vec<String> {
    let read = |p: &Parts| -> Result<gridcraft_model::Workbook, String> {
        let bytes = pkg::zip(p).map_err(|e| e.to_string())?;
        crate::read_xlsx(&bytes).map(|(w, _)| w).map_err(|e| e.to_string())
    };
    let (a, b) = match (read(saved), read(f)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) => return vec![format!("the saved file cannot be read back: {e}")],
        (_, Err(e)) => return vec![format!("GridCraft's own output cannot be read back: {e}")],
    };
    let o = original.and_then(|(p, _, _)| read(p).ok());
    let changed_cells: BTreeSet<(String, u32, u32)> = match original {
        Some((_, ch, ro)) => ch
            .iter()
            .flat_map(|(part, cells)| {
                let name = ro.sheets.iter().find(|(_, p)| p == part).map(|(n, _)| n.clone()).unwrap_or_default();
                cells.iter().map(move |(r, c)| (name.clone(), *r, *c))
            })
            .collect(),
        None => BTreeSet::new(),
    };
    let mut lost = Vec::new();
    if a.sheets.len() != b.sheets.len() {
        return vec!["the saved file has a different number of sheets".into()];
    }
    // A formula's cached number written with fewer digits by another program is the same result.
    let vf = |c: &gridcraft_model::Cell| {
        let value = match (&c.value, c.formula.is_some()) {
            (gridcraft_core::Value::Number(n), true) => format!("Number({:.11e})", n),
            (v, _) => format!("{v:?}"),
        };
        (value, format!("{:?}", c.formula))
    };
    for (sa, sb) in a.sheets.iter().zip(b.sheets.iter()) {
        if sa.name != sb.name {
            lost.push(format!("sheet '{}' is named differently after saving", sb.name));
            continue;
        }
        let osheet = o.as_ref().and_then(|o| o.sheets.iter().find(|s| s.name == sa.name));
        let ca: BTreeMap<_, _> = sa.cells.iter().collect();
        let cb: BTreeMap<_, _> = sb.cells.iter().collect();
        for (k, cell_b) in &cb {
            let at = a1(k.row + 1, k.col + 1);
            match ca.get(k) {
                None => lost.push(format!("sheet '{}': cell {at} is missing after saving", sb.name)),
                Some(cell_a) => {
                    if vf(cell_a) != vf(cell_b) {
                        lost.push(format!("sheet '{}': cell {at} reads differently after saving", sb.name));
                    } else if original.is_none() {
                        if format!("{:?}", a.styles.get(cell_a.style)) != format!("{:?}", b.styles.get(cell_b.style)) {
                            lost.push(format!("sheet '{}': the format of cell {at} reads differently after saving", sb.name));
                        }
                    } else if !changed_cells.contains(&(sa.name.clone(), k.row + 1, k.col + 1))
                        && let (Some(os), Some(o)) = (osheet, o.as_ref())
                        && let Some(oc) = os.cells.get(*k)
                        && format!("{:?}", o.styles.get(oc.style)) != format!("{:?}", a.styles.get(cell_a.style))
                    {
                        lost.push(format!("sheet '{}': the format of cell {at} changed", sb.name));
                    }
                }
            }
        }
        for k in ca.keys() {
            if !cb.contains_key(k) {
                lost.push(format!("sheet '{}': cell {} appeared after saving", sb.name, a1(k.row + 1, k.col + 1)));
            }
        }
    }
    cap(lost)
}
