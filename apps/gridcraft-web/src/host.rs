//! Host modes: a page that runs GridCraft (as an iframe, or in its own document) opens workbooks
//! in it and stores what it saves instead of the browser downloading. The messages and the two
//! transports are `craft-web-host`'s (storytold/craft-libs), the same contract as the other Craft
//! apps' bridges, with the `gridcraft:` prefix. This module is GridCraft's part of it.
//!
//! - `?host=parent` (an `<iframe>`, such as a Nextcloud app) talks to the same-origin parent over
//!   `postMessage`; `data-host="page"` on the canvas (the page's own document, no iframe) uses
//!   DOM `CustomEvent`s on the canvas instead. `?host=parent` wins when both are present. With no
//!   parent, or a parent on another origin, there is no bridge: the normal app with downloads.
//! - `gridcraft:ready` once the app is listening; send a file now. GridCraft reads bytes, so it
//!   says `file: false` and a host sends `bytes`.
//! - `gridcraft:open` (from the host): `{ name, bytes }`. It opens like a workbook picked with
//!   File › Open or dropped on the window; a file over [`MAX_OPEN_BYTES`] is refused before it is
//!   copied.
//! - `gridcraft:save` (to the host): `{ name, saveAs, bytes, export }` for every file GridCraft
//!   would otherwise download. With `export: false`, the host stores the XLSX workbook; with
//!   `export: true`, it stores a separate file (such as a PDF) without replacing the workbook.
//!   `saveAs` remains `false`; it does not distinguish Save from Save As here.
//! - `gridcraft:warnings` (to the host): `{ name, warnings }` after a file the host sent with
//!   `gridcraft:open` was opened and the import could not keep everything (dropped phonetic
//!   readings, Excel extensions GridCraft does not model…). `warnings` is a list of English
//!   sentences. GridCraft shows no message box for them in host mode; its info bar still does.
//! - `gridcraft:addFont` (from the host): `{ name, bytes, bold?, italic?, index? }`. Adds a TrueType or
//!   OpenType face (not woff2) under `name`: either a font a workbook names (`ＭＳ Ｐゴシック`,
//!   read from the user's machine) or a family the substitution table draws one with
//!   (`BIZ UDPGothic`). The sheet is drawn again with it. A face supplied under the workbook's own
//!   name beats a substitute. `bold`/`italic` override what the font file says about itself; `index` picks a face of a
//!   font collection (`.ttc`), by default the one whose family name matches `name`.
//!   Answered with `gridcraft:fontAdded { name }` or `gridcraft:fontFailed { name, error }`.
//! - `gridcraft:setFontMap` (from the host): `{ rules }`, an array of `{ canon, patterns, to,
//!   class }` (`class`: gothic, mincho, rounded, display or mono) replacing the built-in table of
//!   which family stands in for a font name; patterns are prefixes, or substrings with a leading
//!   `*`, of names folded to NFKC, lower case, no spaces. `gridcraft:clearFonts` forgets every
//!   supplied face.
//! - `gridcraft:fontsNeeded` (to the host): `{ names, fonts }` whenever the open workbooks' fonts
//!   or the supplied faces change. `fonts` lists each font name the workbooks use as
//!   `{ name, substitute, class, provided }` (`substitute`: the table's family for it or null;
//!   `provided`: `"real"`, `"substitute"` or null); `names` is the ones with nothing provided
//!   yet. A host that holds only some fonts fetches just those.
//! - `gridcraft:requestSave` (from the host): `{}`. Saves the active workbook as Ctrl+S does (a
//!   cell being edited is entered first); the answer is `gridcraft:save` or `gridcraft:saveBlocked`.
//! - `gridcraft:saveBlocked` (to the host): `{ name, lost }` when a save was stopped because it
//!   would have lost or changed content of the opened file that the user did not edit (`lost` is
//!   a list of English sentences). No `gridcraft:save` follows: the host keeps the file it has.
//!   Saving over an opened `.xlsx` writes the original file's own parts and changes only what
//!   was edited, so this is rare; it is never replaced by a silently smaller file.
//! - `gridcraft:dirty` whenever unsaved changes appear or go away, `gridcraft:failed` when the
//!   app couldn't start.
//!
//! In both host modes the page starts with an empty workbook instead of a sample, saves and PDF
//! exports are handed to the page rather than downloaded, and `?author=` names the user for new
//! notes and comments.

