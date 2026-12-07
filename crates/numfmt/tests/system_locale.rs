//! `[$-F800]` is the system's long date. This is its own test binary because the system locale is
//! process-wide.

use gridcraft_core::{DateSystem, Value};
use gridcraft_numfmt::{DateLocale, NumberFormat, format_value, set_system_date_locale};

fn show(code: &str, serial: f64) -> String {
    format_value(&Value::Number(serial), &NumberFormat::parse(code), DateSystem::D1900).text
}

#[test]
fn system_long_date_and_untagged_names_follow_the_system_locale() {
    // 31 July 2020, a Friday.
    let d = 44043.0;
    let long = "[$-F800]dddd\\,\\ mmmm\\ dd\\,\\ yyyy";
    set_system_date_locale(DateLocale::English);
    assert_eq!(show(long, d), "Friday, July 31, 2020");
    assert_eq!(show("dddd", d), "Friday");

    set_system_date_locale(DateLocale::Japanese);
    assert_eq!(show(long, d), "2020年7月31日");
    assert_eq!(show("dddd", d), "金曜日");
    assert_eq!(show("ggge\"年\"", d), "令和2年");
    // A tag for another language wins over the system's.
    assert_eq!(show("[$-409]dddd", d), "Friday");

    set_system_date_locale(DateLocale::English);
}
