//! A namespace-aware XML tree that keeps prefixes, namespace declarations and (for a parsed
//! part) each element's byte span, so a saved part can be compared with the original one and
//! pieces of the original can be put back. Unlike [`crate::xml::El`] nothing is dropped.

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use crate::xml::{esc, esc_attr};

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub prefix: String,
    pub local: String,
    pub ns: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kid {
    El(Node),
    Text(String),
    /// A comment or processing instruction, kept as written.
    Raw(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub prefix: String,
    pub local: String,
    pub ns: String,
    pub attrs: Vec<Attr>,
    /// `xmlns` / `xmlns:p` declarations on this element's start tag: (prefix, uri).
    pub decls: Vec<(String, String)>,
    pub kids: Vec<Kid>,
    /// Byte range of the element in the parsed text (start of `<` to just after its end tag).
    pub span: (usize, usize),
    /// Byte range of the element's start tag.
    pub open: (usize, usize),
}

impl Node {
    pub fn new(ns: &str, prefix: &str, local: &str) -> Node {
        Node { prefix: prefix.into(), local: local.into(), ns: ns.into(), ..Default::default() }
    }
    pub fn qname(&self) -> String {
        format!("{{{}}}{}", self.ns, self.local)
    }
    pub fn attr(&self, local: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.local == local && a.ns.is_empty()).map(|a| a.value.as_str())
    }
    pub fn set_attr(&mut self, local: &str, value: &str) {
        if let Some(a) = self.attrs.iter_mut().find(|a| a.local == local && a.ns.is_empty()) {
            a.value = value.into();
        } else {
            self.attrs.push(Attr { prefix: String::new(), local: local.into(), ns: String::new(), value: value.into() });
        }
    }
    pub fn els(&self) -> impl Iterator<Item = &Node> {
        self.kids.iter().filter_map(|k| if let Kid::El(n) = k { Some(n) } else { None })
    }
    pub fn child(&self, local: &str) -> Option<&Node> {
        self.els().find(|n| n.local == local)
    }
    pub fn text(&self) -> String {
        let mut s = String::new();
        for k in &self.kids {
            if let Kid::Text(t) = k {
                s.push_str(t);
            }
        }
        s
    }
    pub fn has_els(&self) -> bool {
        self.kids.iter().any(|k| matches!(k, Kid::El(_)))
    }
}

fn split(name: &str) -> (String, String) {
    let s = name.to_string();
    match s.split_once(':') {
        Some((p, l)) => (p.to_string(), l.to_string()),
        None => (String::new(), s),
    }
}

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => return None,
    })
}

fn lookup<'a>(scopes: &'a [Vec<(String, String)>], prefix: &str) -> Option<&'a str> {
    scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|(p, _)| p == prefix).map(|(_, u)| u.as_str())
}

fn start_node(e: &BytesStart<'_>, scopes: &mut Vec<Vec<(String, String)>>, open: (usize, usize)) -> Node {
    let (prefix, local) = split(e.name().as_ref());
    let mut decls = Vec::new();
    let mut raw: Vec<(String, String, String)> = Vec::new();
    for a in e.attributes().with_checks(false).flatten() {
        let key = a.key.as_ref().to_string();
        let v = match a.normalized_value(XmlVersion::Explicit1_0) {
            Ok(v) => v.into_owned(),
            Err(_) => a.value.to_string(),
        };
        if key == "xmlns" {
            decls.push((String::new(), v));
        } else if let Some(p) = key.strip_prefix("xmlns:") {
            decls.push((p.to_string(), v));
        } else {
            let (p, l) = split(&key);
            raw.push((p, l, v));
        }
    }
    scopes.push(decls.clone());
    let ns = lookup(scopes, &prefix).unwrap_or_default().to_string();
    let attrs = raw
        .into_iter()
        .map(|(p, l, v)| {
            let ns = if p.is_empty() {
                String::new()
            } else if p == "xml" {
                "http://www.w3.org/XML/1998/namespace".to_string()
            } else {
                lookup(scopes, &p).unwrap_or_default().to_string()
            };
            Attr { prefix: p, local: l, ns, value: v }
        })
        .collect();
    Node { prefix, local, ns, attrs, decls, kids: vec![], span: (0, 0), open }
}

