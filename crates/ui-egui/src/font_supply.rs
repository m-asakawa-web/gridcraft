//! Fonts the host page adds at run time, and the table that says which of them stands in for the
//! fonts a workbook names.
//!
//! A web build has no installed fonts to scan, and bundling Japanese faces for every font a
//! company workbook names would cost tens of megabytes per face. So the page sends the bytes of
//! the faces it has (`gridcraft:addFont` in the web app), GridCraft asks for the ones the open
//! workbooks need (`gridcraft:fontsNeeded`), and this registry holds them. A font the host
//! supplies under the *real* name (a genuine `ＭＳ Ｐゴシック`, read from the user's machine)
//! always beats the table's substitute for that name.
//!
//! The registry is process-wide, like [`crate::fonts`]' bound-family set: egui fonts are rebuilt
//! from it whenever [`generation`] changes (see `SheetApp::rebind_workbook_fonts`).

use std::sync::{Arc, PoisonError, RwLock};

use gridcraft_engine::model::font_names::{FontClass, FontRule, FontTable};

/// The largest single font accepted (a full CJK face is 5-15 MB; subsets 2-4 MB).
pub const MAX_FONT_BYTES: usize = 64 << 20;
/// At most this many faces are kept.
pub const MAX_FONTS: usize = 128;
/// At most this many bytes of faces are kept in all.
pub const MAX_TOTAL_BYTES: usize = 384 << 20;

/// One face the host supplied.
#[derive(Clone, Debug)]
pub struct SuppliedFont {
    /// The name it was supplied under, as the host spelled it.
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    /// The face within a font collection (`.ttc`), 0 for a plain font file.
    pub index: u32,
    /// Distinguishes two supplies of one name, so a replaced face never reuses the old key.
    pub id: u64,
    pub bytes: Arc<Vec<u8>>,
}

/// Where the face for a workbook font name came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The host supplied a face under the workbook's own font name.
    Real,
    /// The host supplied the table's substitute for it.
    Substitute,
}

/// What the registry has for a font name.
#[derive(Clone, Debug)]
pub struct Provision {
    pub source: Source,
    pub faces: Vec<SuppliedFont>,
}

struct Registry {
    fonts: Vec<SuppliedFont>,
    table: FontTable,
    generation: u64,
    next_id: u64,
}

static REGISTRY: RwLock<Option<Registry>> = RwLock::new(None);

fn with<T>(f: impl FnOnce(&mut Registry) -> T) -> T {
    let mut guard = REGISTRY.write().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(|| Registry { fonts: Vec::new(), table: FontTable::default(), generation: 1, next_id: 1 }))
}

/// Counts every change to the supplied faces or the table. Starts above 0.
pub fn generation() -> u64 {
    with(|r| r.generation)
}

/// The substitution table in use: the built-in one unless the host replaced it.
pub fn table() -> FontTable {
    with(|r| r.table.clone())
}

/// Replaces the substitution table with the host's (a JSON array of
/// [`FontRule`]s: `{"canon", "patterns", "to", "class"}`). An empty array is refused: it would
/// leave no name with a substitute. Returns the number of rules.
pub fn set_table_json(json: &str) -> Result<usize, String> {
    let rules: Vec<FontRule> = serde_json::from_str(json).map_err(|e| format!("font table: {e}"))?;
    if rules.is_empty() {
        return Err("font table: no rules".into());
    }
    let n = rules.len();
    with(|r| {
        r.table = FontTable::new(&rules);
        r.generation += 1;
    });
    Ok(n)
}

/// Puts the built-in table back.
pub fn reset_table() {
    with(|r| {
        r.table = FontTable::default();
        r.generation += 1;
    });
}

/// Every family name face `index` carries, in every language.
fn face_names(bytes: &[u8], index: u32) -> Vec<String> {
    use skrifa::MetadataProvider;
    use skrifa::string::StringId;
    let Ok(font) = skrifa::FontRef::from_index(bytes, index) else { return Vec::new() };
    [StringId::FAMILY_NAME, StringId::TYPOGRAPHIC_FAMILY_NAME]
        .into_iter()
        .flat_map(|id| font.localized_strings(id).map(|s| s.to_string()).collect::<Vec<_>>())
        .collect()
}

/// The face of a font collection that is `name`: a `msgothic.ttc` holds ＭＳ ゴシック, ＭＳ Ｐゴシック
/// and MS UI Gothic, and the browser hands over the whole file whichever one was asked for. 0 for
/// a plain font file, or when no face goes by the name.
fn choose_index(bytes: &[u8], name: &str, table: &FontTable) -> u32 {
    use skrifa::raw::FileRef;
    let Ok(FileRef::Collection(collection)) = FileRef::new(bytes) else { return 0 };
    let wanted = table.canon(name);
    (0..collection.len()).find(|&i| face_names(bytes, i).iter().any(|n| table.canon(n) == wanted)).unwrap_or(0)
}

