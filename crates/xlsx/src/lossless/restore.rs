//! The rebuild path: the package GridCraft wrote for the edited workbook, with what the original
//! held and the writer cannot say put back (attributes, elements, extension lists, the theme…).
//!
//! Tables the writer renumbers (fonts, fills, borders, cell formats…) and the cells themselves are
//! left as the writer made them; [`super::verify`] reports what that loses.

use super::Stamp;
use super::dom::{self, Attr, Kid, Node};
use super::pkg::{self, Parts, Roles};

/// Elements whose children are numbered by position and rebuilt by the writer.
const OPAQUE: &[&str] = &["fonts", "fills", "borders", "cellXfs", "cellStyleXfs", "cellStyles", "dxfs", "numFmts", "sheetData", "sst"];
/// Elements whose attribute values the original wins when the user did not change them.
const VALUE_RESTORE: &[&str] = &["calcPr", "workbookPr", "workbookView", "fileVersion"];

fn is_rel_ns(ns: &str) -> bool {
    ns.ends_with("/relationships")
}

fn has_rel_attr(n: &Node) -> bool {
    n.attrs.iter().any(|a| is_rel_ns(&a.ns)) || n.els().any(has_rel_attr)
}

fn key(n: &Node, nth: usize) -> String {
    let mut k = n.qname();
    if n.local == "sheet"
        && let Some(v) = n.attr("sheetId")
    {
        k.push_str(&format!("|sheetId={v}"));
        return k;
    }
    for a in ["name", "uri", "localSheetId", "Id", "id"] {
        if let Some(v) = n.attr(a) {
            k.push_str(&format!("|{a}={v}"));
            return k;
        }
    }
    k.push_str(&format!("#{nth}"));
    k
}

fn keys(n: &Node) -> Vec<(String, &Node)> {
    let mut counts: std::collections::HashMap<String, usize> = Default::default();
    n.els()
        .map(|c| {
            let q = c.qname();
            let nth = counts.entry(q).or_default();
            let k = key(c, *nth);
            *nth += 1;
            (k, c)
        })
        .collect()
}

type Scope = Vec<(String, String)>;

fn scope_get<'a>(scope: &'a Scope, p: &str) -> Option<&'a str> {
    scope.iter().rev().find(|(q, _)| q == p).map(|(_, u)| u.as_str())
}

fn ensure_decl(f: &mut Node, f_scope: &Scope, prefix: &str, uri: &str) {
    if scope_get(f_scope, prefix) != Some(uri) && !f.decls.iter().any(|(p, _)| p == prefix) {
        f.decls.push((prefix.to_string(), uri.to_string()));
    }
}

