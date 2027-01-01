//! The Dimension Style Manager (#850): DIMSTYLE typed or from the menus opens it (JSON calls
//! don't); Modify, New, Override, Set Current, Compare and Delete do what AutoCAD's do.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, dialogs, menus};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

#[path = "../../../fonts/tests/support/sfnt.rs"]
mod sfnt;

#[test]
fn dimstyle_typed_or_from_the_menus_opens_the_manager() {
    let mut app = CadApp::new(Session::new(), Services::default());
    for typed in ["DIMSTYLE", "dimstyle", "D", "DST", "DDIM"] {
        app.ui.dialog = None;
        assert!(app.cmdline(typed).is_none(), "bare {typed} is not an error");
        assert_eq!(app.ui.dialog.as_deref(), Some("dimstyle"), "{typed}");
    }
    for item in ["dimstyle", "dimstyle.dimension"] {
        app.ui.dialog = None;
        menus::activate(&mut app, item);
        assert_eq!(app.ui.dialog.as_deref(), Some("dimstyle"), "{item}");
    }
    // Programmatic calls never open it.
    app.ui.dialog = None;
    app.run("dimstyle", json!({ "name": "Plan", "current": false })).unwrap();
    assert!(app.ui.dialog.is_none());
}

/// The manager open on a new drawing after `setup`.
fn manager(setup: impl FnOnce(&mut CadApp)) -> Harness<'static, CadApp> {
    harness(setup, false)
}

/// `manager`, drawn with the GPU renderer and the dark theme when `render`, for pictures.
fn harness(setup: impl FnOnce(&mut CadApp), render: bool) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    setup(&mut app);
    app.ui.dialog = Some("dimstyle".into());
    let builder = Harness::builder().with_size(vec2(1000.0, 640.0));
    let builder = if render { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        move |ui, app: &mut CadApp| {
            if render {
                cadcraft_ui_egui::theme::apply(ui.ctx(), egui::Theme::Dark, false);
            }
            app.logic(&ui.ctx().clone());
            dialogs::show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    h
}

/// Clicks the button (or list entry or tab) `label`.
fn click(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get(by().label(label).role(egui::accesskit::Role::Button)).click();
    h.run_steps(3);
}

fn field<'h>(h: &'h Harness<'static, CadApp>, shown: &'h str) -> egui_kittest::Node<'h> {
    h.get(by().role(egui::accesskit::Role::TextInput).value(shown))
}

fn type_into(h: &mut Harness<'static, CadApp>, shown: &str, text: &str) {
    field(h, shown).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(h, shown).type_text(text);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn enabled(h: &Harness<'static, CadApp>, label: &str) -> bool {
    !h.get(by().label(label).role(egui::accesskit::Role::Button)).accesskit_node().is_disabled()
}

fn text_height(h: &Harness<'static, CadApp>, style: &str) -> f64 {
    h.state().session.doc().unwrap().dim_style(style).unwrap().text_height
}

#[test]
fn modify_edits_the_style() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0.25");
    // Nothing changes until OK.
    assert_eq!(text_height(&h, "Standard"), 0.18);
    click(&mut h, "OK");
    assert_eq!(text_height(&h, "Standard"), 0.25);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("dimstyle"), "back to the list");
}

#[test]
fn modify_keeps_closed_filled_per_end_arrowheads() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "DIMBLK": "_DOT" })).unwrap();
    });
    click(&mut h, "Modify...");
    click(&mut h, "Symbols and Arrows");
    for label in ["Arrow 1", "Arrow 2"] {
        h.get(by().label(label).role(egui::accesskit::Role::ComboBox)).click();
        h.run_steps(3);
        click(&mut h, "Closed filled");
    }
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!(style.arrow_block, "_DOT");
    assert_eq!(style.arrow_block1, "_CLOSEDFILLED");
    assert_eq!(style.arrow_block2, "_CLOSEDFILLED");

    click(&mut h, "Modify...");
    click(&mut h, "Symbols and Arrows");
    for label in ["Arrow 1", "Arrow 2"] {
        h.get(by().label(label).role(egui::accesskit::Role::ComboBox).value("Closed filled"));
    }
}

#[test]
fn cancel_leaves_the_style_alone() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0.5");
    click(&mut h, "Cancel");
    assert_eq!(text_height(&h, "Standard"), 0.18);
}

#[test]
fn new_starts_with_a_style_and_creates_it_on_ok() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Plan", "DIMTXT": 0.3, "current": false })).unwrap();
    });
    click(&mut h, "Plan");
    click(&mut h, "New...");
    click(&mut h, "Continue");
    assert!(h.state().session.doc().unwrap().dim_style("Copy of Plan").is_none(), "made on OK");
    click(&mut h, "OK");
    assert_eq!(text_height(&h, "Copy of Plan"), 0.3);
    // The current style is unchanged.
    assert_eq!(h.state().session.doc().unwrap().header.str("DIMSTYLE", ""), "Standard");
}