use std::cell::RefCell;
use std::rc::Rc;

use craft_web_host::web::{FileData, Host, Message};
use craft_web_host::{Mode, Outgoing, file_name, message_type};
use gridcraft_ui_egui::{Inbox, Services, SheetApp};
use wasm_bindgen::JsValue;

use crate::host_save::{SaveMessage, sync_saved};
use crate::hostmode::open_name;

/// The app id in the host messages (`gridcraft:ready`).
const APP: &str = "gridcraft";

/// The largest workbook taken from the host page, refused before it is copied.
const MAX_OPEN_BYTES: u64 = 512 << 20;

/// The host messages that [`Bridge::listen_fonts`] hears: the fonts, and the request to save.
const FONT_MESSAGES: [&str; 4] = ["addFont", "setFontMap", "clearFonts", "requestSave"];

/// The bytes of a font from a message: an `ArrayBuffer` or a `Uint8Array`, refused before it is
/// copied when over the limit.
fn read_font_bytes(value: Option<JsValue>) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast as _;
    let value = value.ok_or("no bytes")?;
    let array = if let Some(buffer) = value.dyn_ref::<js_sys::ArrayBuffer>() {
        js_sys::Uint8Array::new(buffer)
    } else if let Some(array) = value.dyn_ref::<js_sys::Uint8Array>() {
        array.clone()
    } else {
        return Err("bytes must be an ArrayBuffer or a Uint8Array".into());
    };
    if array.length() as usize > gridcraft_ui_egui::font_supply::MAX_FONT_BYTES {
        return Err(format!("font is {} bytes, over the {} MiB limit", array.length(), gridcraft_ui_egui::font_supply::MAX_FONT_BYTES >> 20));
    }
    Ok(array.to_vec())
}

/// The longest user name taken from `?author=`.
const MAX_AUTHOR_CHARS: usize = 200;

#[derive(Clone)]
pub struct Bridge {
    host: Rc<Host>,
    save_target: Rc<SaveTarget>,
    /// Names of the files handed to the host since the last frame.
    saved: Rc<RefCell<Vec<String>>>,
    /// `gridcraft:requestSave` arrived; the next frame saves as Ctrl+S does.
    save_requested: Rc<std::cell::Cell<bool>>,
}

impl Bridge {
    /// The bridge for this page, or `None` when GridCraft isn't hosted: no `?host=parent` and no
    /// `data-host="page"` on the canvas, an unframed `?host=parent` page (it stays the normal app
    /// with downloads), or a parent on another origin.
    pub fn detect(canvas: &web_sys::HtmlCanvasElement) -> Option<Self> {
        let host = Host::connect(APP, canvas)?;
        let save_target = match host.mode() {
            Mode::Parent => {
                // Host::connect already admitted only a same-origin parent. Keep that origin
                // as the postMessage target so later navigation can't receive workbook bytes.
                let window = web_sys::window()?;
                let parent = window.parent().ok().flatten()?;
                let origin = window.location().origin().ok()?;
                SaveTarget::Parent { parent, origin }
            }
            Mode::Page => SaveTarget::Page(canvas.clone()),
        };
        Some(Self { host: Rc::new(host), save_target: Rc::new(save_target), saved: Rc::default(), save_requested: Rc::default() })
    }