/// Puts into `f` what `o` has and `b` (the writer's version of `o`) lacks.
fn restore_node(o: &Node, b: Option<&Node>, f: &mut Node, o_scope: &Scope, f_scope: &Scope, text_too: bool) {
    let mut o_scope = o_scope.clone();
    o_scope.extend(o.decls.iter().cloned());
    let mut f_scope = f_scope.clone();
    f_scope.extend(f.decls.iter().cloned());
    // Attributes.
    for a in &o.attrs {
        let same = |x: &&Attr| x.local == a.local && x.ns == a.ns;
        let in_b = b.and_then(|b| b.attrs.iter().find(same));
        let in_f_idx = f.attrs.iter().position(|x| x.local == a.local && x.ns == a.ns);
        match in_f_idx {
            None if in_b.is_none() => {
                if !a.prefix.is_empty() {
                    ensure_decl(f, &f_scope, &a.prefix, &a.ns);
                    f_scope.push((a.prefix.clone(), a.ns.clone()));
                }
                f.attrs.push(a.clone());
            }
            Some(i) if VALUE_RESTORE.contains(&f.local.as_str()) && !is_rel_ns(&a.ns) => {
                if let Some(bv) = in_b
                    && bv.value == f.attrs[i].value
                {
                    f.attrs[i].value = a.value.clone();
                }
            }
            _ => {}
        }
    }
    // The root's namespace declarations: prefixes the original used (`mc:Ignorable` names some).
    for (p, u) in &o.decls {
        if !p.is_empty() && scope_get(&f_scope, p).is_none() && !f.decls.iter().any(|(q, _)| q == p) {
            f.decls.push((p.clone(), u.clone()));
            f_scope.push((p.clone(), u.clone()));
        }
    }
    if text_too
        && !o.has_els()
        && let Some(b) = b
        && !f.has_els()
        && f.text() == b.text()
        && o.text() != b.text()
    {
        f.kids = vec![Kid::Text(o.text())];
    }
    if OPAQUE.contains(&o.local.as_str()) {
        return;
    }
    // Children.
    let okeys = keys(o);
    let bkeys: std::collections::HashMap<String, &Node> = b.map(|b| keys(b).into_iter().collect()).unwrap_or_default();
    let fkeys: Vec<String> = keys(f).into_iter().map(|(k, _)| k).collect();
    let mut prev: Option<String> = None;
    for (k, oc) in okeys {
        let in_b = bkeys.get(&k).copied();
        let in_f = fkeys.contains(&k);
        match (in_b, in_f) {
            (_, true) => {
                // Recurse into the counterpart.
                let mut seen = 0usize;
                let target = {
                    let ks = keys(f);
                    ks.iter().position(|(kk, _)| *kk == k)
                };
                if let Some(pos) = target {
                    // Find the pos-th element child.
                    for kid in f.kids.iter_mut() {
                        if let Kid::El(fc) = kid {
                            if seen == pos {
                                restore_node(oc, in_b, fc, &o_scope, &f_scope, text_too);
                                break;
                            }
                            seen += 1;
                        }
                    }
                }
            }
            (None, false) => {
                if has_rel_attr(oc) {
                    prev = Some(k);
                    continue;
                }
                let mut add = oc.clone();
                for (p, u) in &o_scope {
                    if scope_get(&f_scope, p) != Some(u.as_str()) && !add.decls.iter().any(|(q, _)| q == p) {
                        add.decls.push((p.clone(), u.clone()));
                    }
                }
                insert_after(f, prev.as_deref(), add);
            }
            (Some(_), false) => {}
        }
        prev = Some(k);
    }
}

fn insert_after(f: &mut Node, prev: Option<&str>, add: Node) {
    let ks = keys(f);
    let at_el = prev.and_then(|p| ks.iter().position(|(k, _)| k == p));
    let mut seen = 0usize;
    let mut idx = f.kids.len();
    match at_el {
        Some(pos) => {
            for (i, kid) in f.kids.iter().enumerate() {
                if matches!(kid, Kid::El(_)) {
                    if seen == pos {
                        idx = i + 1;
                        break;
                    }
                    seen += 1;
                }
            }
        }
        None => {
            idx = f.kids.iter().position(|k| matches!(k, Kid::El(_))).unwrap_or(f.kids.len());
            // The first position, but an extension list stays last.
            if add.local == "extLst" {
                idx = f.kids.len();
            }
        }
    }
    f.kids.insert(idx, Kid::El(add));
}

fn restore_part(o: &[u8], b: &[u8], f: &[u8], text_too: bool) -> Option<Vec<u8>> {
    let (on, bn, mut fnode) = (dom::parse(o).ok()?, dom::parse(b).ok()?, dom::parse(f).ok()?);
    restore_node(&on, Some(&bn), &mut fnode, &Vec::new(), &Vec::new(), text_too);
    Some(dom::to_document(&fnode))
}