/// Parses a part. Fails on text that isn't well-formed enough to have one root element.
pub fn parse(xml: &[u8]) -> Result<Node, String> {
    let data = crate::xml::to_utf8(xml);
    let data: &[u8] = data.as_ref();
    let mut reader = Reader::from_reader(data);
    {
        let cfg = reader.config_mut();
        cfg.check_end_names = true;
        cfg.allow_unmatched_ends = false;
        cfg.trim_text_start = false;
        cfg.trim_text_end = false;
    }
    let mut stack: Vec<Node> = Vec::new();
    let mut scopes: Vec<Vec<(String, String)>> = Vec::new();
    let mut root: Option<Node> = None;
    let mut buf = Vec::new();
    loop {
        let before = reader.buffer_position() as usize;
        let ev = reader.read_event_into(&mut buf).map_err(|e| e.to_string())?;
        let after = reader.buffer_position() as usize;
        match ev {
            Event::Start(e) => {
                let n = start_node(&e, &mut scopes, (before, after));
                stack.push(n);
            }
            Event::Empty(e) => {
                let mut n = start_node(&e, &mut scopes, (before, after));
                scopes.pop();
                n.span = (before, after);
                match stack.last_mut() {
                    Some(p) => p.kids.push(Kid::El(n)),
                    None => root = Some(n),
                }
            }
            Event::End(_) => {
                let mut n = stack.pop().ok_or("unbalanced end tag")?;
                scopes.pop();
                n.span = (n.open.0, after);
                match stack.last_mut() {
                    Some(p) => p.kids.push(Kid::El(n)),
                    None => root = Some(n),
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    push_text(top, &t.xml_content(XmlVersion::Explicit1_0));
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    push_text(top, t.as_ref());
                }
            }
            Event::GeneralRef(r) => {
                if let Some(top) = stack.last_mut() {
                    match r.resolve_char_ref() {
                        Ok(Some(c)) => push_text(top, &c.to_string()),
                        _ => {
                            let name = r.to_string();
                            match named_entity(&name) {
                                Some(c) => push_text(top, &c.to_string()),
                                None => push_text(top, &format!("&{name};")),
                            }
                        }
                    }
                }
            }
            Event::Comment(_) | Event::PI(_) => {
                if let Some(top) = stack.last_mut() {
                    let raw = String::from_utf8_lossy(&data[before..after]).into_owned();
                    top.kids.push(Kid::Raw(raw));
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if !stack.is_empty() {
        return Err("unclosed element".into());
    }
    root.ok_or_else(|| "no root element".into())
}

fn push_text(n: &mut Node, s: &str) {
    if let Some(Kid::Text(t)) = n.kids.last_mut() {
        t.push_str(s);
    } else {
        n.kids.push(Kid::Text(s.to_string()));
    }
}

/// Writes `n` as XML. `extra` declarations are added to the element's own (used when an element
/// is moved into another document and needs the prefixes it was written with).
pub fn write(n: &Node, extra: &[(String, String)], out: &mut String) {
    out.push('<');
    if !n.prefix.is_empty() {
        out.push_str(&n.prefix);
        out.push(':');
    }
    out.push_str(&n.local);
    for (p, u) in n.decls.iter().chain(extra.iter().filter(|(p, _)| !n.decls.iter().any(|(q, _)| q == p))) {
        if p.is_empty() {
            out.push_str(" xmlns=\"");
        } else {
            out.push_str(" xmlns:");
            out.push_str(p);
            out.push_str("=\"");
        }
        out.push_str(&esc_attr(u));
        out.push('"');
    }
    for a in &n.attrs {
        out.push(' ');
        if !a.prefix.is_empty() {
            out.push_str(&a.prefix);
            out.push(':');
        }
        out.push_str(&a.local);
        out.push_str("=\"");
        out.push_str(&esc_attr(&a.value));
        out.push('"');
    }
    if n.kids.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for k in &n.kids {
        match k {
            Kid::El(c) => write(c, &[], out),
            Kid::Text(t) => out.push_str(&esc(t)),
            Kid::Raw(r) => out.push_str(r),
        }
    }
    out.push_str("</");
    if !n.prefix.is_empty() {
        out.push_str(&n.prefix);
        out.push(':');
    }
    out.push_str(&n.local);
    out.push('>');
}

pub fn to_string(n: &Node) -> String {
    let mut s = String::new();
    write(n, &[], &mut s);
    s
}

/// A whole part as a document: declaration, then the element.
pub fn to_document(n: &Node) -> Vec<u8> {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    write(n, &[], &mut s);
    s.into_bytes()
}

/// A canonical text of the element: namespaces resolved, attributes sorted, declarations and
/// whitespace between elements dropped. Two parts with the same canonical text mean the same.
pub fn canon(n: &Node) -> String {
    let mut s = String::new();
    canon_into(n, &mut s);
    s
}

fn canon_into(n: &Node, out: &mut String) {
    out.push('<');
    out.push_str(&n.qname());
    let mut attrs: Vec<&Attr> = n.attrs.iter().collect();
    attrs.sort_by(|a, b| (&a.ns, &a.local).cmp(&(&b.ns, &b.local)));
    for a in attrs {
        out.push_str(&format!(" {{{}}}{}=\"{}\"", a.ns, a.local, esc_attr(&a.value)));
    }
    out.push('>');
    let structural = n.has_els();
    for k in &n.kids {
        match k {
            Kid::El(c) => canon_into(c, out),
            Kid::Text(t) => {
                if !(structural && t.trim().is_empty()) {
                    out.push_str(&esc(t));
                }
            }
            Kid::Raw(_) => {}
        }
    }
    out.push_str("</>");
}