#[test]
fn override_changes_the_current_settings_only() {
    let mut h = manager(|_| {});
    click(&mut h, "Override...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0.3");
    click(&mut h, "OK");
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.dim_overrides().get("textHeight"), Some(&json!(0.3)));
    assert_eq!(d.dim_style("Standard").unwrap().text_height, 0.18, "the style keeps its value");
    // The list shows the overrides under the current style.
    h.get_by_label("<style overrides>");
}

#[test]
fn override_drops_a_value_set_back_to_the_styles() {
    let mut h = manager(|app| {
        app.run("dimstyle.overrides", json!({ "textHeight": 0.3, "textGap": 0.05 })).unwrap();
    });
    click(&mut h, "Override...");
    click(&mut h, "Text");
    type_into(&mut h, "0.3000", "0.18");
    click(&mut h, "OK");
    let o = h.state().session.doc().unwrap().dim_overrides();
    assert_eq!((o.get("textHeight"), o.get("textGap")), (None, Some(&json!(0.05))), "{o:?}");
}

#[test]
fn a_refused_value_keeps_the_editor_and_its_edits() {
    let mut h = manager(|_| {});
    click(&mut h, "Override...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "-1");
    click(&mut h, "OK");
    // dimstyle.overrides refuses a negative text height: the page stays, with what was typed.
    assert!(h.state().session.doc().unwrap().dim_overrides().is_empty());
    field(&h, "-1.0000");
}

#[test]
fn modify_keeps_the_editor_and_says_so_when_a_value_is_left_out() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0");
    click(&mut h, "OK");
    // `dimstyle` leaves a text height of 0 out (it must be greater than 0): the style keeps its
    // value, and the page stays with what was typed and the reason.
    assert_eq!(text_height(&h, "Standard"), 0.18);
    field(&h, "0.0000");
    h.get(by().label_contains("Ignored invalid value for: textHeight"));
    // Set right, OK takes it and goes back to the list.
    type_into(&mut h, "0.0000", "0.25");
    click(&mut h, "OK");
    assert_eq!(text_height(&h, "Standard"), 0.25);
    assert!(h.query_by_label_contains("Ignored invalid value").is_none());
}

/// The editing pages belong to the drawing they were opened on: another drawing becoming active
/// cancels them, so OK can't write the first drawing's style into the second.
#[test]
fn the_editor_is_cancelled_when_another_drawing_becomes_active() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "textHeight": 7.0 })).unwrap();
        app.run("new", json!({})).unwrap();
        app.run("dimstyle", json!({ "name": "Standard", "textHeight": 3.0 })).unwrap();
        // The manager opens on the first of the two drawings.
        app.session.active = app.session.docs.len() - 2;
    });
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    field(&h, "7.0000");
    let other = h.state().session.docs.len() - 1;
    h.state_mut().session.active = other;
    h.run_steps(4);
    assert!(h.query_by_label_contains("Modify Dimension Style:").is_none(), "the editor is cancelled");
    assert!(h.query_by_label("OK").is_none(), "no OK left to press");
    assert_eq!(text_height(&h, "Standard"), 3.0, "the second drawing keeps its own style");
}

#[test]
fn a_new_style_takes_a_name_dimstyle_takes() {
    let mut h = manager(|_| {});
    click(&mut h, "New...");
    // `~` is -DIMSTYLE Restore's "compare with".
    type_into(&mut h, "Copy of Standard", "~Plan");
    assert!(!enabled(&h, "Continue"));
}

#[test]
fn the_style_overrides_compare_with_their_style() {
    let mut h = manager(|app| {
        app.run("dimstyle.overrides", json!({ "textHeight": 0.3 })).unwrap();
    });
    click(&mut h, "<style overrides>");
    click(&mut h, "Compare...");
    // The current settings against the style they override: the one difference.
    h.get_by_label("1 differences");
}

#[test]
fn set_current_compare_and_delete() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Temp", "DIMASZ": 0.5, "current": false })).unwrap();
    });
    click(&mut h, "Temp");
    click(&mut h, "Set Current");
    assert_eq!(h.state().session.doc().unwrap().header.str("DIMSTYLE", ""), "Temp");
    // Neither the current style nor Standard can be deleted.
    assert!(!enabled(&h, "Delete"));
    click(&mut h, "Standard");
    assert!(!enabled(&h, "Delete"));
    click(&mut h, "Temp");
    click(&mut h, "Compare...");
    h.get_by_label("All properties of Temp");
    click(&mut h, "Close");
    // The current style can't be deleted; another unused one can.
    h.state_mut().run("dimstyle.current", json!({ "name": "Standard" })).unwrap();
    h.run_steps(3);
    click(&mut h, "Temp");
    click(&mut h, "Delete");
    assert!(h.state().session.doc().unwrap().dim_style("Temp").is_none());
}