pub fn rebuild(o: &Parts, b: &Parts, f: &Parts, ro: Option<&Roles>, rb: Option<&Roles>, rf: Option<&Roles>, stamp: &Stamp) -> Parts {
    let mut r = f.clone();
    let (Some(ro), Some(rb), Some(rf)) = (ro, rb, rf) else { return r };
    let mut pairs: Vec<(String, String, String, bool)> = vec![(ro.workbook.clone(), rb.workbook.clone(), rf.workbook.clone(), false)];
    let mut add = |x: &Option<String>, y: &Option<String>, z: &Option<String>, text: bool| {
        if let (Some(x), Some(y), Some(z)) = (x, y, z) {
            pairs.push((x.clone(), y.clone(), z.clone(), text));
        }
    };
    add(&ro.styles, &rb.styles, &rf.styles, false);
    add(&ro.core, &rb.core, &rf.core, false);
    add(&ro.app, &rb.app, &rf.app, true);
    if let (Some(x), Some(y), Some(z)) = (&ro.theme, &rb.theme, &rf.theme) {
        // A theme the model did not change is the original's, byte for byte.
        if b.get(y) == f.get(z)
            && let Some(ob) = o.get(x)
        {
            r.set(z, ob.to_vec());
        } else {
            pairs.push((x.clone(), y.clone(), z.clone(), false));
        }
    }
    // Sheets by their ids, so a renamed one is still itself; the base package has the original's sheets.
    let to_base = pkg::pair_sheets(ro, rb);
    for (i, k) in pkg::pair_sheets(ro, rf) {
        let Some(&(_, j)) = to_base.iter().find(|(a, _)| *a == i) else { continue };
        pairs.push((ro.sheets[i].1.clone(), rb.sheets[j].1.clone(), rf.sheets[k].1.clone(), false));
        // The sheet's drawing, when each has exactly one.
        let pick = |p: &Parts, s: &str| -> Option<String> {
            let d: Vec<_> = pkg::rels(p, s).into_iter().filter(|r| r.kind == "drawing").collect();
            if d.len() == 1 { d.into_iter().next().map(|r| r.target) } else { None }
        };
        if let (Some(x), Some(y), Some(z)) = (pick(o, &ro.sheets[i].1), pick(b, &rb.sheets[j].1), pick(f, &rf.sheets[k].1)) {
            pairs.push((x, y, z, false));
        }
    }
    for (op, bp, fp, text) in pairs {
        if let (Some(ob), Some(bb), Some(fb)) = (o.get(&op), b.get(&bp), f.get(&fp))
            && let Some(out) = restore_part(ob, bb, fb, text)
        {
            r.set(&fp, out);
        }
    }
    graft_strings(o, f, &mut r, ro, rf);
    graft_format_flags(o, &mut r, ro, rf);
    graft_row_attrs(o, &mut r, ro, rf);
    if let Some(core) = &rf.core
        && let Some(bytes) = r.get(core)
    {
        let stamped = stamp_core(bytes, stamp);
        r.set(core, stamped);
    }
    r
}

const NS_DCTERMS: &str = "http://purl.org/dc/terms/";
const NS_CP: &str = "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
const NS_XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// Sets the modification time and the name of who saved, leaving every other property alone.
pub fn stamp_core(bytes: &[u8], stamp: &Stamp) -> Vec<u8> {
    let Ok(mut root) = dom::parse(bytes) else { return bytes.to_vec() };
    // Work on text so the rest of the part stays as it was.
    let text = String::from_utf8_lossy(crate::xml::to_utf8(bytes).as_ref()).into_owned();
    let mut ops: Vec<(usize, usize, String)> = Vec::new();
    let mut add = String::new();
    let mut set = |ns: &str, local: &str, value: &str, w3c: bool, root: &mut Node| {
        let found = root.els().find(|n| n.ns == ns && n.local == local).cloned();
        match found {
            Some(mut n) => {
                n.kids = vec![Kid::Text(value.to_string())];
                ops.push((n_span(root, ns, local).0, n_span(root, ns, local).1, dom::to_string(&n)));
            }
            None => {
                let (p, decl) = if ns == NS_DCTERMS { ("dcterms", NS_DCTERMS) } else { ("cp", NS_CP) };
                let mut n = Node::new(ns, p, local);
                n.decls.push((p.to_string(), decl.to_string()));
                if w3c {
                    n.decls.push(("xsi".into(), NS_XSI.into()));
                    n.attrs.push(Attr { prefix: "xsi".into(), local: "type".into(), ns: NS_XSI.into(), value: "dcterms:W3CDTF".into() });
                }
                n.kids = vec![Kid::Text(value.to_string())];
                add.push_str(&dom::to_string(&n));
            }
        }
    };
    if let Some(now) = &stamp.now {
        set(NS_DCTERMS, "modified", now, true, &mut root);
    }
    if !stamp.author.is_empty() {
        set(NS_CP, "lastModifiedBy", &stamp.author, false, &mut root);
    }
    let mut out = text.clone();
    if !add.is_empty() {
        let close = format!("</{}{}>", if root.prefix.is_empty() { String::new() } else { format!("{}:", root.prefix) }, root.local);
        if let Some(end) = root.span.1.checked_sub(close.len())
            && text.get(end..root.span.1) == Some(close.as_str())
            && root.span != root.open
        {
            ops.push((end, end, add));
        } else if root.span == root.open {
            // An empty properties element: expand it.
            let tag = text.get(root.open.0..root.open.1).unwrap_or_default().trim_end_matches("/>").trim_end().to_string();
            ops.push((root.span.0, root.span.1, format!("{tag}>{add}{close}")));
        }
    }
    ops.sort_by_key(|(s, e, _)| (*s, *e));
    for (s, e, t) in ops.into_iter().rev() {
        out.replace_range(s..e, &t);
    }
    out.into_bytes()
}

