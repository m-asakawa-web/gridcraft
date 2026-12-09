//! Package plumbing for the lossless save: all parts of a zip in order, and which part plays which
//! role (the workbook, each sheet, the shared strings…) found through the relationships.

use std::io::Read as _;

use super::dom::{self, Node};

#[derive(Clone, Default)]
pub struct Parts {
    pub list: Vec<(String, Vec<u8>)>,
}

impl Parts {
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.list.iter().find(|(n, _)| n == name).map(|(_, b)| b.as_slice())
    }
    pub fn set(&mut self, name: &str, bytes: Vec<u8>) {
        if let Some(p) = self.list.iter_mut().find(|(n, _)| n == name) {
            p.1 = bytes;
        } else {
            self.list.push((name.to_string(), bytes));
        }
    }
    pub fn remove(&mut self, name: &str) {
        self.list.retain(|(n, _)| n != name);
    }
    pub fn names(&self) -> Vec<&str> {
        self.list.iter().map(|(n, _)| n.as_str()).collect()
    }
}

/// Reads every part of a zip, in the zip's order. Bounded like the reader is.
pub fn unzip(bytes: &[u8]) -> Result<Parts, String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut list = Vec::new();
    let mut total: u64 = 0;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        let name = f.name().map_err(|e| e.to_string())?.trim_start_matches('/').to_string();
        let mut buf = Vec::new();
        let n = (&mut f).take(crate::package::MAX_PART + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        total += n as u64;
        if n as u64 > crate::package::MAX_PART || total > crate::package::MAX_TOTAL {
            return Err("the package is too large".into());
        }
        list.push((name, buf));
    }
    Ok(Parts { list })
}

pub fn zip(parts: &Parts) -> Result<Vec<u8>, crate::IoError> {
    let mut z = crate::package::ZipOut::new();
    for (n, b) in &parts.list {
        z.add(n, b)?;
    }
    z.finish()
}

#[derive(Clone, Debug, Default)]
pub struct Rel {
    pub id: String,
    pub kind: String,
    pub target: String,
}

pub fn rels_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((d, f)) => format!("{d}/_rels/{f}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// The relationships of `part`, targets resolved to part names (external ones left as written).
pub fn rels(parts: &Parts, part: &str) -> Vec<Rel> {
    let Some(b) = parts.get(&rels_name(part)) else { return vec![] };
    let Ok(root) = dom::parse(b) else { return vec![] };
    let dir = part.rsplit_once('/').map_or("", |(d, _)| d);
    root.els()
        .filter(|n| n.local == "Relationship")
        .map(|n| {
            let kind = n.attr("Type").unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
            let t = n.attr("Target").unwrap_or("");
            let target = if n.attr("TargetMode") == Some("External") { t.to_string() } else { crate::package::resolve(dir, t) };
            Rel { id: n.attr("Id").unwrap_or("").to_string(), kind, target }
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct Roles {
    pub workbook: String,
    /// Sheets in workbook order: name and part.
    pub sheets: Vec<(String, String)>,
    /// The `sheetId` of each sheet, in the same order.
    pub sheet_ids: Vec<String>,
    pub sst: Option<String>,
    pub styles: Option<String>,
    pub calc_chain: Option<String>,
    pub core: Option<String>,
    pub app: Option<String>,
    pub theme: Option<String>,
}

pub fn roles(parts: &Parts) -> Option<Roles> {
    let root_rels = rels(parts, "");
    let wb = root_rels.iter().find(|r| r.kind == "officeDocument")?.target.clone();
    let core = root_rels.iter().find(|r| r.kind == "core-properties").map(|r| r.target.clone());
    let app = root_rels.iter().find(|r| r.kind == "extended-properties").map(|r| r.target.clone());
    let wrels = rels(parts, &wb);
    let wbx = dom::parse(parts.get(&wb)?).ok()?;
    let mut sheets = Vec::new();
    let mut sheet_ids = Vec::new();
    for s in wbx.child("sheets")?.els().filter(|n| n.local == "sheet") {
        let id = s.attrs.iter().find(|a| a.local == "id" && a.ns.ends_with("/relationships"))?.value.clone();
        let t = wrels.iter().find(|r| r.id == id)?.target.clone();
        sheets.push((s.attr("name")?.to_string(), t));
        sheet_ids.push(s.attr("sheetId").unwrap_or("").to_string());
    }
    let by_kind = |k: &str| wrels.iter().find(|r| r.kind == k).map(|r| r.target.clone());
    Some(Roles {
        workbook: wb,
        sheets,
        sheet_ids,
        sst: by_kind("sharedStrings"),
        styles: by_kind("styles"),
        calc_chain: by_kind("calcChain"),
        core,
        app,
        theme: by_kind("theme"),
    })
}

/// The workbook relationships part also names parts; helper for text.
pub fn node_of(parts: &Parts, name: &str) -> Option<Node> {
    dom::parse(parts.get(name)?).ok()
}

/// Which sheet of `b` is which sheet of `a`: by `sheetId`, else by name.
pub fn pair_sheets(a: &Roles, b: &Roles) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (i, id) in a.sheet_ids.iter().enumerate() {
        let by_id = (!id.is_empty()).then(|| b.sheet_ids.iter().position(|x| x == id)).flatten();
        let j = by_id.or_else(|| b.sheets.iter().position(|(n, _)| *n == a.sheets[i].0));
        if let Some(j) = j {
            out.push((i, j));
        }
    }
    out
}