    /// Send saved and exported files to the host instead of downloading them, and hear files
    /// from it.
    pub fn connect(&self, services: &mut Services, inbox: Inbox, ctx: egui::Context) {
        self.listen_fonts(ctx.clone());
        self.listen(inbox, ctx);
        let bridge = self.clone();
        services.download = Some(Box::new(move |name: &str, bytes: &[u8]| {
            if let Err(e) = bridge.post_save(name, bytes) {
                log::error!("couldn't hand {name} to the page: {e}");
            }
        }));
        let bridge = self.clone();
        services.open_warnings = Some(Box::new(move |name: &str, warnings: &[String]| {
            if !warnings.is_empty()
                && let Err(e) = bridge.post_warnings(name, warnings)
            {
                log::error!("couldn't tell the page what {name} lost: {e}");
            }
        }));
    }

    /// `?author=`: the host's name for the user signs new notes and comments.
    pub fn set_author(app: &mut SheetApp, author: &str) {
        let author: String = author.trim().chars().take(MAX_AUTHOR_CHARS).collect();
        if !author.is_empty() {
            app.session.prefs.user_name = author;
        }
    }

    pub fn post_ready(&self) {
        let _ = self.host.post_ready(env!("CARGO_PKG_VERSION"), false);
    }

    pub fn post_failed(&self, error: &str) {
        let _ = self.host.post_failed(error, None);
    }

    /// After each frame: a workbook handed to the host this frame counts as saved under the
    /// name it was saved as, and the host hears when unsaved changes appear or go away (the
    /// crate does not repeat a state it already reported).
    pub fn sync(&self, app: &mut SheetApp) {
        if self.save_requested.replace(false) {
            // As Ctrl+S: a cell being edited is entered first, then the workbook is handed over
            // with `gridcraft:save`, or `gridcraft:saveBlocked` says why it was not.
            app.run_or_alert("file.save", serde_json::json!({}));
        }
        let saved = std::mem::take(&mut *self.saved.borrow_mut());
        sync_saved(&saved, app);
        for block in app.session.take_save_blocks() {
            if let Err(e) = self.post_save_blocked(&block.name, &block.lost) {
                log::error!("couldn't tell the page that saving {} was stopped: {e}", block.name);
            }
        }
        // A cell being typed into counts as unsaved too: the host asks before closing, and a
        // save that enters it first still follows.
        self.host.post_dirty(app.editor.is_some() || app.session.documents().iter().any(|d| d.is_dirty()));
        if let Some(needs) = app.fonts_to_report()
            && let Err(e) = self.post_fonts_needed(&needs)
        {
            log::error!("couldn't tell the page which fonts the workbooks need: {e}");
        }
    }

    /// `gridcraft:fontsNeeded`: what the open workbooks need, and what the page already supplied.
    fn post_fonts_needed(&self, needs: &[gridcraft_ui_egui::font_supply::Need]) -> Result<(), String> {
        use gridcraft_ui_egui::font_supply::Source;
        let names = js_sys::Array::new();
        let fonts = js_sys::Array::new();
        for need in needs {
            if need.provided.is_none() {
                names.push(&JsValue::from_str(&need.name));
            }
            let item = js_sys::Object::new();
            let provided = match need.provided {
                Some(Source::Real) => JsValue::from_str("real"),
                Some(Source::Substitute) => JsValue::from_str("substitute"),
                None => JsValue::NULL,
            };
            let substitute = need.substitute.as_deref().map_or(JsValue::NULL, JsValue::from_str);
            for (key, value) in [
                ("name", JsValue::from_str(&need.name)),
                ("substitute", substitute),
                ("class", JsValue::from_str(need.class.as_str())),
                ("provided", provided),
            ] {
                js_sys::Reflect::set(&item, &JsValue::from_str(key), &value).map_err(|e| format!("{e:?}"))?;
            }
            fonts.push(&item);
        }
        self.save_target
            .send("fontsNeeded", &[("names", names.into()), ("fonts", fonts.into())])
            .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
    }