fn n_span(root: &Node, ns: &str, local: &str) -> (usize, usize) {
    root.els().find(|n| n.ns == ns && n.local == local).map_or((0, 0), |n| n.span)
}

/// The text of a shared string item without its readings and formatting.
fn flat(si: &Node) -> String {
    let mut s = String::new();
    for k in si.els() {
        match k.local.as_str() {
            "t" => s.push_str(&k.text()),
            "r" => {
                for t in k.els().filter(|t| t.local == "t") {
                    s.push_str(&t.text());
                }
            }
            _ => {}
        }
    }
    s
}

/// The writer flattens formatted strings and keeps one reading per text. The original's string
/// table is kept instead, and every string cell of the new sheets is pointed at the original's
/// item for it (the one at the same cell when it says the same text); strings that are new are
/// appended.
fn graft_strings(o: &Parts, f: &Parts, r: &mut Parts, ro: &Roles, rf: &Roles) {
    let (Some(osp), Some(fsp)) = (&ro.sst, &rf.sst) else { return };
    let (Some(obytes), Some(on), Some(fn_)) = (o.get(osp), pkg::node_of(o, osp), pkg::node_of(f, fsp)) else { return };
    if !on.prefix.is_empty() || on.span == on.open {
        return;
    }
    let osi: Vec<&Node> = on.els().filter(|n| n.local == "si").collect();
    let fsi: Vec<&Node> = fn_.els().filter(|n| n.local == "si").collect();
    let oflat: Vec<String> = osi.iter().map(|n| flat(n)).collect();
    let mut by_text: std::collections::HashMap<&str, Vec<usize>> = Default::default();
    for (i, t) in oflat.iter().enumerate() {
        by_text.entry(t.as_str()).or_default().push(i);
    }
    let mut appended: Vec<String> = Vec::new();
    let mut appended_at: std::collections::HashMap<String, usize> = Default::default();
    let mut refs = 0usize;
    let pairs = pkg::pair_sheets(ro, rf);
    for (i, k) in &pairs {
        let (Some(op), fp) = (o.get(&ro.sheets[*i].1), &rf.sheets[*k].1) else { continue };
        let Some(fb) = r.get(fp).map(<[u8]>::to_vec) else { continue };
        let (Ok(on_sheet), Ok(mut fs)) = (dom::parse(op), dom::parse(&fb)) else { continue };
        // The original's string index at each cell.
        let mut at: std::collections::HashMap<String, usize> = Default::default();
        if let Some(sd) = on_sheet.child("sheetData") {
            for c in sd.els().flat_map(|row| row.els()).filter(|c| c.attr("t") == Some("s")) {
                if let (Some(rf_), Some(v)) = (c.attr("r"), c.child("v").and_then(|v| v.text().trim().parse::<usize>().ok())) {
                    at.insert(rf_.to_string(), v);
                }
            }
        }
        let mut touched = false;
        if let Some(sd) = fs.kids.iter_mut().find_map(|k| if let Kid::El(n) = k { (n.local == "sheetData").then_some(n) } else { None }) {
            for row in sd.kids.iter_mut().filter_map(|k| if let Kid::El(n) = k { Some(n) } else { None }) {
                for c in row.kids.iter_mut().filter_map(|k| if let Kid::El(n) = k { Some(n) } else { None }) {
                    if c.attr("t") != Some("s") {
                        continue;
                    }
                    let Some(idx) = c.kids.iter().find_map(|k| {
                        if let Kid::El(v) = k { (v.local == "v").then(|| v.text().trim().parse::<usize>().ok()).flatten() } else { None }
                    }) else {
                        continue;
                    };
                    let Some(fnode) = fsi.get(idx) else { continue };
                    let text = flat(fnode);
                    let here = c.attr("r").and_then(|rr| at.get(rr)).copied().filter(|&oi| oflat.get(oi).is_some_and(|t| *t == text));
                    let new_idx = here.or_else(|| by_text.get(text.as_str()).and_then(|v| v.first().copied())).unwrap_or_else(|| {
                        let key = dom::to_string(fnode);
                        let n = osi.len() + appended.len();
                        *appended_at.entry(key.clone()).or_insert_with(|| {
                            appended.push(key);
                            n
                        })
                    });
                    for kid in c.kids.iter_mut() {
                        if let Kid::El(v) = kid
                            && v.local == "v"
                        {
                            v.kids = vec![Kid::Text(new_idx.to_string())];
                        }
                    }
                    refs += 1;
                    touched = true;
                }
            }
        }
        if touched {
            r.set(fp, dom::to_document(&fs));
        }
    }
    // The table: the original's text with the new items appended and the counts brought up.
    let mut text = String::from_utf8_lossy(crate::xml::to_utf8(obytes).as_ref()).into_owned();
    let close = "</sst>";
    let Some(end) = on.span.1.checked_sub(close.len()) else { return };
    if text.get(end..on.span.1) != Some(close) {
        return;
    }
    text.insert_str(end, &appended.concat());
    let tag = text.get(on.open.0..on.open.1).unwrap_or_default().to_string();
    let set = |tag: String, name: &str, value: usize| -> String {
        let pat = format!(" {name}=\"");
        match tag.find(&pat) {
            Some(i) => {
                let rest = &tag[i + pat.len()..];
                match rest.find('"') {
                    Some(j) => format!("{}{pat}{value}\"{}", &tag[..i], &rest[j + 1..]),
                    None => tag,
                }
            }
            None => tag,
        }
    };
    let new_tag = set(set(tag, "count", refs), "uniqueCount", osi.len() + appended.len());
    text.replace_range(on.open.0..on.open.1, &new_tag);
    r.set(fsp, text.into_bytes());
}