/// Opens the shortcut menu of list entry `label`.
fn right_click(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get(by().label(label).role(egui::accesskit::Role::Button)).click_secondary();
    h.run_steps(3);
}

/// Clicks the enabled button `label` (the shortcut menu's, when the dialog's own is off).
fn click_enabled(h: &mut Harness<'static, CadApp>, label: &str) {
    h.get_all(by().label(label).role(egui::accesskit::Role::Button)).find(|n| !n.accesskit_node().is_disabled()).unwrap().click();
    h.run_steps(3);
}

#[test]
fn shortcut_menus_save_or_discard_overrides_and_rename() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Plan", "current": false })).unwrap();
        app.run("setvar", json!({ "name": "DIMTXT", "value": 0.3 })).unwrap();
    });
    right_click(&mut h, "<style overrides>");
    click(&mut h, "Save to current style");
    let d = h.state().session.doc().unwrap();
    assert!(d.dim_overrides().is_empty());
    assert_eq!(d.dim_style("Standard").unwrap().text_height, 0.3);
    // Deleting the overrides leaves the style as it was.
    h.state_mut().run("setvar", json!({ "name": "DIMTXT", "value": 0.5 })).unwrap();
    h.run_steps(3);
    right_click(&mut h, "<style overrides>");
    click_enabled(&mut h, "Delete");
    let d = h.state().session.doc().unwrap();
    assert!(d.dim_overrides().is_empty());
    assert_eq!(d.dim_style("Standard").unwrap().text_height, 0.3);
    right_click(&mut h, "Plan");
    click(&mut h, "Rename");
    type_into(&mut h, "Plan", "Site");
    let d = h.state().session.doc().unwrap();
    assert!(d.dim_style("Plan").is_none() && d.dim_style("Site").is_some());
    // A name another style has isn't offered: Site keeps its name.
    right_click(&mut h, "Site");
    click(&mut h, "Rename");
    type_into(&mut h, "Site", "Standard");
    assert!(!enabled(&h, "OK"));
    assert!(h.state().session.doc().unwrap().dim_style("Site").is_some());
}

#[test]
fn precision_dropdowns_follow_unit_format() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Primary Units");
    // Decimal default starts at 0.0000.
    h.get(by().label("Precision").role(egui::accesskit::Role::ComboBox).value("0.0000"));

    // Switching Dim units to Architectural immediately switches Precision to feet-inch fractions.
    h.get(by().label("Dim units").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(3);
    click(&mut h, "Architectural");
    h.get(by().label("Precision").role(egui::accesskit::Role::ComboBox).value("0'-0 1/16\"")).click();
    h.run_steps(3);
    click(&mut h, "0'-0 1/8\"");

    // Switching Angle format updates Angle precision to match.
    h.get(by().label("Angle format").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(3);
    click(&mut h, "Radians");
    h.get(by().label("Angle precision").role(egui::accesskit::Role::ComboBox).value("0r")).click();
    h.run_steps(3);
    click(&mut h, "0.00r");

    // Tolerance precision follows the primary Dim units format.
    click(&mut h, "Tolerances");
    h.get(by().label("Tolerance precision").role(egui::accesskit::Role::ComboBox).value("0'-0 1/16\""));

    // Alternate precision follows Alt format.
    click(&mut h, "Alternate Units");
    h.get(by().label("Alt format").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(3);
    click(&mut h, "Fractional");
    h.get(by().label("Alt precision").role(egui::accesskit::Role::ComboBox).value("0 1/4"));

    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!(style.linear_unit, 4);
    assert_eq!(style.decimals, 3);
    assert_eq!(style.angular_unit, 3);
    assert_eq!(style.angular_decimals, 2);
    assert_eq!(style.alt_unit, 7);
}

/// Every control of the Lines tab shows above OK without scrolling, the extension lines' under
/// the dimension line's, and they edit the style.
#[test]
fn lines_tab_shows_every_control() {
    use egui::accesskit::Role;
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    let ok = h.get(by().label("OK").role(Role::Button)).rect();
    let below = h.get_by_label("Extension lines").rect();
    let lowest = [("Ext line 1", Role::CheckBox), ("Ext line 2", Role::CheckBox), ("Length", Role::TextInput)];
    for (label, role) in lowest {
        let r = h.get(by().label(label).role(role)).rect();
        assert!(r.top() > below.bottom() && r.bottom() < ok.top(), "{label}: {r:?}, OK at {ok:?}");
    }
    let r = h.get(by().label("Dim line 2").role(Role::CheckBox)).rect();
    assert!(r.bottom() < below.top(), "{r:?}");
    h.get(by().label("Ext line 2").role(Role::CheckBox)).click();
    h.run_steps(3);
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert!(style.suppress_ext2 && !style.suppress_ext1);
}

/// Settings that do nothing with the others as they are can't be edited: the fixed length
/// without fixed-length lines, and the extension past ticks without ticks at both ends, which
/// reads 0 and keeps its value.
#[test]
fn lines_tab_turns_off_fields_without_effect() {
    use egui::accesskit::Role;
    let off = |h: &Harness<'static, CadApp>, label: &str| h.get(by().label(label).role(Role::TextInput)).accesskit_node().is_disabled();
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "DIMDLE": 0.7 })).unwrap();
    });
    click(&mut h, "Modify...");
    assert!(off(&h, "Length") && off(&h, "Extend past ticks"));
    h.get(by().label("Extend past ticks").role(Role::TextInput).value("0.0000"));
    h.get(by().label("Fixed-length extension lines").role(Role::CheckBox)).click();
    h.run_steps(3);
    assert!(!off(&h, "Length"));
    for (arrow, still_off) in [("Arrow 1", true), ("Arrow 2", false)] {
        click(&mut h, "Symbols and Arrows");
        h.get(by().label(arrow).role(Role::ComboBox)).click();
        h.run_steps(3);
        click(&mut h, "Architectural tick");
        click(&mut h, "Lines");
        assert_eq!(off(&h, "Extend past ticks"), still_off, "{arrow}");
    }
    h.get(by().label("Extend past ticks").role(Role::TextInput).value("0.7000"));
}

