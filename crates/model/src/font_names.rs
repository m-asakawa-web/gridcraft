//! Font names as workbooks spell them, and what to draw them with when the named font is not on
//! the machine.
//!
//! Japanese workbooks name their fonts in full-width letters (`ＭＳ Ｐゴシック`), in half-width
//! katakana (`HG丸ｺﾞｼｯｸM-PRO`) or in English (`MS PGothic`), sometimes with a stray space
//! (`MS P ゴシック`). [`normalize`] folds those spellings together; [`resolve`] finds the
//! substitute family a name is drawn with when the real font is missing, and [`classify`] tells a
//! mincho (serif) face from a gothic (sans) one. The built-in table can be replaced by the host
//! (see [`FontRule`]); nothing here touches fonts themselves.
//!
//! [`max_digit_width`] belongs here too: how wide Excel measures a column in the workbook's Normal
//! font depends on that font's digit width, and the font name is all the file gives.

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

/// The kind of face a font name stands for. A substitute keeps it, so a mincho name is never
/// drawn in a gothic face when a mincho one is available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontClass {
    /// Sans-serif (gothic, ゴシック).
    #[default]
    Gothic,
    /// Serif (mincho, 明朝).
    Mincho,
    /// Rounded sans-serif (丸ゴシック).
    Rounded,
    /// A heavy display face (創英角ゴシックUB and the like).
    Display,
    /// Fixed-pitch.
    Mono,
}

impl FontClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gothic => "gothic",
            Self::Mincho => "mincho",
            Self::Rounded => "rounded",
            Self::Display => "display",
            Self::Mono => "mono",
        }
    }
}

/// One substitution rule: the names it matches and the family to draw them with.
///
/// `patterns` are matched against [`normalize`]d names: a pattern is a prefix, or a substring when
/// it starts with `*`. Patterns are normalized when the table is built, so rules may be written in
/// any spelling. `canon` identifies the *real* font a rule stands for, so a font the host supplies
/// under `MS PGothic` is recognised as the real `ＭＳ Ｐゴシック` and beats the substitute; empty,
/// the matched name is its own identity (for catch-all rules).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontRule {
    pub canon: String,
    pub patterns: Vec<String>,
    /// The substitute family (as the host will supply it, e.g. `BIZ UDPGothic`).
    pub to: String,
    #[serde(default)]
    pub class: FontClass,
}

/// The name folded for comparison: Unicode NFKC (full-width letters and half-width katakana become
/// the ordinary ones), lower-cased, every kind of white space removed, a leading `@` (the vertical
/// writing variant of a font) dropped.
pub fn normalize(name: &str) -> String {
    let name = name.trim().trim_start_matches('@');
    name.nfkc().flat_map(char::to_lowercase).filter(|c| !c.is_whitespace()).collect()
}

