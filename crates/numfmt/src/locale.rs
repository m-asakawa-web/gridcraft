//! The few locale-dependent parts of date formats: Japanese month and weekday names, era names
//! (`g`, `gg`, `ggg`, `e`) and the system long date (`[$-F800]`).
//!
//! A `[$-xxxx]` tag picks the language of its section. Without one, or with `[$-F800]`, the
//! language is the system's, which an application sets with [`set_system_date_locale`]; the
//! default is English, so nothing changes unless an application asks.

use std::sync::atomic::{AtomicU8, Ordering};

use gridcraft_core::date::DateTime;

/// Locale id of the system's long date format, `[$-F800]`.
pub(crate) const LCID_SYSTEM_LONG_DATE: u32 = 0xF800;

/// Japanese weekday names, Sunday first (add `曜日` for the long form).
pub(crate) const JA_WEEKDAYS: [&str; 7] = ["日", "月", "火", "水", "木", "金", "土"];

/// The language date formats use when a section has no `[$-xxxx]` tag of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DateLocale {
    /// English names, the Gregorian year and `dddd, mmmm d, yyyy` for the system long date.
    #[default]
    English,
    /// Japanese names and eras, and `yyyy年m月d日` for the system long date.
    Japanese,
}

static SYSTEM: AtomicU8 = AtomicU8::new(0);

/// Sets the system locale date formats follow (see the module docs). Applies to every format
/// rendered afterwards in this process.
pub fn set_system_date_locale(locale: DateLocale) {
    SYSTEM.store(u8::from(locale == DateLocale::Japanese), Ordering::Relaxed);
}

/// The system locale set by [`set_system_date_locale`].
pub fn system_date_locale() -> DateLocale {
    if SYSTEM.load(Ordering::Relaxed) == 1 { DateLocale::Japanese } else { DateLocale::English }
}

/// Whether a section with this `[$-xxxx]` tag shows Japanese names.
pub(crate) fn section_is_japanese(lcid: Option<u32>) -> bool {
    match lcid {
        // The primary language of a locale id is its low ten bits; 0x11 is Japanese.
        Some(id) if id != LCID_SYSTEM_LONG_DATE && id != 0xF400 => id & 0x3FF == 0x11,
        _ => system_date_locale() == DateLocale::Japanese,
    }
}

/// A Japanese era.
pub(crate) struct Era {
    /// `ggg`.
    pub name: &'static str,
    /// `gg`.
    pub short: &'static str,
    /// `g`.
    pub letter: &'static str,
    pub start_year: i32,
}

/// Eras in order, with the Gregorian date each began.
const ERAS: [((i32, u32, u32), Era); 5] = [
    ((1868, 9, 8), Era { name: "明治", short: "明", letter: "M", start_year: 1868 }),
    ((1912, 7, 30), Era { name: "大正", short: "大", letter: "T", start_year: 1912 }),
    ((1926, 12, 25), Era { name: "昭和", short: "昭", letter: "S", start_year: 1926 }),
    ((1989, 1, 8), Era { name: "平成", short: "平", letter: "H", start_year: 1989 }),
    ((2019, 5, 1), Era { name: "令和", short: "令", letter: "R", start_year: 2019 }),
];

/// The era a date falls in, `None` before the Meiji era.
pub(crate) fn japanese_era(dt: &DateTime) -> Option<&'static Era> {
    let ymd = (dt.year, dt.month, dt.day);
    ERAS.iter().rev().find(|(start, _)| ymd >= *start).map(|(_, e)| e)
}