    /// Hear the host's fonts (`gridcraft:addFont`, `setFontMap`, `clearFonts`). `craft-web-host`
    /// only knows its own messages, so these have a listener of their own with the same checks:
    /// from the same-origin parent only, or as a DOM event on the canvas.
    fn listen_fonts(&self, ctx: egui::Context) {
        use wasm_bindgen::JsCast as _;
        use wasm_bindgen::closure::Closure;
        let bridge = self.clone();
        let handle = move |kind: &str, data: &JsValue| bridge.on_font_message(kind, data, &ctx);
        match &*self.save_target {
            SaveTarget::Parent { parent, origin } => {
                let (parent, origin) = (parent.clone(), origin.clone());
                let on_message = Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                    if event.origin() != origin || !event.source().is_some_and(|s| js_sys::Object::is(&s, &parent)) {
                        return;
                    }
                    let data = event.data();
                    let kind = js_sys::Reflect::get(&data, &JsValue::from_str("type")).ok().and_then(|t| t.as_string());
                    if let Some(kind) = kind.as_deref().and_then(|t| t.strip_prefix(&format!("{APP}:")))
                        && FONT_MESSAGES.contains(&kind)
                    {
                        handle(kind, &data);
                    }
                });
                if let Some(window) = web_sys::window()
                    && window.add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref()).is_ok()
                {
                    on_message.forget();
                }
            }
            SaveTarget::Page(canvas) => {
                for kind in FONT_MESSAGES {
                    let handle = handle.clone();
                    let on_event = Closure::<dyn Fn(web_sys::CustomEvent)>::new(move |event: web_sys::CustomEvent| handle(kind, &event.detail()));
                    if canvas.add_event_listener_with_callback(&format!("{APP}:{kind}"), on_event.as_ref().unchecked_ref()).is_ok() {
                        on_event.forget();
                    }
                }
            }
        }
    }

    fn on_font_message(&self, kind: &str, data: &JsValue, ctx: &egui::Context) {
        let field = |key: &str| js_sys::Reflect::get(data, &JsValue::from_str(key)).ok().filter(|v| !v.is_undefined() && !v.is_null());
        let result = match kind {
            "addFont" => {
                let name = field("name").and_then(|n| n.as_string()).unwrap_or_default();
                let result = read_font_bytes(field("bytes")).and_then(|bytes| {
                    gridcraft_ui_egui::font_supply::add_font(
                        &name,
                        bytes,
                        field("bold").and_then(|v| v.as_bool()),
                        field("italic").and_then(|v| v.as_bool()),
                        field("index").and_then(|v| v.as_f64()).map(|i| i as u32),
                    )
                });
                let reply = match &result {
                    Ok(()) => self.save_target.send("fontAdded", &[("name", name.as_str().into())]),
                    Err(e) => {
                        log::warn!("font from the host refused: {e}");
                        self.save_target.send("fontFailed", &[("name", name.as_str().into()), ("error", e.as_str().into())])
                    }
                };
                if let Err(e) = reply {
                    log::warn!("couldn't answer gridcraft:addFont: {e:?}");
                }
                result
            }
            "setFontMap" => field("rules")
                .ok_or_else(|| "setFontMap: no rules".to_string())
                .and_then(|rules| match rules.as_string() {
                    Some(json) => Ok(json),
                    None => js_sys::JSON::stringify(&rules).map(String::from).map_err(|e| format!("{e:?}")),
                })
                .and_then(|json| gridcraft_ui_egui::font_supply::set_table_json(&json))
                .map(|_| ()),
            "clearFonts" => {
                gridcraft_ui_egui::font_supply::clear_fonts();
                Ok(())
            }
            "requestSave" => {
                self.save_requested.set(true);
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(e) = result {
            log::warn!("gridcraft:{kind}: {e}");
        }
        ctx.request_repaint();
    }

    fn post_warnings(&self, name: &str, warnings: &[String]) -> Result<(), String> {
        let list = js_sys::Array::new();
        for w in warnings {
            list.push(&JsValue::from_str(w));
        }
        self.save_target
            .send("warnings", &[("name", name.into()), ("warnings", list.into())])
            .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
    }

    /// A save that was stopped because it would have lost content of the original file: `{ name,
    /// lost }`, `lost` being a list of English sentences. The page must keep the file it has.
    fn post_save_blocked(&self, name: &str, lost: &[String]) -> Result<(), String> {
        let list = js_sys::Array::new();
        for l in lost {
            list.push(&JsValue::from_str(l));
        }
        self.save_target
            .send("saveBlocked", &[("name", name.into()), ("lost", list.into())])
            .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
    }

    fn post_save(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let name = file_name(Some(path), "document");
        self.save_target.post(SaveMessage::new(&name, bytes)).map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))?;
        self.saved.borrow_mut().push(name);
        Ok(())
    }

    fn listen(&self, inbox: Inbox, ctx: egui::Context) {
        self.host.listen(move |message| {
            if let Message::Open { name, data } = message {
                deliver_open(&inbox, &ctx, &name, &data);
            }
        });
    }
}