/// `(canon, patterns, substitute, class)`: the built-in table. Order matters: the first rule with a
/// matching pattern wins, so specific names come before the generic ones at the end.
const BUILTIN: &[(&str, &[&str], &str, FontClass)] = &[
    ("ms-pgothic", &["ＭＳ Ｐゴシック", "MS PGothic"], "BIZ UDPGothic", FontClass::Gothic),
    ("ms-ui-gothic", &["ＭＳ UI Gothic", "MS UI Gothic"], "BIZ UDPGothic", FontClass::Gothic),
    ("ms-gothic", &["ＭＳ ゴシック", "MS Gothic"], "BIZ UDGothic", FontClass::Gothic),
    ("ms-pmincho", &["ＭＳ Ｐ明朝", "MS PMincho"], "BIZ UDPMincho", FontClass::Mincho),
    ("ms-mincho", &["ＭＳ 明朝", "MS Mincho"], "BIZ UDMincho", FontClass::Mincho),
    ("yu-gothic", &["游ゴシック", "Yu Gothic"], "Noto Sans JP", FontClass::Gothic),
    ("meiryo", &["メイリオ", "Meiryo"], "Noto Sans JP", FontClass::Gothic),
    ("yu-mincho", &["游明朝", "Yu Mincho"], "Noto Serif JP", FontClass::Mincho),
    (
        "hg-maru-gothic",
        &["HG丸ゴシックM-PRO", "HGP丸ゴシックM-PRO", "HGS丸ゴシックM-PRO", "HG丸ゴシック", "HGP丸ゴシック", "HGS丸ゴシック", "HGMaruGothic"],
        "Zen Maru Gothic",
        FontClass::Rounded,
    ),
    // Heavy mincho faces (HG明朝E, HG創英プレゼンスEB): the mincho substitute's bold face, see
    // [`draws_bold`].
    (
        "hg-mincho-e",
        &[
            "HG明朝E",
            "HGP明朝E",
            "HGS明朝E",
            "HG創英プレゼンスEB",
            "HGP創英プレゼンスEB",
            "HGS創英プレゼンスEB",
            "HGMinchoE",
            "HGPMinchoE",
            "HGSMinchoE",
            "HGSoeiPresenceEB",
            "HGPSoeiPresenceEB",
            "HGSSoeiPresenceEB",
        ],
        "BIZ UDPMincho",
        FontClass::Mincho,
    ),
    (
        "hg-display-gothic",
        &[
            "HG創英角ゴシックUB",
            "HGP創英角ゴシックUB",
            "HGS創英角ゴシックUB",
            "HGゴシックE",
            "HGPゴシックE",
            "HGSゴシックE",
            "HGSoeiKakugothicUB",
            "HGPSoeiKakugothicUB",
            "HGSSoeiKakugothicUB",
            "HG創英角ポップ体",
            "HGP創英角ポップ体",
            "HGS創英角ポップ体",
            "HGSoeiKakupoptai",
            "HGPSoeiKakupoptai",
            "HGSSoeiKakupoptai",
        ],
        "Dela Gothic One",
        FontClass::Display,
    ),
    ("hg-gothic", &["HGゴシック", "HGPゴシック", "HGSゴシック", "HGGothic", "HGPGothic", "HGSGothic"], "BIZ UDPGothic", FontClass::Gothic),
    ("hg-mincho", &["HG明朝", "HGP明朝", "HGS明朝", "HGMincho", "HGPMincho", "HGSMincho"], "BIZ UDPMincho", FontClass::Mincho),
    ("biz-udp-gothic", &["BIZ UDPゴシック", "BIZ UDPGothic"], "BIZ UDPGothic", FontClass::Gothic),
    ("biz-ud-gothic", &["BIZ UDゴシック", "BIZ UDGothic"], "BIZ UDGothic", FontClass::Gothic),
    ("biz-udp-mincho", &["BIZ UDP明朝", "BIZ UDPMincho"], "BIZ UDPMincho", FontClass::Mincho),
    ("biz-ud-mincho", &["BIZ UD明朝", "BIZ UDMincho"], "BIZ UDMincho", FontClass::Mincho),
    // Any other Japanese-named face: by its generic word. An empty `canon` means the font is its
    // own identity (two different mincho fonts are not the same font).
    ("", &["*明朝", "*mincho"], "BIZ UDPMincho", FontClass::Mincho),
    ("", &["*ゴシック", "*gothic"], "BIZ UDPGothic", FontClass::Gothic),
];

/// The built-in substitution table.
pub fn builtin_rules() -> Vec<FontRule> {
    BUILTIN
        .iter()
        .map(|(canon, patterns, to, class)| FontRule {
            canon: (*canon).to_string(),
            patterns: patterns.iter().map(|p| (*p).to_string()).collect(),
            to: (*to).to_string(),
            class: *class,
        })
        .collect()
}

/// A [`FontRule`] with its patterns normalized, ready to match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledRule {
    pub canon: String,
    pub to: String,
    pub class: FontClass,
    /// `(normalized pattern, contains)`; otherwise a prefix.
    patterns: Vec<(String, bool)>,
}

impl CompiledRule {
    pub fn new(rule: &FontRule) -> Self {
        let patterns = rule
            .patterns
            .iter()
            .map(|p| {
                let contains = p.starts_with('*');
                (normalize(p.trim_start_matches('*')), contains)
            })
            .filter(|(p, _)| !p.is_empty())
            .collect();
        Self { canon: normalize(&rule.canon), to: rule.to.clone(), class: rule.class, patterns }
    }

    /// Whether the (already normalized) name is one this rule stands for.
    pub fn matches(&self, norm: &str) -> bool {
        self.patterns.iter().any(|(p, contains)| if *contains { norm.contains(p.as_str()) } else { norm.starts_with(p.as_str()) })
    }
}

/// A compiled substitution table: the built-in one, or one the host sent.
#[derive(Clone, Debug)]
pub struct FontTable {
    rules: Vec<CompiledRule>,
}

impl Default for FontTable {
    fn default() -> Self {
        Self::new(&builtin_rules())
    }
}

