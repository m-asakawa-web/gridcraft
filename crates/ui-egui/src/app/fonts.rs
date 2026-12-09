use super::{SheetApp, theme};
use crate::fonts;

impl SheetApp {
    /// Test-harness setup: mark a deterministic font set (see
    /// [`theme::pinned_font_definitions`]) as already installed, so the first `logic` pass neither
    /// starts the host font scan nor replaces the harness's pinned set. Production uses
    /// [`Self::setup_context`] instead.
    #[doc(hidden)]
    pub fn use_prepared_fonts(&mut self) {
        self.prepared_fonts = true;
        self.fonts_ready = true;
        self.fonts_set = true;
        self.fonts_rebind = false;
        self.fonts_han = Some(theme::HanOrder::of(self.ui.language));
        self.fonts_bound = self.used_fonts();
        self.fonts_ea = self.used_ea_fonts();
        self.fonts_gen = crate::font_supply::generation();
        self.fonts_seen = self.fonts_key();
    }

    /// The font names the open workbooks use: every style's font plus the theme's heading/body
    /// fonts. These are the families [`fonts`] binds an installed file for. Every workbook's, as
    /// each may be showing in a window of its own.
    pub fn used_fonts(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for d in self.session.documents() {
            names.extend(d.wb.styles.iter().map(|(_, s)| s.font.name.clone()));
            names.push(d.wb.theme.major_font.clone());
            names.push(d.wb.theme.minor_font.clone());
            // Text boxes and shapes name their own typefaces.
            names.extend(d.wb.sheets.iter().flat_map(|sh| sh.shapes.iter().filter_map(|s| s.format.font.clone())));
        }
        names
    }