/// The Symbols and Arrows tab in two columns: the preview level with the first group, every
/// control above OK without scrolling.
#[test]
fn symbols_tab_has_two_columns() {
    use egui::accesskit::Role;
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Symbols and Arrows");
    let ok = h.get(by().label("OK").role(Role::Button)).rect();
    let rect = |label: &str, role: Role| h.get(by().label(label).role(role)).rect();
    let left = [
        rect("Arrow 1", Role::ComboBox),
        rect("Arrow 2", Role::ComboBox),
        rect("Leader arrow", Role::ComboBox),
        rect("Arrow size", Role::TextInput),
        rect("Mark", Role::RadioButton),
        rect("Line", Role::RadioButton),
        rect("Break size", Role::TextInput),
    ];
    let right = [
        rect("Preceding dimension text", Role::RadioButton),
        rect("Above dimension text", Role::RadioButton),
        rect("Jog angle", Role::TextInput),
        rect("Jog height factor", Role::TextInput),
    ];
    for column in [&left[..], &right[..]] {
        assert!(column.windows(2).all(|w| w[0].bottom() <= w[1].top()), "{column:?}");
        assert!(column.iter().all(|r| r.bottom() < ok.top()), "{column:?}, OK at {ok:?}");
    }
    let edge = left.iter().map(|r| r.right()).fold(0.0, f32::max);
    assert!(right.iter().all(|r| r.left() > edge), "{left:?} {right:?}");
    let mark = rect("Mark", Role::RadioButton);
    let size = rect("Center mark size", Role::TextInput);
    assert!(size.left() > mark.right() && size.y_range().contains(mark.center().y), "{mark:?} {size:?}");
}

/// The center mark's kind and size make one variable, whose sign is the kind: the size outlives
/// None and Line.
#[test]
fn symbols_tab_radio_buttons_edit_the_style() {
    use egui::accesskit::Role;
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "DIMCEN": -0.2 })).unwrap();
    });
    let radio = |h: &mut Harness<'static, CadApp>, label: &str, nth: usize| {
        h.get_all(by().label(label).role(Role::RadioButton)).nth(nth).unwrap().click();
        h.run_steps(3);
    };
    let style = |h: &Harness<'static, CadApp>| h.state().session.doc().unwrap().dim_style("Standard").unwrap().clone();
    let edit = |h: &mut Harness<'static, CadApp>| {
        click(h, "Modify...");
        click(h, "Symbols and Arrows");
    };
    edit(&mut h);
    radio(&mut h, "None", 0);
    assert!(h.get(by().label("Center mark size").role(Role::TextInput)).accesskit_node().is_disabled());
    radio(&mut h, "Mark", 0);
    type_into(&mut h, "0.2000", "0.1");
    radio(&mut h, "Line", 0);
    radio(&mut h, "Above dimension text", 0);
    click(&mut h, "OK");
    assert_eq!((style(&h).center_mark, style(&h).arc_symbol), (-0.1, 1));
    edit(&mut h);
    radio(&mut h, "None", 0);
    click(&mut h, "OK");
    assert_eq!(style(&h).center_mark, 0.0);
    // A style without marks gets some size when they are turned on.
    edit(&mut h);
    radio(&mut h, "Mark", 0);
    click(&mut h, "OK");
    assert!(style(&h).center_mark > 0.0);
}