/// A save-only adapter: the pinned host crate's `post_save` cannot add app-specific fields.
/// All other messages and transport detection still go through `Host`.
enum SaveTarget {
    Parent { parent: web_sys::Window, origin: String },
    Page(web_sys::HtmlCanvasElement),
}

impl SaveTarget {
    /// A message of this app (`gridcraft:<kind>`) with plain fields, nothing transferred.
    fn send(&self, kind: &str, fields: &[(&str, JsValue)]) -> Result<(), JsValue> {
        let kind = format!("{APP}:{kind}");
        let payload = js_sys::Object::new();
        for (key, value) in fields {
            js_sys::Reflect::set(&payload, &JsValue::from_str(key), value)?;
        }
        match self {
            Self::Parent { parent, origin } => {
                js_sys::Reflect::set(&payload, &JsValue::from_str("type"), &JsValue::from_str(&kind))?;
                parent.post_message(&payload, origin)
            }
            Self::Page(canvas) => {
                let init = web_sys::CustomEventInit::new();
                init.set_detail(&payload.into());
                let event = web_sys::CustomEvent::new_with_event_init_dict(&kind, &init)?;
                canvas.dispatch_event(&event).map(|_| ())
            }
        }
    }

    fn post(&self, save: SaveMessage<'_>) -> Result<(), JsValue> {
        let buffer = js_sys::Uint8Array::from(save.bytes).buffer();
        let kind = message_type(APP, Outgoing::Save.kind());
        let payload = js_sys::Object::new();
        let set = |key, value: JsValue| js_sys::Reflect::set(&payload, &JsValue::from_str(key), &value);
        set("name", save.name.into())?;
        set("bytes", buffer.clone().into())?;
        set("saveAs", JsValue::FALSE)?;
        set("export", JsValue::from_bool(save.export))?;
        match self {
            Self::Parent { parent, origin } => {
                set("type", kind.as_str().into())?;
                parent.post_message_with_transfer(&payload, origin, &js_sys::Array::of1(&buffer))
            }
            Self::Page(canvas) => {
                let init = web_sys::CustomEventInit::new();
                init.set_detail(&payload.into());
                let event = web_sys::CustomEvent::new_with_event_init_dict(&kind, &init)?;
                canvas.dispatch_event(&event).map(|_| ())
            }
        }
    }
}

/// The file an open message carries, pushed onto the inbox for the next frame, like a dropped
/// file. A host's file is untrusted input: an oversized one is refused before it is copied into
/// the app's memory (the data's own length, not the host's claim).
fn deliver_open(inbox: &Inbox, ctx: &egui::Context, name: &str, data: &FileData) {
    let FileData::Bytes(array) = data else {
        log::warn!("host file {name} came as a File; GridCraft reads bytes only; not opened");
        return;
    };
    if data.size() > MAX_OPEN_BYTES as f64 {
        log::warn!("host file is {} bytes, over the {} MiB host open limit; not opened", data.size(), MAX_OPEN_BYTES >> 20);
        return;
    }
    inbox.lock().unwrap_or_else(|e| e.into_inner()).push((open_name(name), array.to_vec()));
    ctx.request_repaint();
}