/// Weight and slant of face `index` in `bytes`, from the font's own OS/2 and style data.
fn face_style(bytes: &[u8], index: u32) -> Option<(bool, bool)> {
    use skrifa::MetadataProvider;
    use skrifa::attribute::Style;
    let font = skrifa::FontRef::from_index(bytes, index).ok()?;
    let attrs = font.attributes();
    Some((attrs.weight.value() >= 600.0, !matches!(attrs.style, Style::Normal)))
}

/// Adds a face under `name`. `bold` and `italic` override what the font says about itself (a
/// host that knows better, or a font whose OS/2 table lies); `index` picks the face of a font
/// collection (by default the one that goes by `name`). The same name, weight and slant
/// replaces the face supplied before. A font egui cannot read is refused, never kept.
pub fn add_font(name: &str, bytes: Vec<u8>, bold: Option<bool>, italic: Option<bool>, index: Option<u32>) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("font name is empty".into());
    }
    if bytes.is_empty() || bytes.len() > MAX_FONT_BYTES {
        return Err(format!("font {name:?}: {} bytes is not between 1 and {MAX_FONT_BYTES}", bytes.len()));
    }
    let index = index.unwrap_or_else(|| choose_index(&bytes, name, &table()));
    if !crate::theme::font_parses(&bytes, index) {
        return Err(format!("font {name:?}: not a font file egui can read (TrueType or OpenType, not woff2)"));
    }
    let (own_bold, own_italic) = face_style(&bytes, index).unwrap_or((false, false));
    let (bold, italic) = (bold.unwrap_or(own_bold), italic.unwrap_or(own_italic));
    with(|r| {
        // The identity of a name depends on the table, which the host may replace later: it is
        // looked up when needed, never stored.
        let canon = r.table.canon(name);
        let table = r.table.clone();
        let replaced = |f: &SuppliedFont| table.canon(&f.name) == canon && f.bold == bold && f.italic == italic;
        let total: usize = r.fonts.iter().filter(|f| !replaced(f)).map(|f| f.bytes.len()).sum::<usize>() + bytes.len();
        let count = r.fonts.iter().filter(|f| !replaced(f)).count() + 1;
        if count > MAX_FONTS || total > MAX_TOTAL_BYTES {
            return Err(format!("font {name:?}: the {MAX_FONTS} fonts / {} MiB limit is reached", MAX_TOTAL_BYTES >> 20));
        }
        r.fonts.retain(|f| !replaced(f));
        let id = r.next_id;
        r.next_id += 1;
        r.fonts.push(SuppliedFont { name: name.to_string(), bold, italic, index, id, bytes: Arc::new(bytes) });
        r.generation += 1;
        Ok(())
    })
}

/// Forgets every supplied face (the table stays).
pub fn clear_fonts() {
    with(|r| {
        r.fonts.clear();
        r.generation += 1;
    });
}

/// The faces for the workbook font `name`: those supplied under its own name (the real font),
/// else those supplied under the name of the table's substitute. `None` when neither exists.
pub fn provision(name: &str) -> Option<Provision> {
    with(|r| {
        let canon = r.table.canon(name);
        let real: Vec<SuppliedFont> = r.fonts.iter().filter(|f| r.table.canon(&f.name) == canon).cloned().collect();
        if !real.is_empty() {
            return Some(Provision { source: Source::Real, faces: real });
        }
        let to = r.table.resolve(name)?.to;
        let target = r.table.canon(&to);
        let sub: Vec<SuppliedFont> = r.fonts.iter().filter(|f| r.table.canon(&f.name) == target).cloned().collect();
        (!sub.is_empty()).then_some(Provision { source: Source::Substitute, faces: sub })
    })
}

/// Whether the host has supplied a face for any of `names`.
pub fn provides_any(names: &[String]) -> bool {
    names.iter().any(|n| provision(n).is_some())
}

/// What a workbook font name needs, for the host to fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need {
    /// The name as the workbook writes it.
    pub name: String,
    /// The family the table draws it with when the real font is missing; `None` for a name the
    /// table does not know (Calibri, Arial…).
    pub substitute: Option<String>,
    pub class: FontClass,
    /// What the host has already supplied for it.
    pub provided: Option<Source>,
}

/// The needs of `names`, each name once, in the order given.
pub fn needs(names: &[String]) -> Vec<Need> {
    let mut seen = std::collections::HashSet::new();
    let table = table();
    names
        .iter()
        .filter(|n| !n.trim().is_empty() && seen.insert(n.as_str()))
        .map(|name| Need {
            name: name.clone(),
            substitute: table.resolve(name).map(|r| r.to),
            class: table.classify(name),
            provided: provision(name).map(|p| p.source),
        })
        .collect()
}