/// A style with a tick size shows the oblique strokes it draws, and picking an arrowhead for one
/// end replaces them there only.
#[test]
fn picking_an_arrowhead_replaces_ticks() {
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "DIMTSZ": 0.1 })).unwrap();
    });
    click(&mut h, "Modify...");
    click(&mut h, "Symbols and Arrows");
    h.get(by().label("Arrow 1").role(egui::accesskit::Role::ComboBox).value("Oblique"));
    choose(&mut h, "Arrow 1", 0, "Dot");
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!((style.tick_size, style.arrow_block1.as_str(), style.arrow_block2.as_str()), (0.0, "_DOT", "_OBLIQUE"));
}

/// The Text tab in two columns, every control above OK without scrolling, editing the style: the
/// frame is the offset's sign, which the offset's field neither shows nor changes.
#[test]
fn text_tab_edits_the_style() {
    use cadcraft_engine::doc::color::Color;
    use egui::accesskit::Role;
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    let ok = h.get(by().label("OK").role(Role::Button)).rect();
    let rect = |label: &str, role: Role| h.get(by().label(label).role(role)).rect();
    let left = [
        rect("Text style", Role::ComboBox),
        rect("Text color", Role::ComboBox),
        rect("Fill color", Role::ComboBox),
        rect("Text height", Role::TextInput),
        rect("Fraction height scale", Role::TextInput),
        rect("Draw frame around text", Role::CheckBox),
        rect("Vertical", Role::ComboBox),
        rect("Horizontal", Role::ComboBox),
        rect("Offset from dim line", Role::TextInput),
    ];
    let right = ["Horizontal", "Aligned with dimension line", "ISO standard"].map(|l| rect(l, Role::RadioButton));
    for column in [&left[..], &right[..]] {
        assert!(column.windows(2).all(|w| w[0].bottom() <= w[1].top()), "{column:?}");
        assert!(column.iter().all(|r| r.bottom() < ok.top()), "{column:?}, OK at {ok:?}");
    }
    assert!(left.iter().all(|l| right.iter().all(|r| l.right() < r.left())), "{left:?} {right:?}");

    choose(&mut h, "Fill color", 0, "Green");
    h.get(by().label("Draw frame around text").role(Role::CheckBox)).click();
    h.run_steps(3);
    type_into(&mut h, "0.0900", "0.2");
    field(&h, "0.2000");
    h.get(by().label("ISO standard").role(Role::RadioButton)).click();
    h.run_steps(3);
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap().clone();
    assert_eq!((style.text_fill, style.text_fill_color, style.text_gap), (2, Color::Index(3), -0.2));
    assert!(!style.text_inside_horizontal && style.text_outside_horizontal);

    click(&mut h, "Modify...");
    choose(&mut h, "Fill color", 0, "None");
    h.get(by().label("Draw frame around text").role(Role::CheckBox)).click();
    h.run_steps(3);
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!((style.text_fill, style.text_gap), (0, 0.2));
}

/// The Fit tab in two columns that end level, every control above OK without scrolling.
#[test]
fn fit_tab_has_two_columns() {
    use egui::accesskit::Role;
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    click(&mut h, "Fit");
    let ok = h.get(by().label("OK").role(Role::Button)).rect();
    let rect = |label: &str, role: Role| h.get(by().label(label).role(role)).rect();
    let left = [
        rect("Either text or arrows (best fit)", Role::RadioButton),
        rect("Arrows", Role::RadioButton),
        rect("Text", Role::RadioButton),
        rect("Both text and arrows", Role::RadioButton),
        rect("Always keep text between ext lines", Role::RadioButton),
        rect("Suppress arrows if they don't fit inside extension lines", Role::CheckBox),
        rect("Beside the dimension line", Role::RadioButton),
        rect("Over dimension line, with leader", Role::RadioButton),
        rect("Over dimension line, without leader", Role::RadioButton),
    ];
    let right = [
        rect("Annotative", Role::CheckBox),
        rect("Scale dimensions to layout", Role::RadioButton),
        rect("Use overall scale of:", Role::RadioButton),
        rect("Place text manually", Role::CheckBox),
        rect("Draw dim line between ext lines", Role::CheckBox),
    ];
    for column in [&left[..], &right[..]] {
        assert!(column.windows(2).all(|w| w[0].bottom() <= w[1].top()), "{column:?}");
        assert!(column.iter().all(|r| r.bottom() < ok.top()), "{column:?}, OK at {ok:?}");
    }
    assert!(left.iter().all(|l| right.iter().all(|r| l.right() < r.left())), "{left:?} {right:?}");
    let scale = rect("Overall scale", Role::TextInput);
    assert!(scale.left() > right[2].right() && scale.y_range().contains(right[2].center().y), "{scale:?} {right:?}");
}

