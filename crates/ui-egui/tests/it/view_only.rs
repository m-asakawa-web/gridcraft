//! A view-only workbook (`?readonly=1` on the web) can be looked at, selected and copied from,
//! and nothing else.
use gridcraft_engine::{
    Session,
    core::{CellRef, Value},
};
use gridcraft_ui_egui::SheetApp;
use serde_json::json;

fn app() -> SheetApp {
    let mut session = Session::new();
    session.new_workbook();
    session.run("cell.set", json!({"cell": "A1", "input": "7"})).unwrap();
    session.view_only = true;
    crate::common::app(session)
}

fn a1(app: &SheetApp) -> Value {
    app.session.active().unwrap().wb.active().unwrap().cell(CellRef::new(0, 0)).unwrap().value.clone()
}

#[test]
fn typing_f2_and_the_formula_bar_open_no_editor() {
    let mut app = app();
    app.begin_edit(Some("x".into()), false);
    assert!(app.editor.is_none());
    app.begin_edit(None, false);
    assert!(app.editor.is_none());
    app.begin_edit(None, true);
    assert!(app.editor.is_none());
}

#[test]
fn commands_that_change_or_save_are_refused_and_looking_around_is_not() {
    let mut app = app();
    assert!(app.run("selection.set", json!({"range": "B2"})).is_ok());
    assert!(app.run("edit.copy", json!({})).is_ok());
    assert!(app.run("view.zoom", json!({"percent": 150})).is_ok());
    for (id, params) in [
        ("cell.set", json!({"cell": "A1", "input": "8"})),
        ("edit.clearContents", json!({"range": "A1"})),
        ("edit.cut", json!({})),
        ("file.saveBytes", json!({})),
    ] {
        let e = app.run(id, params).unwrap_err();
        assert!(e.contains("view-only"), "{id}: {e}");
    }
    assert_eq!(a1(&app), Value::Number(7.0));
}