/// Cell format flags the model has no place for (`quotePrefix`, `pivotButton`): the cells that had
/// them are given a copy of their format with the flag.
fn graft_format_flags(o: &Parts, r: &mut Parts, ro: &Roles, rf: &Roles) {
    const FLAGS: &[&str] = &["quotePrefix", "pivotButton"];
    let (Some(osp), Some(fsp)) = (&ro.styles, &rf.styles) else { return };
    let (Some(ostyles), Some(mut fstyles)) = (pkg::node_of(o, osp), r.get(fsp).and_then(|b| dom::parse(b).ok())) else { return };
    // The original's formats that carry a flag: index → flags.
    let flagged: std::collections::HashMap<usize, Vec<(String, String)>> = ostyles
        .child("cellXfs")
        .map(|x| {
            x.els()
                .enumerate()
                .filter_map(|(i, xf)| {
                    let fl: Vec<_> = xf
                        .attrs
                        .iter()
                        .filter(|a| a.ns.is_empty() && FLAGS.contains(&a.local.as_str()) && a.value == "1")
                        .map(|a| (a.local.clone(), a.value.clone()))
                        .collect();
                    (!fl.is_empty()).then_some((i, fl))
                })
                .collect()
        })
        .unwrap_or_default();
    if flagged.is_empty() {
        return;
    }
    let mut new_xfs: Vec<Node> = Vec::new();
    let base = fstyles.child("cellXfs").map_or(0, |x| x.els().count());
    let mut made: std::collections::HashMap<(usize, Vec<(String, String)>), usize> = Default::default();
    for (i, k) in pkg::pair_sheets(ro, rf) {
        let (Some(ob), fp) = (o.get(&ro.sheets[i].1), &rf.sheets[k].1) else { continue };
        let Some(fb) = r.get(fp).map(<[u8]>::to_vec) else { continue };
        let (Ok(osheet), Ok(mut fsheet)) = (dom::parse(ob), dom::parse(&fb)) else { continue };
        let mut at: std::collections::HashMap<String, usize> = Default::default();
        if let Some(sd) = osheet.child("sheetData") {
            for c in sd.els().flat_map(|row| row.els()) {
                if let (Some(rr), Some(s)) = (c.attr("r"), c.attr("s").and_then(|s| s.parse::<usize>().ok()))
                    && flagged.contains_key(&s)
                {
                    at.insert(rr.to_string(), s);
                }
            }
        }
        let mut touched = false;
        if let Some(sd) = fsheet.kids.iter_mut().find_map(|k| if let Kid::El(n) = k { (n.local == "sheetData").then_some(n) } else { None }) {
            for row in sd.kids.iter_mut().filter_map(|k| if let Kid::El(n) = k { Some(n) } else { None }) {
                for c in row.kids.iter_mut().filter_map(|k| if let Kid::El(n) = k { Some(n) } else { None }) {
                    let Some(os) = c.attr("r").and_then(|rr| at.get(rr)).copied() else { continue };
                    let fs = c.attr("s").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
                    let flags = flagged[&os].clone();
                    let idx = *made.entry((fs, flags.clone())).or_insert_with(|| {
                        let mut xf = fstyles.child("cellXfs").and_then(|x| x.els().nth(fs)).cloned().unwrap_or_default();
                        for (k, v) in &flags {
                            xf.set_attr(k, v);
                        }
                        new_xfs.push(xf);
                        base + new_xfs.len() - 1
                    });
                    c.set_attr("s", &idx.to_string());
                    touched = true;
                }
            }
        }
        if touched {
            r.set(fp, dom::to_document(&fsheet));
        }
    }
    if new_xfs.is_empty() {
        return;
    }
    if let Some(x) = fstyles.kids.iter_mut().find_map(|k| if let Kid::El(n) = k { (n.local == "cellXfs").then_some(n) } else { None }) {
        for xf in new_xfs {
            x.kids.push(Kid::El(xf));
        }
        let n = x.els().count();
        x.set_attr("count", &n.to_string());
    }
    r.set(fsp, dom::to_document(&fstyles));
}