/// What a font name resolves to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// Identifies the real font: equal for every spelling of it.
    pub canon: String,
    /// The substitute family to draw it with when the real font is not available.
    pub to: String,
    pub class: FontClass,
}

impl FontTable {
    pub fn new(rules: &[FontRule]) -> Self {
        Self { rules: rules.iter().map(CompiledRule::new).collect() }
    }

    /// The first rule for `name`, or `None` for a name no rule knows (Calibri, Arial…).
    pub fn resolve(&self, name: &str) -> Option<Resolved> {
        let norm = normalize(name);
        self.rules.iter().find(|r| r.matches(&norm)).map(|r| Resolved {
            canon: if r.canon.is_empty() { norm.clone() } else { r.canon.clone() },
            to: r.to.clone(),
            class: r.class,
        })
    }

    /// The identity of `name` for matching a supplied font to it: the rule's `canon` when a rule
    /// knows the name, else the normalized name itself.
    pub fn canon(&self, name: &str) -> String {
        self.resolve(name).map_or_else(|| normalize(name), |r| r.canon)
    }

    /// The kind of face `name` stands for.
    pub fn classify(&self, name: &str) -> FontClass {
        self.resolve(name).map_or_else(|| classify_by_name(name), |r| r.class)
    }
}

/// The kind of face a name suggests when no rule knows it: serif and mincho names are
/// [`FontClass::Mincho`], monospace ones [`FontClass::Mono`], the rest [`FontClass::Gothic`].
pub fn classify_by_name(name: &str) -> FontClass {
    // Cell painting asks for every cell: an ASCII name needs no Unicode folding.
    let lower = if name.is_ascii() { name.to_ascii_lowercase() } else { normalize(name) };
    if lower.contains("courier") || lower.contains("mono") || lower.contains("consolas") {
        FontClass::Mono
    } else if lower.contains("明朝")
        || lower.contains("mincho")
        || lower.contains("times")
        || lower.contains("georgia")
        || lower.contains("cambria")
        || (lower.contains("serif") && !lower.contains("sans"))
        || lower.contains("garamond")
    {
        FontClass::Mincho
    } else {
        FontClass::Gothic
    }
}

/// The maximum digit width, in pixels at 96 dpi, of the font Excel measures column widths in: the
/// Normal style's font. Excel converts a stored column width to pixels as
/// `trunc((256 * width + trunc(128 / mdw)) / 256 * mdw)` (ECMA-376 18.3.1.13), so every width in a
/// Japanese workbook shifts with it. `None` for a font this table has no measurement for: the
/// caller keeps 7 px, Calibri 11's, which is what every width was converted with before.
///
/// Measured (not assumed) only where marked. Evidence is the `sheetFormatPr` Excel itself wrote:
/// `baseColWidth="8"` with `defaultColWidth="9"` means a default column of 72 px, which is
/// `ceil((8 * mdw + 5) / 8) * 8` for mdw = 8 (and 64 px for mdw = 7).
pub fn max_digit_width(name: &str, size_pt: f32) -> Option<u32> {
    let table = builtin_table();
    let canon = table.canon(name);
    let size = (size_pt * 2.0).round() / 2.0;
    match (canon.as_str(), size) {
        // Verified: 283 of 600 sampled company workbooks have this Normal font with
        // baseColWidth 8 and defaultColWidth 9 (72 px); the 346 others omit defaultColWidth.
        ("ms-pgothic", s) if (s - 11.0).abs() < 0.01 => Some(8),
        // Not verified: the half-width digits of MS Gothic 11 have the same advance as MS PGothic's
        // in Windows' bitmap-hinted rendering; one sampled file wrote defaultColWidth 8.7265625.
        ("ms-gothic", s) if (s - 11.0).abs() < 0.01 => Some(8),
        // Not verified beyond four sampled files with baseColWidth 8 and defaultColWidth 9.
        ("yu-gothic", s) if (s - 11.0).abs() < 0.01 => Some(8),
        _ => None,
    }
}

/// Whether `name` is a heavy face (HG明朝E, HG創英プレゼンスEB) whose substitute is drawn in its
/// bold face even when the text is not bold: the substitute's regular face would draw it thin.
/// Heavy gothic names need nothing: they already map to a heavy display face.
pub fn draws_bold(name: &str) -> bool {
    // Cell painting asks for every cell: every heavy name ends in E or EB.
    let last = name.trim_end().chars().last();
    if !matches!(last, Some('E' | 'e' | 'B' | 'b' | 'Ｅ' | 'ｅ' | 'Ｂ' | 'ｂ')) {
        return false;
    }
    builtin_table().canon(name) == "hg-mincho-e"
}