    /// The East Asian typefaces of the open workbooks' themes, body font first: what Excel draws
    /// Japanese text with in a cell whose own font has no such glyphs. The theme's `<a:ea>` when it
    /// names one, else its Japanese script entry (`<a:font script="Jpan">`, where Excel keeps ＭＳ Ｐ
    /// ゴシック or 游ゴシック).
    pub fn used_ea_fonts(&self) -> Vec<String> {
        fn jpan(scripts: &[(String, String)]) -> Option<&String> {
            scripts.iter().find(|(script, _)| script == "Jpan").map(|(_, face)| face)
        }
        let mut names: Vec<String> = Vec::new();
        for d in self.session.documents() {
            let t = &d.wb.theme;
            for name in [
                Some(&t.minor_font_ea).filter(|n| !n.is_empty()),
                jpan(&t.minor_font_scripts),
                Some(&t.major_font_ea).filter(|n| !n.is_empty()),
                jpan(&t.major_font_scripts),
            ]
            .into_iter()
            .flatten()
            {
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        names
    }

    /// What the open workbooks need from the host, if it changed since it was last asked: every
    /// font name they use (and the theme's East Asian ones), each with the family the substitution
    /// table draws it with and what the host has supplied for it. `None` while nothing changed, so
    /// the web app can call this every frame and post a message only on a change.
    pub fn fonts_to_report(&mut self) -> Option<Vec<crate::font_supply::Need>> {
        let (uid, rev) = self.fonts_key();
        let key = (uid, rev, crate::font_supply::generation());
        if self.fonts_reported == Some(key) {
            return None;
        }
        self.fonts_reported = Some(key);
        let mut names = self.used_fonts();
        names.extend(self.used_ea_fonts());
        Some(crate::font_supply::needs(&names))
    }

    /// Every face the open workbooks draw with: each font name used by a style, with whether
    /// it is used bold, plus the theme fonts and the theme's East Asian ones (regular, and bold
    /// as well when any style is bold: Japanese text in a bold cell falls back to them). For a
    /// host that fetches only the faces a workbook needs.
    pub fn used_font_faces(&self) -> Vec<(String, bool)> {
        let mut faces: Vec<(String, bool)> = Vec::new();
        let mut push = |name: &str, bold: bool| {
            if !name.trim().is_empty() && !faces.iter().any(|(n, b)| n == name && *b == bold) {
                faces.push((name.to_string(), bold));
            }
        };
        let mut any_bold = false;
        for d in self.session.documents() {
            for (_, s) in d.wb.styles.iter() {
                push(&s.font.name, s.font.bold || gridcraft_engine::model::font_names::draws_bold(&s.font.name));
                any_bold |= s.font.bold;
            }
            push(&d.wb.theme.major_font, false);
            push(&d.wb.theme.minor_font, false);
            for sh in &d.wb.sheets {
                for name in sh.shapes.iter().filter_map(|s| s.format.font.as_deref()) {
                    push(name, false);
                }
            }
        }
        for name in self.used_ea_fonts() {
            push(&name, false);
            if any_bold {
                push(&name, true);
            }
        }
        faces
    }

    /// The open workbooks' (uid, revision), folded: [`Self::used_fonts`] changes only with it.
    pub fn fonts_key(&self) -> (u64, u64) {
        self.session
            .documents()
            .iter()
            .fold((0u64, 0u64), |(uid, rev), d| (uid.wrapping_mul(31).wrapping_add(d.uid), rev.wrapping_mul(31).wrapping_add(d.revision)))
    }

    /// Installs the text-width closure once, on the first frame.
    pub(super) fn ensure_text_width(&mut self, ctx: &egui::Context) {
        if self.session.text_width.is_some() {
            return;
        }
        let ctx = ctx.clone();
        self.session.text_width = Some(std::sync::Arc::new(move |text, font, exact| theme::cell_text_width(&ctx, text, font, exact)));
    }

    /// Applies the font gates: a language Han-order change, startup/prepared fonts and workbook
    /// font binding. Every branch keeps its one-frame paint gate.
    pub(super) fn apply_font_state(&mut self, ctx: &egui::Context) {
        // A pending synthetic step owns the next real `ui` pass: `ui` returns at the font gate
        // before it handles input, so a font change requested now would consume the step without
        // applying it. Delay the change one frame; the hidden-paint request keeps it coming.
        let defer_font_change = self.synthetic_pending || !self.synthetic.is_empty();
        if !defer_font_change && self.fonts_han.is_some_and(|han| han != theme::HanOrder::of(self.ui.language)) {
            self.fonts_ready = false;
            self.fonts_set = false;
        }
        if !self.fonts_ready {
            self.start_font_setup(ctx);
        } else if self.fonts_rebind {
            // A font-set change made last frame is active now.
            self.fonts_rebind = false;
            self.chart_cache.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        } else if !defer_font_change && !self.prepared_fonts && fonts::scan_done() {
            self.rebind_workbook_fonts(ctx);
        }
    }

    /// Applies the pending font set. New fonts apply from the next frame on: paint nothing until
    /// then. Startup always proceeds: without it a queued step would be re-offered forever.
    fn start_font_setup(&mut self, ctx: &egui::Context) {
        if self.fonts_set {
            self.fonts_ready = true;
            // The new set is active now: chart text was measured with the old one.
            self.chart_cache.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
            return;
        }
        if self.prepared_fonts {
            craft_ui::fonts::load(ctx, theme::pinned_font_definitions());
            theme::apply(ctx, self.ui.dark);
        } else {
            SheetApp::setup_context_for_language(ctx, self.ui.dark, self.ui.language);
        }
        self.fonts_set = true;
        // The rebuilt set has no workbook fonts yet: bind them again once it is active.
        self.fonts_bound.clear();
        self.fonts_ea.clear();
        self.fonts_supplied = false;
        self.fonts_gen = crate::font_supply::generation();
        self.fonts_seen = (0, 0);
        self.fonts_han = Some(theme::HanOrder::of(self.ui.language));
        ctx.request_repaint();
    }

    /// Binds the workbook's installed fonts once the background scan has finished. Adding fonts
    /// re-applies the font set, which egui activates at the next pass, so skip this frame's paint
    /// (same one-frame cost as startup). Only when an open workbook changed.
    fn rebind_workbook_fonts(&mut self, ctx: &egui::Context) {
        let seen = self.fonts_key();
        let generation = crate::font_supply::generation();
        if seen == self.fonts_seen && generation == self.fonts_gen {
            return;
        }
        let used = self.used_fonts();
        let ea = self.used_ea_fonts();
        self.fonts_seen = seen;
        if used == self.fonts_bound && ea == self.fonts_ea && generation == self.fonts_gen {
            return;
        }
        // A browser has no installed fonts to bind: without a supplied face the set stays as built.
        let supplied = crate::font_supply::provides_any(&used) || crate::font_supply::provides_any(&ea);
        if cfg!(target_arch = "wasm32") && !supplied && !self.fonts_supplied {
            self.fonts_bound = used;
            self.fonts_ea = ea;
            self.fonts_gen = generation;
            return;
        }
        self.fonts_supplied = supplied;
        craft_ui::fonts::load(ctx, theme::font_definitions_with_ea(self.ui.language, &used, &ea));
        self.fonts_bound = used;
        self.fonts_ea = ea;
        self.fonts_gen = generation;
        self.fonts_rebind = true;
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridcraft_engine::Session;

    fn app_using(font: &str) -> SheetApp {
        let mut session = Session::new();
        session.new_workbook();
        session.execute("home.fontName", serde_json::json!({"range": "A1:B2", "name": font})).expect("set the font");
        let mut app = SheetApp::new(session, crate::Services::default());
        app.use_prepared_fonts();
        app
    }

    #[test]
    /// The host is told once which fonts the workbooks use, again only when they or the supplied faces change.
    fn fonts_are_reported_when_they_change() {
        let _g = crate::font_supply::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::font_supply::clear_fonts();
        crate::font_supply::reset_table();
        let mut app = app_using("ＭＳ Ｐゴシック");
        let first = app.fonts_to_report().expect("the first report");
        let ms = first.iter().find(|n| n.name == "ＭＳ Ｐゴシック").expect("the cell font is listed");
        assert_eq!(ms.substitute.as_deref(), Some("BIZ UDPGothic"));
        assert_eq!(ms.provided, None);
        assert!(first.iter().any(|n| n.name == "Calibri" && n.substitute.is_none()), "the other fonts of the book are listed too");
        assert!(app.fonts_to_report().is_none(), "nothing changed");
        crate::font_supply::add_font("BIZ UDPGothic", epaint_default_fonts::UBUNTU_LIGHT.to_vec(), None, None, None).unwrap();
        let second = app.fonts_to_report().expect("a supplied face changes the report");
        assert_eq!(second.iter().find(|n| n.name == "ＭＳ Ｐゴシック").map(|n| n.provided), Some(Some(crate::font_supply::Source::Substitute)));
        assert!(app.fonts_to_report().is_none());
        crate::font_supply::clear_fonts();
    }

    #[test]
    /// A face supplied later is bound into the font set at the next frame, and a name nobody supplied is left alone.
    fn a_supplied_face_rebinds_the_open_workbooks_fonts() {
        let _g = crate::fonts::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _s = crate::font_supply::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::font_supply::clear_fonts();
        crate::font_supply::reset_table();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = app_using("ＭＳ Ｐ明朝");
        let role = crate::fonts::role_key("ＭＳ Ｐ明朝", false, false);
        // No host fonts yet (a browser's case): the set is left as it was built.
        app.rebind_workbook_fonts(&ctx);
        assert!(!app.fonts_supplied && !app.fonts_rebind);
        crate::font_supply::add_font("BIZ UDPMincho", epaint_default_fonts::UBUNTU_LIGHT.to_vec(), None, None, None).unwrap();
        app.rebind_workbook_fonts(&ctx);
        assert!(app.fonts_rebind, "the set is rebuilt and this frame's paint skipped");
        assert!(crate::fonts::is_bound(&role), "the supplied face is bound under the workbook's font name");
        assert!(app.fonts_supplied);
        crate::font_supply::clear_fonts();
        crate::fonts::set_bound([]);
    }
}