/// One choice makes two variables of the fit, and the overall scale outlives the layout's.
#[test]
fn fit_tab_edits_the_style() {
    use egui::accesskit::Role;
    let mut h = manager(|app| {
        app.run("dimstyle", json!({ "name": "Standard", "DIMSCALE": 4, "DIMATFIT": 2 })).unwrap();
    });
    let pick = |h: &mut Harness<'static, CadApp>, label: &str, role: Role| {
        h.get(by().label(label).role(role)).click();
        h.run_steps(3);
    };
    let style = |h: &Harness<'static, CadApp>| h.state().session.doc().unwrap().dim_style("Standard").unwrap().clone();
    let off = |h: &Harness<'static, CadApp>, label: &str, role: Role| h.get(by().label(label).role(role)).accesskit_node().is_disabled();
    click(&mut h, "Modify...");
    click(&mut h, "Fit");
    pick(&mut h, "Always keep text between ext lines", Role::RadioButton);
    for label in ["Suppress arrows if they don't fit inside extension lines", "Place text manually", "Draw dim line between ext lines"] {
        pick(&mut h, label, Role::CheckBox);
    }
    pick(&mut h, "Over dimension line, with leader", Role::RadioButton);
    pick(&mut h, "Scale dimensions to layout", Role::RadioButton);
    assert!(off(&h, "Overall scale", Role::TextInput));
    click(&mut h, "OK");
    let st = style(&h);
    assert!(st.text_inside && st.suppress_outside_arrows && st.user_positioned_text && st.force_line_inside);
    assert_eq!((st.text_move, st.scale), (1, 0.0));

    click(&mut h, "Modify...");
    pick(&mut h, "Arrows", Role::RadioButton);
    pick(&mut h, "Use overall scale of:", Role::RadioButton);
    type_into(&mut h, "1", "2.5");
    pick(&mut h, "Scale dimensions to layout", Role::RadioButton);
    pick(&mut h, "Use overall scale of:", Role::RadioButton);
    pick(&mut h, "Annotative", Role::CheckBox);
    assert!(off(&h, "Use overall scale of:", Role::RadioButton) && off(&h, "Overall scale", Role::TextInput));
    click(&mut h, "OK");
    let st = style(&h);
    assert_eq!((st.text_inside, st.fit, st.scale, st.annotative), (false, 1, 2.5, true));
}

/// Overrides take the manual text place, which the list then tells, but not Annotative.
#[test]
fn fit_tab_edits_the_overrides() {
    use egui::accesskit::Role;
    let mut h = manager(|_| {});
    click(&mut h, "Override...");
    click(&mut h, "Fit");
    assert!(h.get(by().label("Annotative").role(Role::CheckBox)).accesskit_node().is_disabled());
    h.get(by().label("Place text manually").role(Role::CheckBox)).click();
    h.run_steps(3);
    click(&mut h, "OK");
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.dim_overrides().get("userPositionedText"), Some(&json!(true)));
    h.get(by().label_contains("Place text manually"));
}

/// A font with a box for each of the characters from the point to 9, which dimensions are made of.
fn register_font(file: &str, family: &str) {
    let square = |_| sfnt::glyph(&[vec![(50, 0), (50, 700), (450, 700), (450, 0)]]);
    let glyphs: Vec<sfnt::Glyph> = std::iter::once(sfnt::notdef()).chain((0x2E..=0x39).map(square)).collect();
    let bytes = sfnt::bytes(&sfnt::Sfnt {
        glyphs: &glyphs,
        cmap: &[(0x2E, 0x39, 1 - 0x2E)],
        advance: 500,
        lsb: 50,
        metrics: glyphs.len(),
        fs_type: 0,
        ink_box: [50, 0, 450, 700],
        family: Some(family),
    });
    cadcraft_fonts::ttf::register(file, bytes);
}