/// Row attributes the writer has no place for (`thickTop`, `thickBot`, `x14ac:dyDescent`…):
/// each row gets back what the original's row of the same number had and it lacks.
fn graft_row_attrs(o: &Parts, r: &mut Parts, ro: &Roles, rf: &Roles) {
    for (i, k) in pkg::pair_sheets(ro, rf) {
        let (Some(ob), fp) = (o.get(&ro.sheets[i].1), &rf.sheets[k].1) else { continue };
        let Some(fb) = r.get(fp).map(<[u8]>::to_vec) else { continue };
        let (Ok(osheet), Ok(mut fsheet)) = (dom::parse(ob), dom::parse(&fb)) else { continue };
        let mut orows: std::collections::HashMap<String, Vec<Attr>> = Default::default();
        if let Some(sd) = osheet.child("sheetData") {
            for row in sd.els().filter(|n| n.local == "row") {
                let extra: Vec<Attr> =
                    row.attrs.iter().filter(|a| !matches!(a.local.as_str(), "r" | "spans" | "s" | "customFormat")).cloned().collect();
                if let (Some(n), false) = (row.attr("r"), extra.is_empty()) {
                    orows.insert(n.to_string(), extra);
                }
            }
        }
        let o_decls: Vec<(String, String)> = osheet.decls.clone();
        let mut touched = false;
        if let Some(sd) = fsheet.kids.iter_mut().find_map(|k| if let Kid::El(n) = k { (n.local == "sheetData").then_some(n) } else { None }) {
            for row in sd.kids.iter_mut().filter_map(|k| if let Kid::El(n) = k { Some(n) } else { None }) {
                let Some(extra) = row.attr("r").and_then(|n| orows.get(n)) else { continue };
                for a in extra {
                    if row.attrs.iter().any(|x| x.local == a.local && x.ns == a.ns) {
                        continue;
                    }
                    if !a.prefix.is_empty()
                        && let Some((_, u)) = o_decls.iter().find(|(p, _)| *p == a.prefix)
                        && !row.decls.iter().any(|(p, _)| *p == a.prefix)
                    {
                        row.decls.push((a.prefix.clone(), u.clone()));
                    }
                    row.attrs.push(a.clone());
                    touched = true;
                }
            }
        }
        if touched {
            r.set(fp, dom::to_document(&fsheet));
        }
    }
}