/// Serializes tests that change the process-wide registry.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Vec<u8> {
        epaint_default_fonts::UBUNTU_LIGHT.to_vec()
    }

    fn reset() {
        clear_fonts();
        reset_table();
    }

    #[test]
    fn an_added_font_is_kept_and_bumps_the_generation() {
        let _g = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset();
        let before = generation();
        add_font("BIZ UDPGothic", font(), None, None, None).unwrap();
        assert!(generation() > before);
        let p = provision("ＭＳ Ｐゴシック").expect("the substitute stands in for MS PGothic");
        assert_eq!(p.source, Source::Substitute);
        assert_eq!(p.faces.len(), 1);
        assert_eq!(p.faces[0].name, "BIZ UDPGothic");
        reset();
    }

    #[test]
    fn a_real_font_beats_the_substitute() {
        let _g = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset();
        add_font("BIZ UDPGothic", font(), None, None, None).unwrap();
        // The real font arrives under its English name; the workbook names it in full-width.
        add_font("MS PGothic", font(), None, None, None).unwrap();
        let p = provision("ＭＳ Ｐゴシック").unwrap();
        assert_eq!(p.source, Source::Real);
        assert_eq!(p.faces[0].name, "MS PGothic");
        // MS Gothic is a different font: it still has no face, real or substitute.
        assert!(provision("ＭＳ ゴシック").is_none());
        reset();
    }

    #[test]
    fn the_same_name_replaces_and_styles_are_kept_apart() {
        let _g = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset();
        add_font("Noto Sans JP", font(), Some(false), Some(false), None).unwrap();
        add_font("Noto Sans JP", font(), Some(true), Some(false), None).unwrap();
        assert_eq!(provision("游ゴシック").unwrap().faces.len(), 2);
        let first_id = provision("游ゴシック").unwrap().faces.iter().map(|f| f.id).min().unwrap();
        add_font("noto sans jp", font(), Some(false), Some(false), None).unwrap();
        let faces = provision("游ゴシック").unwrap().faces;
        assert_eq!(faces.len(), 2, "regular was replaced, bold kept");
        assert!(faces.iter().all(|f| f.id != first_id), "the replaced face has a new id");
        reset();
    }

    #[test]
    fn unreadable_and_oversized_fonts_are_refused() {
        let _g = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset();
        let before = generation();
        assert!(add_font("X", b"not a font".to_vec(), None, None, None).is_err());
        assert!(add_font("X", Vec::new(), None, None, None).is_err());
        assert!(add_font("  ", font(), None, None, None).is_err());
        assert!(add_font("X", vec![0; MAX_FONT_BYTES + 1], None, None, None).is_err());
        assert_eq!(generation(), before, "a refused font changes nothing");
        assert!(provision("X").is_none());
    }

    #[test]
    fn the_host_table_decides_the_substitute() {
        let _g = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset();
        add_font("My Gothic", font(), None, None, None).unwrap();
        assert!(provision("ＭＳ Ｐゴシック").is_none());
        let json = r#"[{"canon":"ms-pgothic","patterns":["ＭＳ Ｐゴシック"],"to":"My Gothic"}]"#;
        assert_eq!(set_table_json(json), Ok(1));
        assert_eq!(provision("MS P ゴシック").unwrap().faces[0].name, "My Gothic");
        assert!(set_table_json("[]").is_err());
        assert!(set_table_json("nonsense").is_err());
        assert_eq!(provision("ＭＳ Ｐゴシック").unwrap().faces[0].name, "My Gothic", "a refused table leaves the old one");
        reset();
    }

    #[test]
    fn needs_lists_each_name_once_with_its_substitute_and_state() {
        let _g = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset();
        add_font("Noto Serif JP", font(), None, None, None).unwrap();
        let names: Vec<String> = ["ＭＳ Ｐゴシック", "游明朝", "Calibri", "ＭＳ Ｐゴシック", ""].map(String::from).to_vec();
        let n = needs(&names);
        assert_eq!(n.len(), 3);
        assert_eq!(n[0], Need { name: "ＭＳ Ｐゴシック".into(), substitute: Some("BIZ UDPGothic".into()), class: FontClass::Gothic, provided: None });
        assert_eq!(n[1].substitute.as_deref(), Some("Noto Serif JP"));
        assert_eq!(n[1].class, FontClass::Mincho);
        assert_eq!(n[1].provided, Some(Source::Substitute));
        assert_eq!(n[2], Need { name: "Calibri".into(), substitute: None, class: FontClass::Gothic, provided: None });
        reset();
    }
}