/// The button beside the text style opens its styles over the editor, which takes no input
/// meanwhile and keeps its edits; the font applied there is the one dimensions are drawn in.
#[test]
fn a_font_picked_in_the_text_styles_changes_the_dimensions() {
    use egui::accesskit::Role;
    register_font("cadcraft-dimension-test.ttf", "CADCraft Dimension Test");
    let in_font = |h: &Harness<'static, CadApp>| {
        let d = h.state().session.doc().unwrap();
        let dims = d.model.iter().filter_map(|e| match &e.kind {
            cadcraft_engine::doc::EntityKind::Dimension(dm) => Some(!cadcraft_engine::render::dimension_in(d, dm).text_runs.is_empty()),
            _ => None,
        });
        dims.collect::<Vec<_>>()
    };
    let mut h = manager(|app| {
        app.run("style", json!({ "name": "Notes", "current": false })).unwrap();
        app.run("dimstyle", json!({ "name": "Standard", "textStyle": "Notes" })).unwrap();
        app.run("dimlinear", json!({ "p1": [0, 0], "p2": [5, 0], "at": [2, 2] })).unwrap();
    });
    assert_eq!(in_font(&h), [false]);
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    type_into(&mut h, "0.1800", "0.25");
    click(&mut h, "... Text Style");
    assert!(!h.state().ui.docking.layout().contains(&cadcraft_ui_egui::docking::Panel::TextStyles), "a window, not the panel");
    // The editor under it takes no clicks.
    h.get(by().label("Fit").role(Role::Button)).click();
    h.run_steps(3);
    field(&h, "0.2500");
    h.get(by().label("Font Name").role(Role::ComboBox)).click();
    h.run_steps(3);
    type_into(&mut h, "", "dimension test");
    click(&mut h, "CADCraft Dimension Test");
    // The OK beside Apply, not the editor's.
    let apply = h.get_by_label("Apply").rect();
    let level = |r: egui::Rect| (r.center().y - apply.center().y).abs() < 1.0;
    h.get_all(by().label("OK").role(Role::Button)).find(|n| level(n.rect())).unwrap().click();
    h.run_steps(4);
    assert!(h.query_by_label("Font Name").is_none(), "closed");
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.text_style("Notes").unwrap().font, "cadcraft-dimension-test.ttf", "the dimension style's own text style");
    assert_eq!(in_font(&h), [true]);
    field(&h, "0.2500");
    click(&mut h, "OK");
    assert_eq!(text_height(&h, "Standard"), 0.25);
}

/// Opens the `nth` drop-down `label` of the Lines tab (0 dimension lines, 1 extension lines) and
/// clicks `choice`.
fn choose(h: &mut Harness<'static, CadApp>, label: &str, nth: usize, choice: &str) {
    h.get_all(by().label(label).role(egui::accesskit::Role::ComboBox)).nth(nth).unwrap().click();
    h.run_steps(3);
    click(h, choice);
}

/// The color drop-downs set a listed color, or one of the palette Select color opens.
#[test]
fn colors_come_from_the_list_or_the_palette() {
    use cadcraft_engine::doc::color::Color;
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    choose(&mut h, "Color", 0, "Red");
    choose(&mut h, "Color", 1, "Select color...");
    click(&mut h, "Index color: 030");
    assert!(h.query_by_label("Index color: 030").is_none(), "the palette closes");
    let shown = |nth: usize| h.get_all(by().label("Color").role(egui::accesskit::Role::ComboBox)).nth(nth).unwrap().value();
    assert_eq!((shown(0), shown(1)), (Some(Color::Index(1).name()), Some(Color::Index(30).name())));
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!((style.dim_line_color, style.ext_line_color), (Color::Index(1), Color::Index(30)));
}

/// The lineweight drop-downs set the dimension lines' and the extension lines' own weights.
#[test]
fn lineweights_come_from_the_list() {
    let mut h = manager(|_| {});
    click(&mut h, "Modify...");
    choose(&mut h, "Lineweight", 0, "0.30 mm");
    choose(&mut h, "Lineweight", 1, "ByLayer");
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!((style.dim_lineweight, style.ext_lineweight), (30, -1));
}

/// The linetype drop-downs offer ByBlock, ByLayer and the loaded linetypes, one per line.
#[test]
fn linetypes_come_from_the_drawing() {
    let mut h = manager(load_linetypes);
    click(&mut h, "Modify...");
    choose(&mut h, "Linetype", 0, "CENTER");
    choose(&mut h, "Ext line 1 linetype", 0, "ByLayer");
    choose(&mut h, "Ext line 2 linetype", 0, "DASHED");
    choose(&mut h, "Ext line 2 linetype", 0, "ByBlock");
    click(&mut h, "OK");
    let style = h.state().session.doc().unwrap().dim_style("Standard").unwrap();
    assert_eq!((style.dim_linetype.as_str(), style.ext_linetype1.as_str(), style.ext_linetype2.as_str()), ("CENTER", "ByLayer", ""));
}

fn load_linetypes(app: &mut CadApp) {
    let d = app.session.doc_mut().unwrap();
    d.linetypes.extend(cadcraft_engine::doc::library::standard_linetypes());
}