/// Whether Excel draws the bold of `name` by thickening its regular face: the Windows fonts that
/// have no bold face of their own (ＭＳ Ｐゴシック, ＭＳ 明朝, the HG faces). Windows thickens
/// their strokes by about a pixel, which looks heavier than a designed bold face, so a substitute
/// drawing such a name in bold is thickened as well.
pub fn excel_emboldens(name: &str) -> bool {
    if name.is_ascii() && !name.to_ascii_lowercase().starts_with("ms") && !name.to_ascii_lowercase().starts_with("hg") {
        return false;
    }
    let canon = builtin_table().canon(name);
    matches!(canon.as_str(), "ms-pgothic" | "ms-ui-gothic" | "ms-gothic" | "ms-pmincho" | "ms-mincho" | "hg-maru-gothic" | "hg-gothic" | "hg-mincho")
}

fn builtin_table() -> &'static FontTable {
    static TABLE: std::sync::OnceLock<FontTable> = std::sync::OnceLock::new();
    TABLE.get_or_init(FontTable::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_folds_width_case_and_space() {
        assert_eq!(normalize("ＭＳ Ｐゴシック"), "mspゴシック");
        assert_eq!(normalize("MS P ゴシック"), "mspゴシック");
        assert_eq!(normalize("MS\u{3000}PGothic"), "mspgothic");
        assert_eq!(normalize("HG丸ｺﾞｼｯｸM-PRO"), "hg丸ゴシックm-pro");
        assert_eq!(normalize("@ＭＳ ゴシック"), "msゴシック");
        assert_eq!(normalize("  Calibri "), "calibri");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn spellings_of_one_font_share_a_canon() {
        let t = FontTable::default();
        for name in ["ＭＳ Ｐゴシック", "MS P ゴシック", "MS PGothic", "ms pgothic", "ＭＳ Ｐゴシック "] {
            assert_eq!(t.canon(name), "ms-pgothic", "{name}");
        }
        assert_eq!(t.canon("ＭＳ ゴシック"), "ms-gothic");
        assert_ne!(t.canon("ＭＳ ゴシック"), t.canon("ＭＳ Ｐゴシック"));
        assert_eq!(t.canon("Calibri"), "calibri");
        // A catch-all rule picks the substitute but keeps each font its own identity.
        assert_eq!(t.canon("Foo Gothic"), "foogothic");
        assert_ne!(t.canon("Foo Gothic"), t.canon("Bar Gothic"));
    }

    #[test]
    fn the_built_in_table_maps_the_names_companies_use() {
        let t = FontTable::default();
        let to = |n: &str| t.resolve(n).map(|r| r.to);
        assert_eq!(to("ＭＳ Ｐゴシック").as_deref(), Some("BIZ UDPGothic"));
        assert_eq!(to("MS UI Gothic").as_deref(), Some("BIZ UDPGothic"));
        assert_eq!(to("ＭＳ ゴシック").as_deref(), Some("BIZ UDGothic"));
        assert_eq!(to("ＭＳ Ｐ明朝").as_deref(), Some("BIZ UDPMincho"));
        assert_eq!(to("ＭＳ 明朝").as_deref(), Some("BIZ UDMincho"));
        assert_eq!(to("游ゴシック").as_deref(), Some("Noto Sans JP"));
        assert_eq!(to("游ゴシック Light").as_deref(), Some("Noto Sans JP"));
        assert_eq!(to("Yu Gothic UI").as_deref(), Some("Noto Sans JP"));
        assert_eq!(to("メイリオ").as_deref(), Some("Noto Sans JP"));
        assert_eq!(to("Meiryo UI").as_deref(), Some("Noto Sans JP"));
        assert_eq!(to("游明朝").as_deref(), Some("Noto Serif JP"));
        assert_eq!(to("HG丸ｺﾞｼｯｸM-PRO").as_deref(), Some("Zen Maru Gothic"));
        assert_eq!(to("HG創英角ｺﾞｼｯｸUB").as_deref(), Some("Dela Gothic One"));
        assert_eq!(to("HGSｺﾞｼｯｸE").as_deref(), Some("Dela Gothic One"));
        assert_eq!(to("HGPｺﾞｼｯｸM").as_deref(), Some("BIZ UDPGothic"));
        assert_eq!(to("HGS明朝E").as_deref(), Some("BIZ UDPMincho"));
        assert_eq!(to("Calibri"), None);
        assert_eq!(to("Arial"), None);
        assert_eq!(to(""), None);
    }

    #[test]
    fn heavy_names_are_drawn_heavy() {
        let t = FontTable::default();
        // Heavy gothic and pop names, in half-width katakana as files spell them, take the heavy face.
        assert_eq!(t.resolve("HGP創英角ﾎﾟｯﾌﾟ体").map(|r| r.to), t.resolve("HG創英角ｺﾞｼｯｸUB").map(|r| r.to));
        // A heavy mincho is the mincho substitute, in its bold face; the ordinary HG mincho is not.
        assert_eq!(t.classify("HGS明朝E"), FontClass::Mincho);
        assert!(draws_bold("HGS明朝E") && draws_bold("HGP創英ﾌﾟﾚｾﾞﾝｽEB") && draws_bold("ＨＧＰ明朝Ｅ"));
        assert!(!draws_bold("HGP明朝B") && !draws_bold("ＭＳ Ｐ明朝") && !draws_bold("Calibri"));
    }

    #[test]
    fn excel_thickens_the_bold_of_windows_fonts_without_a_bold_face() {
        assert!(excel_emboldens("ＭＳ Ｐゴシック") && excel_emboldens("MS PGothic") && excel_emboldens("ＭＳ 明朝") && excel_emboldens("HG丸ｺﾞｼｯｸM-PRO"));
        // Fonts with a bold face of their own are drawn with it.
        assert!(!excel_emboldens("メイリオ") && !excel_emboldens("游ゴシック") && !excel_emboldens("Calibri") && !excel_emboldens("BIZ UDPゴシック"));
    }

    #[test]
    fn unknown_japanese_names_fall_to_the_generic_rules() {
        let t = FontTable::default();
        assert_eq!(t.resolve("AR丸ゴシック体M").map(|r| r.to), Some("BIZ UDPGothic".into()));
        assert_eq!(t.resolve("某教科書明朝").map(|r| (r.to, r.class)), Some(("BIZ UDPMincho".into(), FontClass::Mincho)));
    }

    #[test]
    fn classify_tells_mincho_from_gothic() {
        let t = FontTable::default();
        assert_eq!(t.classify("ＭＳ Ｐ明朝"), FontClass::Mincho);
        assert_eq!(t.classify("MS Mincho"), FontClass::Mincho);
        assert_eq!(t.classify("游明朝"), FontClass::Mincho);
        assert_eq!(t.classify("ＭＳ Ｐゴシック"), FontClass::Gothic);
        assert_eq!(t.classify("HG丸ｺﾞｼｯｸM-PRO"), FontClass::Rounded);
        assert_eq!(t.classify("Times New Roman"), FontClass::Mincho);
        assert_eq!(t.classify("Noto Serif"), FontClass::Mincho);
        assert_eq!(t.classify("Noto Sans Serif"), FontClass::Gothic);
        assert_eq!(t.classify("Courier New"), FontClass::Mono);
        assert_eq!(t.classify("Calibri"), FontClass::Gothic);
    }

    #[test]
    fn a_host_table_replaces_the_built_in_one() {
        let json = r#"[{"canon":"ms-pgothic","patterns":["ＭＳ Ｐゴシック"],"to":"My Gothic","class":"gothic"}]"#;
        let rules: Vec<FontRule> = serde_json::from_str(json).unwrap();
        let t = FontTable::new(&rules);
        assert_eq!(t.resolve("MS PGothic").map(|r| r.to), None, "only the host's patterns count");
        assert_eq!(t.resolve("ＭＳ  Ｐゴシック").map(|r| r.to), Some("My Gothic".into()));
        // The class defaults to gothic when the host leaves it out.
        let rules: Vec<FontRule> = serde_json::from_str(r#"[{"canon":"x","patterns":["x"],"to":"Y"}]"#).unwrap();
        assert_eq!(rules[0].class, FontClass::Gothic);
    }

    #[test]
    fn digit_widths_are_only_claimed_where_measured() {
        assert_eq!(max_digit_width("ＭＳ Ｐゴシック", 11.0), Some(8));
        assert_eq!(max_digit_width("MS PGothic", 11.0), Some(8));
        assert_eq!(max_digit_width("ＭＳ Ｐゴシック", 10.0), None);
        assert_eq!(max_digit_width("Calibri", 11.0), None);
        assert_eq!(max_digit_width("Arial", 10.0), None);
        assert_eq!(max_digit_width("", 11.0), None);
    }
}
