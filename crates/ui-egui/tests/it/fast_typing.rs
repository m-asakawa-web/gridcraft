//! Keys typed faster than a frame (a fast typist, a barcode scanner, a test driver) all reach the
//! cell: the editor that the first key opens starts with every key of that frame, not only the
//! first one.

use egui::{Event, Key, Modifiers};
use gridcraft_engine::Session;
use gridcraft_engine::core::{CellRef, Value};
use gridcraft_ui_egui::SheetApp;
use serde_json::json;

type Harness = egui_kittest::Harness<'static, SheetApp>;

fn harness() -> Harness {
    let mut s = Session::new();
    s.new_workbook();
    s.execute("selection.set", json!({"cell": "B2"})).unwrap();
    crate::support::harness(s, 4)
}

fn press(k: Key, down: bool) -> Event {
    Event::Key { key: k, physical_key: Some(k), pressed: down, repeat: false, modifiers: Modifiers::NONE }
}

/// The events a keyboard sends for `text` (key down, its text, key up), all in one frame.
fn burst(text: &str) -> Vec<Event> {
    text.chars()
        .flat_map(|c| {
            let k = Key::from_name(&c.to_ascii_uppercase().to_string()).unwrap_or(Key::A);
            [press(k, true), Event::Text(c.to_string()), press(k, false)]
        })
        .collect()
}

fn value(h: &Harness, a1: &str) -> Value {
    let at = CellRef::parse(a1).unwrap();
    h.state().session.active().and_then(|d| d.wb.sheet(0)).map(|sh| sh.value(at)).unwrap_or_default()
}

#[test]
fn keys_typed_in_one_frame_all_reach_the_cell() {
    let mut h = harness();
    h.input_mut().events.extend(burst("abcd"));
    h.run_steps(2);
    assert_eq!(h.state().editor.as_ref().map(|e| (e.text.as_str(), e.caret)), Some(("abcd", 4)));
    h.input_mut().events.extend([press(Key::Enter, true), press(Key::Enter, false)]);
    h.run_steps(2);
    assert_eq!(value(&h, "B2"), Value::text("abcd"));
}

#[test]
fn a_burst_stops_at_a_key_that_does_more_than_type() {
    let mut h = harness();
    let mut evs = burst("ab");
    evs.push(press(Key::ArrowLeft, true));
    evs.extend(burst("z"));
    h.input_mut().events.extend(evs);
    h.run_steps(2);
    // The arrow ends the entry as it does after typing (Excel's Enter mode): "ab" is in B2, and the
    // "z" after the arrow is not added to it.
    assert!(h.state().editor.is_none());
    assert_eq!(value(&h, "B2"), Value::text("ab"));
}

#[test]
fn text_without_key_events_in_one_frame_is_kept_in_order() {
    // Text with no key presses around it (an input method, a dead key, an on-screen keyboard).
    let mut h = harness();
    h.input_mut().events.extend([Event::Text("\u{e9}".into()), Event::Text("\u{f1}".into()), Event::Text("1".into())]);
    h.run_steps(2);
    assert_eq!(h.state().editor.as_ref().map(|e| e.text.as_str()), Some("\u{e9}\u{f1}1"));
}