/// With `CADCRAFT_DIMSTYLE_SHOTS=<directory>`, pictures of the manager's pages to look at.
#[test]
fn pictures_of_the_pages() {
    let Some(directory) = std::env::var_os("CADCRAFT_DIMSTYLE_SHOTS").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let setup = |app: &mut CadApp| {
        app.run("dimstyle", json!({ "name": "Plan", "DIMTXT": 0.25, "DIMBLK": "_ARCHTICK", "current": false })).unwrap();
        app.run("setvar", json!({ "name": "DIMDEC", "value": 2 })).unwrap();
    };
    let shots: [(&str, &[&str]); 10] = [
        ("dimstyle-list.png", &[]),
        ("dimstyle-overrides.png", &["<style overrides>"]),
        ("dimstyle-new.png", &["New..."]),
        ("dimstyle-lines.png", &["Modify..."]),
        ("dimstyle-symbols.png", &["Modify...", "Symbols and Arrows"]),
        ("dimstyle-text.png", &["Modify...", "Text"]),
        ("dimstyle-fit.png", &["Modify...", "Fit"]),
        ("dimstyle-units.png", &["Modify...", "Primary Units"]),
        ("dimstyle-tolerances.png", &["Override...", "Tolerances"]),
        ("dimstyle-compare.png", &["Plan", "Compare..."]),
    ];
    for (name, clicks) in shots {
        let mut h = harness(setup, true);
        for c in clicks {
            click(&mut h, c);
        }
        h.run_steps(2);
        h.render().unwrap().save(directory.join(name)).unwrap();
    }
    // The color list open, and the palette, with the preview in the colors chosen.
    let mut h = harness(setup, true);
    click(&mut h, "Modify...");
    choose(&mut h, "Color", 0, "Red");
    h.get_all(by().label("Color").role(egui::accesskit::Role::ComboBox)).next().unwrap().click();
    h.run_steps(4);
    h.render().unwrap().save(directory.join("dimstyle-color-list.png")).unwrap();
    h.key_press(Key::Escape);
    h.run_steps(3);
    choose(&mut h, "Color", 1, "Green");
    choose(&mut h, "Color", 1, "Select color...");
    h.render().unwrap().save(directory.join("dimstyle-color-palette.png")).unwrap();
    // The lineweight list open, with the preview's lines at the weights chosen.
    let mut h = harness(setup_heavy, true);
    click(&mut h, "Modify...");
    h.get_all(by().label("Lineweight").role(egui::accesskit::Role::ComboBox)).next().unwrap().click();
    h.run_steps(4);
    h.render().unwrap().save(directory.join("dimstyle-lineweight-list.png")).unwrap();
    h.get_by_label("2.11 mm").scroll_to_me();
    h.run_steps(30);
    h.render().unwrap().save(directory.join("dimstyle-lineweight-heavy.png")).unwrap();
    // The text styles over the editor, their font list open, and the font applied.
    let mut h = harness(setup, true);
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    click(&mut h, "... Text Style");
    h.run_steps(4);
    h.render().unwrap().save(directory.join("dimstyle-text-styles.png")).unwrap();
    h.get(by().label("Font Name").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(4);
    h.render().unwrap().save(directory.join("dimstyle-font-list.png")).unwrap();
    if h.query(by().label("DejaVu Serif").role(egui::accesskit::Role::Button)).is_some() {
        type_into(&mut h, "", "dejavu serif");
        click(&mut h, "DejaVu Serif");
        h.render().unwrap().save(directory.join("dimstyle-font-picked.png")).unwrap();
        click(&mut h, "Apply");
        click(&mut h, "Close");
        h.run_steps(4);
        h.render().unwrap().save(directory.join("dimstyle-font-applied.png")).unwrap();
    }
    // The fill color list open, with a frame.
    let mut h = harness(setup, true);
    click(&mut h, "Modify...");
    click(&mut h, "Text");
    h.get(by().label("Draw frame around text").role(egui::accesskit::Role::CheckBox)).click();
    choose(&mut h, "Fill color", 0, "Blue");
    h.render().unwrap().save(directory.join("dimstyle-text-framed.png")).unwrap();
    h.get(by().label("Fill color").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(4);
    h.render().unwrap().save(directory.join("dimstyle-fill-list.png")).unwrap();
    // The arrowhead list open, its first and its last shapes.
    let mut h = harness(setup, true);
    click(&mut h, "Modify...");
    click(&mut h, "Symbols and Arrows");
    choose(&mut h, "Arrow 2", 0, "Architectural tick");
    choose(&mut h, "Leader arrow", 0, "Dot");
    h.get(by().label("Arrow 1").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(4);
    h.render().unwrap().save(directory.join("dimstyle-arrow-list.png")).unwrap();
    h.get(by().label("Integral").role(egui::accesskit::Role::Button)).scroll_to_me();
    h.run_steps(30);
    h.render().unwrap().save(directory.join("dimstyle-arrow-list-end.png")).unwrap();
    // The linetype list open, with the preview's lines in the patterns chosen.
    let mut h = harness(load_linetypes, true);
    click(&mut h, "Modify...");
    choose(&mut h, "Linetype", 0, "CENTER");
    choose(&mut h, "Ext line 1 linetype", 0, "DASHED");
    h.get(by().label("Ext line 2 linetype").role(egui::accesskit::Role::ComboBox)).click();
    h.run_steps(4);
    h.render().unwrap().save(directory.join("dimstyle-linetype-list.png")).unwrap();
}

fn setup_heavy(app: &mut CadApp) {
    app.run("dimstyle", json!({ "name": "Standard", "DIMLWD": 100, "DIMLWE": 50 })).unwrap();
}
