//! Japanese faces the web build fetches for itself from the `fonts/` folder next to its
//! `index.html`, so a page that embeds GridCraft needs no font wiring of its own.
//!
//! A browser gives a web build no installed fonts, and the faces a Japanese workbook names
//! (ＭＳ Ｐゴシック, 游明朝…) are not free to ship. The substitution table
//! ([`gridcraft_engine::model::font_names`]) draws each with an openly licensed face (BIZ UD,
//! Noto, Zen Maru Gothic, Dela Gothic One; SIL OFL 1.1). Those faces are a few megabytes each, so
//! they are not built into the wasm: they sit in `fonts/` as separate files, and only the faces an
//! open workbook draws with are fetched, once each, when it is opened. Without a `fonts/` folder
//! nothing changes: the fetch fails quietly and the built-in fallback faces draw the text.
//!
//! A face the host page supplies itself (`gridcraft:addFont`) wins: a real font under the
//! workbook's own name is never replaced, and a substitute already supplied is not fetched again.
//!
//! The files end in `.ttf.txt`: they are TrueType fonts, named so that servers which hand out only
//! a fixed list of file types (as the one this fork is deployed behind does) serve them. The bytes
//! are read as they are, whatever type they are served as.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gridcraft_ui_egui::SheetApp;
use gridcraft_ui_egui::font_supply;

/// The folder the faces are fetched from, relative to the page.
pub const DIR: &str = "fonts/";
/// What every face file name ends in.
pub const EXT: &str = ".ttf.txt";

/// `(family, bold, file stem)`: the faces `fonts/` may hold, by the family name the substitution
/// table draws with.
pub const FACES: &[(&str, bool, &str)] = &[
    ("BIZ UDPGothic", false, "BIZUDPGothic-Regular"),
    ("BIZ UDPGothic", true, "BIZUDPGothic-Bold"),
    ("BIZ UDGothic", false, "BIZUDGothic-Regular"),
    ("BIZ UDGothic", true, "BIZUDGothic-Bold"),
    ("BIZ UDPMincho", false, "BIZUDPMincho-Regular"),
    ("BIZ UDPMincho", true, "BIZUDPMincho-Bold"),
    ("BIZ UDMincho", false, "BIZUDMincho-Regular"),
    ("BIZ UDMincho", true, "BIZUDMincho-Bold"),
    ("Noto Sans JP", false, "NotoSansJP-Regular"),
    ("Noto Sans JP", true, "NotoSansJP-Bold"),
    ("Noto Serif JP", false, "NotoSerifJP-Regular"),
    ("Noto Serif JP", true, "NotoSerifJP-Bold"),
    ("Zen Maru Gothic", false, "ZenMaruGothic-Regular"),
    ("Zen Maru Gothic", true, "ZenMaruGothic-Bold"),
    ("Dela Gothic One", false, "DelaGothicOne-Regular"),
];

/// The face file for `family` in `bold`, if `fonts/` holds one. A family with no bold file (Dela
/// Gothic One) has none: its bold is imitated from the regular face.
pub fn face_file(family: &str, bold: bool) -> Option<&'static str> {
    let table = font_supply::table();
    let canon = table.canon(family);
    FACES.iter().find(|(f, b, _)| *b == bold && table.canon(f) == canon).map(|(_, _, file)| *file)
}

/// Fetches the faces the open workbooks need, each at most once.
#[derive(Default)]
pub struct FontFetch {
    /// The workbooks' state and the registry generation last looked at.
    seen: Option<(u64, u64, u64)>,
    /// Files asked for (fetched, in flight or failed): never asked for again.
    requested: Rc<RefCell<HashSet<&'static str>>>,
}

impl FontFetch {
    /// Call every frame: looks again only when a workbook or the supplied faces changed.
    pub fn poll(&mut self, app: &SheetApp, ctx: &egui::Context) {
        let (uid, rev) = app.fonts_key();
        let key = (uid, rev, font_supply::generation());
        if self.seen == Some(key) {
            return;
        }
        self.seen = Some(key);
        let table = font_supply::table();
        for (name, bold) in app.used_font_faces() {
            let provided = font_supply::provision(&name);
            // The host supplied the real font, or a face of this weight: nothing to fetch.
            if provided.as_ref().is_some_and(|p| p.source == font_supply::Source::Real || p.faces.iter().any(|f| f.bold == bold)) {
                continue;
            }
            let Some(rule) = table.resolve(&name) else { continue };
            let Some(file) = face_file(&rule.to, bold) else { continue };
            if !self.requested.borrow_mut().insert(file) {
                continue;
            }
            let family = rule.to.clone();
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let url = format!("{DIR}{file}{EXT}");
                let result = fetch_bytes(&url).await.and_then(|bytes| font_supply::add_font(&family, bytes, Some(bold), Some(false), None));
                match result {
                    Ok(()) => ctx.request_repaint(),
                    Err(e) => log::warn!("font {url}: {e}"),
                }
            });
        }
    }
}

async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen_futures::JsFuture;
    let text = |e: wasm_bindgen::JsValue| e.as_string().unwrap_or_else(|| format!("{e:?}"));
    let window = web_sys::window().ok_or("no window")?;
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str(url)).await.map_err(text)?.dyn_into().map_err(text)?;
    if !response.ok() {
        return Err(format!("HTTP {}", response.status()));
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(text)?).await.map_err(text)?;
    let array = js_sys::Uint8Array::new(&buffer);
    if array.length() as usize > font_supply::MAX_FONT_BYTES {
        return Err(format!("{} bytes is over the limit", array.length()));
    }
    Ok(array.to_vec())
}
