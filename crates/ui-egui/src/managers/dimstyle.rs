//! The Dimension Style Manager (DIMSTYLE): the drawing's dimension styles with a preview, Set
//! Current, New, Modify, Override, Compare, Rename and Delete. Modify, Override and New edit every
//! style variable in AutoCAD's tabs (Lines, Symbols and Arrows, Text, Fit, Primary Units,
//! Alternate Units, Tolerances), from the engine's table of dimension properties; the preview
//! draws sample dimensions with the settings being edited.

use std::hash::{Hash, Hasher};

use cadcraft_color::Color;
use cadcraft_engine::doc::{DimStyle, Drawing, EntityKind, Lineweight};
use cadcraft_engine::properties::{Choice, DIM_PROPS, DimProp, DimPropKind, dim_options, dim_prop, dim_value, join_post, split_post};
use cadcraft_geom::Vec2;
use cadcraft_render::{Arrowhead, arrowhead};
use egui::{RichText, vec2};
use serde_json::{Map, Value, json};

use super::textstyle;
use crate::CadApp;
use crate::parametric::expr_field;
use crate::theme::Tokens;

/// The current style's overrides in the list.
const OVERRIDES: &str = "<style overrides>";
const STATE: &str = "dimstyle_manager";
/// The editing tabs, in AutoCAD's order.
const TABS: usize = 7;

fn tab_label(i: usize) -> &'static str {
    match i {
        0 => crate::tl!("Lines"),
        1 => crate::tl!("Symbols and Arrows"),
        2 => crate::tl!("Text"),
        3 => crate::tl!("Fit"),
        4 => crate::tl!("Primary Units"),
        5 => crate::tl!("Alternate Units"),
        _ => crate::tl!("Tolerances"),
    }
}

#[derive(Clone, Default, PartialEq)]
enum Page {
    #[default]
    List,
    New,
    Edit,
    Compare,
}

/// What the editing pages change: an existing style, the current style's overrides, or a style
/// being created.
#[derive(Clone, Default, PartialEq)]
enum Target {
    #[default]
    Modify,
    Override,
    Create,
}

#[derive(Clone, Default)]
struct State {
    page: Page,
    /// The style chosen in the list, or [`OVERRIDES`].
    selected: String,
    in_use_only: bool,
    new_name: String,
    start_with: String,
    new_annotative: bool,
    /// The style the editing pages show, its settings as edited, and what OK does with them.
    editing: String,
    target: Target,
    values: Map<String, Value>,
    original: Map<String, Value>,
    /// The size a center mark gets when it is turned on again.
    center_size: f64,
    /// The overall scale used again when dimensions stop scaling to the layout (DIMSCALE 0).
    overall_scale: f64,
    /// The text styles are open over the editing page.
    text_styles: bool,
    tab: usize,
    compare_with: String,
    /// (style, new name) while renaming.
    renaming: Option<(String, String)>,
    /// OK was clicked on an editing page: the entry the list chooses once its commands succeed
    /// (a refused value keeps the page open with every edit).
    after_ok: Option<String>,
    /// Why OK's command refused the edits, or left a value out, shown on the editing page.
    error: Option<String>,
    /// The drawing the pages were opened on ([`cadcraft_engine::DocState::uid`]).
    doc: u64,
}

/// The tab a variable is edited on, of those that list their variables (the first four lay
/// out their own).
fn tab_of(p: &DimProp) -> usize {
    match p.group {
        "Primary Units" => 4,
        "Alternate Units" => 5,
        "Tolerances" => 6,
        _ => 0,
    }
}

fn style_json(st: &DimStyle) -> Map<String, Value> {
    match serde_json::to_value(st) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn from_json(m: &Map<String, Value>) -> DimStyle {
    serde_json::from_value(Value::Object(m.clone())).unwrap_or_default()
}

/// Names of the dimension styles some dimension (or leader) uses.
fn in_use(d: &Drawing) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    for st in stores {
        for e in st.iter() {
            let name = match &e.kind {
                EntityKind::Dimension(dm) => &dm.style,
                EntityKind::Leader(l) => &l.style,
                EntityKind::Tolerance(t) => &t.style,
                _ => continue,
            };
            if !out.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                out.push(name.clone());
            }
        }
    }
    out
}

/// Whether the text styles are open over this dialog: they have one draft, edited in one place.
pub(super) fn edits_text_styles(app: &CadApp, ctx: &egui::Context) -> bool {
    app.ui.dialog.as_deref() == Some("dimstyle") && super::temp::<State>(ctx, STATE).is_some_and(|st| st.text_styles)
}

pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> super::Action {
    let Ok(d) = app.session.doc() else {
        super::no_drawing(ctx, crate::tl!("Dimension Style Manager"), open);
        return None;
    };
    let mut st: State = super::temp(ctx, STATE).unwrap_or_default();
    // A page left open while another drawing became active (its file tab) is cancelled, back to
    // the list: its values are the first drawing's, and OK would write them into this one.
    let uid = app.session.state().map_or(0, |s| s.uid);
    if st.page != Page::List && st.doc != uid {
        st = State::default();
    }
    st.doc = uid;
    let current = d.header.str("DIMSTYLE", "Standard");
    let overrides = d.dim_overrides();
    let valid = |n: &str| n == OVERRIDES && !overrides.is_empty() || d.dim_style(n).is_some();
    if !valid(&st.selected) {
        st.selected = current.clone();
    }
    let mut actions: Vec<(&'static str, Value)> = Vec::new();
    // Asked to close from outside (⌘W): the text styles close first.
    let mut text_styles_open = if st.text_styles { std::mem::replace(open, true) } else { true };
    let title = match (&st.page, &st.target) {
        (Page::List, _) => crate::tl!("Dimension Style Manager").to_string(),
        (Page::New, _) => crate::tl!("Create New Dimension Style").to_string(),
        (Page::Edit, Target::Modify) => crate::tf!("Modify Dimension Style: {style}", style = st.editing),
        (Page::Edit, Target::Override) => crate::tf!("Override Current Style: {style}", style = st.editing),
        (Page::Edit, Target::Create) => crate::tf!("New Dimension Style: {style}", style = st.editing),
        (Page::Compare, _) => crate::tl!("Compare Dimension Styles").to_string(),
    };
    egui::Window::new(title).id(egui::Id::unique(STATE)).open(open).default_size(vec2(720.0, 480.0)).resizable(true).collapsible(false).show(
        ctx,
        |ui| match st.page {
            Page::List => list_page(ui, d, &mut st, &current, &overrides, &mut actions),
            Page::New => new_page(ui, d, &mut st),
            Page::Edit => edit_page(ui, d, &mut st, &mut actions),
            Page::Compare => compare_page(ui, d, &mut st, &current, &overrides),
        },
    );
    if st.text_styles {
        // Over this window, which keeps its edits and takes no input meanwhile. What is applied
        // there shows in the preview here at once.
        textstyle::dialog(app, ctx, &mut text_styles_open);
        if text_styles_open {
            let layer = textstyle::window_layer();
            ctx.move_to_top(layer);
            ctx.memory_mut(|m| m.set_modal_layer(layer));
        }
        st.text_styles = text_styles_open;
    }
    // Errors are echoed on the command line by `run`; a failed step stops the rest. A value the
    // command left out (`ignored`, such as a text height of 0) counts as refused too, so the page
    // stays open with the edits and says which values were not taken.
    let mut ok = true;
    for (cmd, p) in actions {
        match app.run(cmd, p) {
            Ok(r) => {
                if let Some(m) = left_out(&r) {
                    st.error = Some(m);
                    ok = false;
                    break;
                }
            }
            Err(e) => {
                st.error = Some(e);
                ok = false;
                break;
            }
        }
    }
    if let Some(selected) = st.after_ok.take()
        && ok
    {
        st.selected = selected;
        st.page = Page::List;
        st.error = None;
    }
    // Closed (the title bar's X), it opens on the list next time, not on a page left open.
    super::set_temp(ctx, STATE, if *open { st } else { State::default() });
    None
}

/// The message of a result that left some values out (`ignored`), as `dimstyle` reports them;
/// the variables' names when the command gave no message.
fn left_out(r: &Value) -> Option<String> {
    let ignored = r.get("ignored").and_then(Value::as_array).filter(|a| !a.is_empty())?;
    Some(
        r.get("message")
            .and_then(Value::as_str)
            .map_or_else(|| ignored.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "), str::to_string),
    )
}

fn list_page(
    ui: &mut egui::Ui,
    d: &Drawing,
    st: &mut State,
    current: &str,
    overrides: &Map<String, Value>,
    actions: &mut Vec<(&'static str, Value)>,
) {
    let t = Tokens::get();
    ui.label(RichText::new(crate::tf!("Current dimension style: {style}", style = current)).color(t.text_dim));
    ui.add_space(4.0);
    let used = in_use(d);
    ui.horizontal_top(|ui| {
        // The styles, the current style's overrides under it.
        ui.vertical(|ui| {
            ui.set_width(190.0);
            ui.label(RichText::new(crate::tl!("Styles")).strong());
            egui::Frame::group(ui.style()).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("dimstyle_list").max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                    for s in &d.dim_styles {
                        if st.in_use_only && !used.iter().any(|n| n.eq_ignore_ascii_case(&s.name)) && !s.name.eq_ignore_ascii_case(current) {
                            continue;
                        }
                        let mut label = RichText::new(&s.name);
                        if s.name.eq_ignore_ascii_case(current) {
                            label = label.strong();
                        }
                        let resp = ui.selectable_label(st.selected == s.name, label);
                        if resp.clicked() {
                            st.selected = s.name.clone();
                        }
                        resp.context_menu(|ui| {
                            if ui.add_enabled(!s.name.eq_ignore_ascii_case(current), egui::Button::new(crate::tl!("Set Current"))).clicked() {
                                actions.push(("dimstyle.current", json!({ "name": s.name })));
                                ui.close();
                            }
                            if ui.button(crate::tl!("Rename")).clicked() {
                                st.renaming = Some((s.name.clone(), s.name.clone()));
                                ui.close();
                            }
                            if ui.add_enabled(deletable(&s.name, current, &used), egui::Button::new(crate::tl!("Delete"))).clicked() {
                                actions.push(("dimstyle.delete", json!({ "name": s.name })));
                                ui.close();
                            }
                        });
                        if s.name.eq_ignore_ascii_case(current) && !overrides.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(14.0);
                                let resp = ui.selectable_label(st.selected == OVERRIDES, crate::tl!("<style overrides>"));
                                if resp.clicked() {
                                    st.selected = OVERRIDES.into();
                                }
                                resp.context_menu(|ui| {
                                    if ui.button(crate::tl!("Save to current style")).clicked() {
                                        let mut p = overrides.clone();
                                        p.insert("name".into(), json!(current));
                                        actions.push(("dimstyle", Value::Object(p)));
                                        ui.close();
                                    }
                                    if ui.button(crate::tl!("Delete")).clicked() {
                                        actions.push(("dimstyle.current", json!({ "name": current })));
                                        ui.close();
                                    }
                                });
                            });
                        }
                    }
                });
            });
            let filter = egui::ComboBox::from_id_salt("dimstyle_list_filter")
                .selected_text(if st.in_use_only { crate::tl!("Styles in use") } else { crate::tl!("All styles") })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.in_use_only, false, crate::tl!("All styles"));
                    ui.selectable_value(&mut st.in_use_only, true, crate::tl!("Styles in use"));
                });
            filter.response.accessible_name(crate::tl!("List"));
            if let Some((from, to)) = &mut st.renaming {
                let from = from.clone();
                let mut done = false;
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(to).desired_width(120.0)).accessible_name(crate::tl!("Name"));
                    let name = to.trim().to_string();
                    // Only a name the rename takes: a refused one would leave the list on another
                    // style (one already called that).
                    let usable = !bad_name(&name) && d.dim_style(&name).is_none_or(|s| s.name.eq_ignore_ascii_case(&from));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.add_enabled(usable, egui::Button::new(crate::tl!("OK"))).clicked() || enter && usable {
                        if name != from {
                            actions.push(("dimstyle.rename", json!({ "from": from, "to": name })));
                            if st.selected == from {
                                st.selected = name;
                            }
                        }
                        done = true;
                    }
                });
                if done {
                    st.renaming = None;
                }
            }
        });
        // The preview and description of the chosen style.
        ui.vertical(|ui| {
            let shown = if st.selected == OVERRIDES {
                d.dim_style(current).cloned().unwrap_or_default().with_overrides(overrides)
            } else {
                d.dim_style(&st.selected).cloned().unwrap_or_default()
            };
            let label = if st.selected == OVERRIDES {
                crate::tf!("Preview of: {style} (overrides)", style = current)
            } else {
                crate::tf!("Preview of: {style}", style = st.selected)
            };
            ui.label(RichText::new(label).strong());
            preview(ui, d, &shown, vec2(320.0, 240.0));
            ui.label(RichText::new(crate::tl!("Description")).strong());
            ui.label(description(d, &st.selected, current, overrides));
        });
        // The buttons.
        ui.vertical(|ui| {
            let w = vec2(110.0, 22.0);
            let is_style = st.selected != OVERRIDES;
            if ui
                .add_enabled(is_style && !st.selected.eq_ignore_ascii_case(current), egui::Button::new(crate::tl!("Set Current")).min_size(w))
                .clicked()
            {
                actions.push(("dimstyle.current", json!({ "name": st.selected })));
            }
            if ui.add(egui::Button::new(crate::tl!("New...")).min_size(w)).clicked() {
                st.start_with = if is_style { st.selected.clone() } else { current.to_string() };
                st.new_name = new_name(d, &st.start_with);
                st.new_annotative = d.dim_style(&st.start_with).is_some_and(|s| s.annotative);
                st.page = Page::New;
            }
            if ui.add_enabled(is_style, egui::Button::new(crate::tl!("Modify...")).min_size(w)).clicked()
                && let Some(s) = d.dim_style(&st.selected)
            {
                start_edit(st, s.name.clone(), Target::Modify, style_json(s));
            }
            if ui.add(egui::Button::new(crate::tl!("Override...")).min_size(w)).clicked()
                && let Some(s) = d.dim_style(current)
            {
                // The current settings: the style with the overrides it already has.
                start_edit(st, s.name.clone(), Target::Override, style_json(&s.with_overrides(overrides)));
                st.original = style_json(s);
            }
            if ui.add(egui::Button::new(crate::tl!("Compare...")).min_size(w)).clicked() {
                st.compare_with = current.to_string();
                st.page = Page::Compare;
            }
            if ui.add_enabled(is_style && deletable(&st.selected, current, &used), egui::Button::new(crate::tl!("Delete")).min_size(w)).clicked() {
                actions.push(("dimstyle.delete", json!({ "name": st.selected })));
            }
        });
    });
}

/// A name no new dimension style can have: the engine's rule (-DIMSTYLE's; `~` is its Restore's
/// "compare with").
fn bad_name(name: &str) -> bool {
    !cadcraft_engine::cmd::usable_dim_style_name(name)
}

/// Whether style `name` can be deleted: not Standard, the current style or a style in use.
fn deletable(name: &str, current: &str, used: &[String]) -> bool {
    !name.eq_ignore_ascii_case("Standard") && !name.eq_ignore_ascii_case(current) && !used.iter().any(|n| n.eq_ignore_ascii_case(name))
}

fn start_edit(st: &mut State, name: String, target: Target, values: Map<String, Value>) {
    st.editing = name;
    st.target = target;
    st.original = values.clone();
    let number = |field: &str| values.get(field).and_then(Value::as_f64).map(f64::abs).filter(|v| *v > 0.0);
    // Without a mark, half an arrowhead, as in the default style.
    st.center_size = number("centerMark").or_else(|| number("arrowSize").map(|a| a / 2.0)).unwrap_or(DimStyle::default().center_mark);
    st.overall_scale = number("scale").unwrap_or(1.0);
    st.values = values;
    st.page = Page::Edit;
}

/// "Copy of <style>", numbered when that is taken.
fn new_name(d: &Drawing, base: &str) -> String {
    let first = format!("Copy of {base}");
    (1..1000).map(|i| if i == 1 { first.clone() } else { format!("{first} ({i})") }).find(|n| d.dim_style(n).is_none()).unwrap_or(first)
}

/// The chosen style's description: its name, or the current style and what its overrides change.
fn description(d: &Drawing, selected: &str, current: &str, overrides: &Map<String, Value>) -> String {
    if selected != OVERRIDES {
        let anno = if d.dim_style(selected).is_some_and(|s| s.annotative) { crate::tl!("Annotative").to_string() } else { String::new() };
        return [selected.to_string(), anno].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
    }
    let base = d.dim_style(current).cloned().unwrap_or_default();
    let mut parts = vec![current.to_string()];
    let values = Value::Object(style_json(&base.with_overrides(overrides)));
    for p in DIM_PROPS.iter().filter(|p| overrides.contains_key(p.field)) {
        parts.push(format!("{} = {}", crate::i18n::t(p.label), shown(p, &values)));
    }
    parts.join(" + ")
}

/// `p` of a style's `values` as the dialog shows it: a choice's label (a precision formatted for
/// its unit type, an arrowhead by name), a color's name, Yes or No.
fn shown(p: &DimProp, values: &Value) -> String {
    let v = dim_value(p, values);
    if let Some(o) = dim_options(p, values).into_iter().find(|o| o.value == v) {
        return if p.kind == DimPropKind::Precision { o.label } else { crate::i18n::t(&o.label).to_string() };
    }
    match v {
        Value::String(s) => crate::i18n::t(&s).to_string(),
        Value::Bool(b) => crate::i18n::t(if b { "Yes" } else { "No" }).to_string(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

fn new_page(ui: &mut egui::Ui, d: &Drawing, st: &mut State) {
    egui::Grid::new("dimstyle_new").num_columns(2).spacing(vec2(10.0, 8.0)).show(ui, |ui| {
        let name_label = ui.label(crate::tl!("New style name"));
        ui.add(egui::TextEdit::singleline(&mut st.new_name).desired_width(220.0)).labelled_by(name_label.id);
        ui.end_row();
        let start_label = ui.label(crate::tl!("Start with"));
        let start = egui::ComboBox::from_id_salt("dimstyle_start_with").selected_text(st.start_with.clone()).width(220.0).show_ui(ui, |ui| {
            for s in &d.dim_styles {
                ui.selectable_value(&mut st.start_with, s.name.clone(), &s.name);
            }
        });
        start.response.labelled_by(start_label.id);
        ui.end_row();
        ui.label("");
        ui.checkbox(&mut st.new_annotative, crate::tl!("Annotative"));
        ui.end_row();
    });
    let name = st.new_name.trim().to_string();
    let taken = d.dim_style(&name).is_some();
    if taken {
        ui.label(RichText::new(crate::tl!("A dimension style with this name already exists.")).color(Tokens::get().text_dim));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.add_enabled(!bad_name(&name) && !taken, egui::Button::new(crate::tl!("Continue"))).clicked() {
            let mut values = d.dim_style(&st.start_with).map(style_json).unwrap_or_default();
            values.insert("name".into(), json!(name));
            values.insert("annotative".into(), json!(st.new_annotative));
            start_edit(st, name, Target::Create, values);
        }
        if ui.button(crate::tl!("Cancel")).clicked() {
            st.page = Page::List;
            st.error = None;
        }
    });
}

fn edit_page(ui: &mut egui::Ui, d: &Drawing, st: &mut State, actions: &mut Vec<(&'static str, Value)>) {
    ui.horizontal(|ui| {
        for i in 0..TABS {
            ui.selectable_value(&mut st.tab, i, tab_label(i));
        }
    });
    ui.separator();
    if st.tab == 0 {
        lines_tab(ui, d, st);
    } else if st.tab == 1 {
        symbols_tab(ui, d, st);
    } else if st.tab == 2 {
        text_tab(ui, d, st);
    } else if st.tab == 3 {
        fit_tab(ui, d, st);
    } else {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(360.0);
                egui::ScrollArea::vertical().id_salt(("dimstyle_tab", st.tab)).max_height(330.0).auto_shrink([false, true]).show(ui, |ui| {
                    egui::Grid::new(("dimstyle_fields", st.tab)).num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                        fields(ui, d, st);
                    });
                });
            });
            ui.vertical(|ui| {
                edited_preview(ui, d, st, PREVIEW);
            });
        });
    }
    if let Some(e) = &st.error {
        ui.label(RichText::new(e.as_str()).color(Tokens::get().warn));
    }
    // OK and Cancel stay in the window's bottom right corner, also on a tab with few fields.
    let row = ui.spacing().interact_size.y.max(ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y);
    let footer = 6.0 + 2.0 * ui.spacing().item_spacing.y + row;
    ui.add_space((ui.available_height() - footer).max(0.0));
    ui.separator();
    ui.allocate_ui_with_layout(vec2(ui.available_width(), row), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.button(crate::tl!("Cancel")).clicked() {
            st.page = Page::List;
        }
        if ui.button(crate::tl!("OK")).clicked() {
            let changed: Map<String, Value> = st
                .values
                .iter()
                .filter(|(k, v)| k.as_str() != "name" && st.original.get(k.as_str()) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            match st.target {
                Target::Modify if !changed.is_empty() => {
                    let mut p = changed;
                    p.insert("name".into(), json!(st.editing));
                    p.insert("current".into(), json!(false));
                    actions.push(("dimstyle", Value::Object(p)));
                }
                // What differs from the style is the whole override set: a value set back to the
                // style's drops its override.
                Target::Override if !changed.is_empty() || !d.dim_overrides().is_empty() => {
                    let mut p = changed;
                    p.insert("clear".into(), json!(true));
                    actions.push(("dimstyle.overrides", Value::Object(p)));
                }
                Target::Create => {
                    // Every variable, so the new style is what was shown whatever the current style is.
                    let mut p: Map<String, Value> =
                        st.values.iter().filter(|(k, _)| k.as_str() != "name").map(|(k, v)| (k.clone(), v.clone())).collect();
                    p.insert("name".into(), json!(st.editing));
                    p.insert("current".into(), json!(false));
                    actions.push(("dimstyle", Value::Object(p)));
                }
                _ => {}
            }
            st.after_ok = Some(if st.target == Target::Override { OVERRIDES.into() } else { st.editing.clone() });
        }
    });
}

/// The size of the preview beside the settings.
const PREVIEW: egui::Vec2 = vec2(300.0, 225.0);

/// The preview of the settings being edited.
fn edited_preview(ui: &mut egui::Ui, d: &Drawing, st: &State, size: egui::Vec2) {
    preview(ui, d, &from_json(&st.values), size);
}

/// The Lines tab: the dimension line's settings beside the preview, and the extension lines'
/// in two columns under both, so every control shows without scrolling.
fn lines_tab(ui: &mut egui::Ui, d: &Drawing, st: &mut State) {
    ui.horizontal_top(|ui| {
        group(ui, crate::tl!("Dimension lines"), |ui| {
            rows(
                ui,
                d,
                st,
                &[
                    ("dimLineColor", crate::tl!("Color")),
                    ("dimLinetype", crate::tl!("Linetype")),
                    ("dimLineweight", crate::tl!("Lineweight")),
                    ("dimLineExtend", crate::tl!("Extend past ticks")),
                    ("baselineSpacing", crate::tl!("Baseline spacing")),
                ],
            );
            ui.horizontal(|ui| {
                ui.label(crate::tl!("Suppress"));
                check(ui, st, "suppressDim1", crate::tl!("Dim line 1"));
                check(ui, st, "suppressDim2", crate::tl!("Dim line 2"));
            });
        });
        edited_preview(ui, d, st, PREVIEW);
    });
    group(ui, crate::tl!("Extension lines"), |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                rows(
                    ui,
                    d,
                    st,
                    &[
                        ("extLineColor", crate::tl!("Color")),
                        ("extLinetype1", crate::tl!("Ext line 1 linetype")),
                        ("extLinetype2", crate::tl!("Ext line 2 linetype")),
                        ("extLineweight", crate::tl!("Lineweight")),
                    ],
                );
                ui.horizontal(|ui| {
                    ui.label(crate::tl!("Suppress"));
                    check(ui, st, "suppressExt1", crate::tl!("Ext line 1"));
                    check(ui, st, "suppressExt2", crate::tl!("Ext line 2"));
                });
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                rows(ui, d, st, &[("extExtend", crate::tl!("Extend past dimension line")), ("extOffset", crate::tl!("Offset from origin"))]);
                check(ui, st, "fixedExt", crate::tl!("Fixed-length extension lines"));
                rows(ui, d, st, &[("fixedExtLength", crate::tl!("Length"))]);
            });
        });
    });
}

/// The Symbols and Arrows tab: two columns of groups, each as tall as it needs, with the preview
/// at the top of the right one.
fn symbols_tab(ui: &mut egui::Ui, d: &Drawing, st: &mut State) {
    let width = column_width(ui);
    ui.horizontal_top(|ui| {
        let column = ui.vertical(|ui| {
            ui.set_width(width);
            let arrowheads = wide_group(ui, crate::tl!("Arrowheads"), |ui| {
                rows(
                    ui,
                    d,
                    st,
                    &[
                        ("arrowBlock1", crate::tl!("Arrow 1")),
                        ("arrowBlock2", crate::tl!("Arrow 2")),
                        ("leaderArrowBlock", crate::tl!("Leader arrow")),
                        ("arrowSize", crate::tl!("Arrow size")),
                    ],
                );
            });
            wide_group(ui, crate::tl!("Center marks"), |ui| center_marks(ui, d, st));
            wide_group(ui, crate::tl!("Dimension break"), |ui| {
                let label = ui.add_enabled(false, egui::Label::new(crate::tl!("Break size")));
                let size = cadcraft_engine::units::format_distance(0.125, d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4));
                fixed_field(ui, label.id, size, crate::tl!("Styles don't keep a break size yet: DIMBREAK uses this one, or the size given to it."));
            });
            arrowheads.top()
        });
        ui.vertical(|ui| {
            ui.set_width(width);
            // Level with the edge of the first group, which runs through the middle of its title.
            ui.add_space(column.inner - ui.cursor().top());
            edited_preview(ui, d, st, vec2(width, 180.0));
            wide_group(ui, crate::tl!("Arc length symbol"), |ui| {
                let cur = st.values.get("arcSymbol").and_then(Value::as_i64).unwrap_or(0);
                let choices = [(0, crate::tl!("Preceding dimension text")), (1, crate::tl!("Above dimension text")), (2, crate::tl!("None"))];
                radio_group(ui, crate::tl!("Arc length symbol"), |ui| {
                    for (v, label) in choices {
                        if ui.radio(v == cur, label).clicked() {
                            st.values.insert("arcSymbol".into(), json!(v));
                        }
                    }
                });
            });
            wide_group(ui, crate::tl!("Radius jog dimension"), |ui| rows(ui, d, st, &[("jogAngle", crate::tl!("Jog angle"))]));
            wide_group(ui, crate::tl!("Linear jog dimension"), |ui| {
                let label = ui.add_enabled(false, egui::Label::new(crate::tl!("Jog height factor")));
                ui.horizontal(|ui| {
                    fixed_field(ui, label.id, "1.5".into(), crate::tl!("Styles don't keep a jog height yet: every jog is drawn with this one."));
                    ui.add_enabled(false, egui::Label::new(crate::tl!("* Text height")));
                });
            });
        });
    });
}

/// The width of each of two columns side by side.
fn column_width(ui: &egui::Ui) -> f32 {
    ((ui.available_width() - ui.spacing().item_spacing.x) / 2.0).floor().max(300.0)
}

/// The Text tab: the text's look and place in the left column, the preview and the alignment in
/// the right one, which ends level with the left.
fn text_tab(ui: &mut egui::Ui, d: &Drawing, st: &mut State) {
    let width = column_width(ui);
    ui.horizontal_top(|ui| {
        let (top, bottom) = ui
            .vertical(|ui| {
                ui.set_width(width);
                let appearance = wide_group(ui, crate::tl!("Text appearance"), |ui| {
                    egui::Grid::new("dimstyle_text_appearance").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                        let prop = |ui: &mut egui::Ui, st: &mut State, field: &str, label: &str| {
                            if let Some(p) = dim_prop(field) {
                                row(ui, d, st, p, label);
                            }
                        };
                        prop(ui, st, "textStyle", crate::tl!("Text style"));
                        prop(ui, st, "textColor", crate::tl!("Text color"));
                        fill_row(ui, st);
                        prop(ui, st, "textHeight", crate::tl!("Text height"));
                        prop(ui, st, "tolScale", crate::tl!("Fraction height scale"));
                    });
                    frame_check(ui, st);
                });
                let placement = wide_group(ui, crate::tl!("Text placement"), |ui| {
                    rows(
                        ui,
                        d,
                        st,
                        &[
                            ("textAbove", crate::tl!("Vertical")),
                            ("textJust", crate::tl!("Horizontal")),
                            ("textGap", crate::tl!("Offset from dim line")),
                        ],
                    );
                });
                (appearance.top(), placement.bottom())
            })
            .inner;
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.add_space(top - ui.cursor().top());
            // The preview takes what the title and the three buttons leave; the group then
            // stretches over the rest.
            let spacing = ui.spacing();
            let alignment = 4.0 * (spacing.interact_size.y + spacing.item_spacing.y) + 16.0;
            edited_preview(ui, d, st, vec2(width, (bottom - top - alignment).floor().max(120.0)));
            wide_group(ui, crate::tl!("Text alignment"), |ui| {
                ui.set_min_height(bottom - f32::from(GROUP_MARGIN.bottom) - ui.cursor().top());
                let on = |field: &str| st.values.get(field).and_then(Value::as_bool).unwrap_or(false);
                // Level or along the dimension line (DIMTIH, DIMTOH): between the extension lines,
                // and outside them.
                let cur = (on("textInsideHorizontal"), on("textOutsideHorizontal"));
                let choices = [
                    ((true, true), crate::tl!("Horizontal")),
                    ((false, false), crate::tl!("Aligned with dimension line")),
                    ((false, true), crate::tl!("ISO standard")),
                ];
                radio_group(ui, crate::tl!("Text alignment"), |ui| {
                    for (v, label) in choices {
                        if ui.radio(v == cur, label).clicked() {
                            st.values.insert("textInsideHorizontal".into(), json!(v.0));
                            st.values.insert("textOutsideHorizontal".into(), json!(v.1));
                        }
                    }
                });
            });
        });
    });
}

/// The Fit tab: what moves when text and arrows don't fit, and where, in the left column; the
/// preview, the scale and the fine tuning in the right one, which ends level with the left.
fn fit_tab(ui: &mut egui::Ui, d: &Drawing, st: &mut State) {
    let width = column_width(ui);
    ui.horizontal_top(|ui| {
        let (top, bottom) = ui
            .vertical(|ui| {
                ui.set_width(width);
                let options = wide_group(ui, crate::tl!("Fit options"), |ui| fit_options(ui, st));
                let placement = wide_group(ui, crate::tl!("Text placement"), |ui| {
                    ui.label(crate::tl!("When text is not in the default position, place it:"));
                    let cur = st.values.get("textMove").and_then(Value::as_i64).unwrap_or(0);
                    let choices = [
                        (0, crate::tl!("Beside the dimension line")),
                        (1, crate::tl!("Over dimension line, with leader")),
                        (2, crate::tl!("Over dimension line, without leader")),
                    ];
                    radio_group(ui, crate::tl!("Text placement"), |ui| {
                        for (v, label) in choices {
                            if ui.radio(v == cur, label).clicked() {
                                st.values.insert("textMove".into(), json!(v));
                            }
                        }
                    });
                });
                (options.top(), placement.bottom())
            })
            .inner;
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.add_space(top - ui.cursor().top());
            // The preview takes what the two titles and the five rows leave; the last group then
            // stretches over the rest.
            let spacing = ui.spacing();
            let groups = 7.0 * (spacing.interact_size.y + spacing.item_spacing.y) + 32.0;
            edited_preview(ui, d, st, vec2(width, (bottom - top - groups).floor().max(120.0)));
            wide_group(ui, crate::tl!("Scale for dimension features"), |ui| feature_scale(ui, st));
            wide_group(ui, crate::tl!("Fine tuning"), |ui| {
                ui.set_min_height(bottom - f32::from(GROUP_MARGIN.bottom) - ui.cursor().top());
                ui.horizontal(|ui| {
                    check(ui, st, "userPositionedText", crate::tl!("Place text manually"));
                    info(ui, crate::tl!("Kept in the style and in saved files, but not used yet: new dimensions place their own text. Move it with its grip or DIMTEDIT."));
                });
                check(ui, st, "forceLineInside", crate::tl!("Draw dim line between ext lines"));
            });
        });
    });
}

/// What goes outside the extension lines first (DIMATFIT), or text that never does (DIMTIX), and
/// whether arrowheads that don't fit are left out (DIMSOXD).
fn fit_options(ui: &mut egui::Ui, st: &mut State) {
    ui.label(crate::tl!(
        "If there isn't enough room to place both text and arrows inside extension lines, the first thing to move outside the extension lines is:"
    ));
    let inside = st.values.get("textInside").and_then(Value::as_bool).unwrap_or(false);
    let cur = if inside { None } else { Some(st.values.get("fit").and_then(Value::as_i64).unwrap_or(3)) };
    let choices = [
        (Some(3), crate::tl!("Either text or arrows (best fit)")),
        (Some(1), crate::tl!("Arrows")),
        (Some(2), crate::tl!("Text")),
        (Some(0), crate::tl!("Both text and arrows")),
        (None, crate::tl!("Always keep text between ext lines")),
    ];
    radio_group(ui, crate::tl!("Fit options"), |ui| {
        for (v, label) in choices {
            if ui.radio(v == cur, label).clicked() {
                st.values.insert("textInside".into(), json!(v.is_none()));
                if let Some(v) = v {
                    st.values.insert("fit".into(), json!(v));
                }
            }
        }
    });
    check(ui, st, "suppressOutsideArrows", crate::tl!("Suppress arrows if they don't fit inside extension lines"));
}

/// What sizes the dimensions: the annotation scale, or the overall scale (DIMSCALE, whose 0 is
/// the layout's).
fn feature_scale(ui: &mut egui::Ui, st: &mut State) {
    ui.horizontal(|ui| {
        ui.add_enabled_ui(st.target != Target::Override, |ui| {
            check(ui, st, "annotative", crate::tl!("Annotative"));
        })
        .response
        .on_disabled_hover_text(crate::tl!("Part of the style itself: overrides can't change it."));
        info(ui, crate::tl!("New dimensions take their size from the annotation scale. ANNOUPDATE changes the existing ones."));
    });
    let annotative = st.values.get("annotative").and_then(Value::as_bool).unwrap_or(false);
    let scale = st.values.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
    let layout = scale <= 0.0;
    let mut new = None;
    ui.add_enabled_ui(!annotative, |ui| {
        ui.visuals_mut().indent_has_left_vline = false;
        ui.indent("dimstyle_scale", |ui| {
            radio_group(ui, crate::tl!("Scale for dimension features"), |ui| {
                ui.horizontal(|ui| {
                    if ui.radio(layout, crate::tl!("Scale dimensions to layout")).clicked() {
                        new = Some(0.0);
                    }
                    info(
                        ui,
                        crate::tl!("Kept in the style and in saved files, but the layout's scale isn't worked out yet: dimensions draw at the drawing's overall scale, or 1."),
                    );
                });
                ui.horizontal(|ui| {
                    let overall = ui.radio(!layout, crate::tl!("Use overall scale of:"));
                    if overall.clicked() && layout {
                        new = Some(st.overall_scale);
                    }
                    ui.add_enabled_ui(!layout, |ui| {
                        let id = egui::Id::unique(("dimstyle_field", &st.editing, "scale"));
                        let shown = format!("{}", st.overall_scale);
                        let typed = crate::parametric::named_expr_field(ui, id, &shown, crate::tl!("Overall scale"), 80.0)
                            .and_then(|t| cadcraft_engine::units::parse_distance(&t))
                            .filter(|f| f.is_finite() && *f > 0.0);
                        new = typed.or(new);
                    });
                });
            });
        });
    });
    if let Some(v) = new {
        if v > 0.0 {
            st.overall_scale = v;
        }
        st.values.insert("scale".into(), json!(v));
    }
}

/// A small "i" in a circle which explains the control beside it.
fn info(ui: &mut egui::Ui, text: &str) {
    let (r, response) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
    let color = Tokens::get().text_dim;
    let (c, p) = (r.center(), ui.painter());
    p.circle_stroke(c, 6.0, egui::Stroke::new(1.0, color));
    p.circle_filled(c - vec2(0.0, 2.8), 0.9, color);
    p.line_segment([c - vec2(0.0, 0.8), c + vec2(0.0, 3.2)], egui::Stroke::new(1.3, color));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    response.on_hover_text(text);
}

/// The grid row of the text's background (DIMTFILL and DIMTFILLCLR).
fn fill_row(ui: &mut egui::Ui, st: &mut State) {
    let label = ui.label(crate::tl!("Fill color"));
    let cur = match st.values.get("textFill").and_then(Value::as_u64) {
        Some(1) => Ink::Background,
        Some(2) => Ink::Color(st.values.get("textFillColor").and_then(|c| serde_json::from_value(c.clone()).ok()).unwrap_or(Color::ByBlock)),
        _ => Ink::None,
    };
    let id = egui::Id::unique(("dimstyle_field", &st.editing, "textFill"));
    let new = ui.label_inputs_by(label.id, |ui| color_combo(ui, id, cur, &[Ink::None, Ink::Background]));
    if let Some(new) = new.filter(|n| *n != cur) {
        let fill = match new {
            Ink::None => 0,
            Ink::Background => 1,
            Ink::Color(c) => {
                if let Ok(c) = serde_json::to_value(c) {
                    st.values.insert("textFillColor".into(), c);
                }
                2
            }
        };
        st.values.insert("textFill".into(), json!(fill));
    }
    ui.end_row();
}

/// The check box of the frame around the text, which is the sign of the text's offset (DIMGAP).
fn frame_check(ui: &mut egui::Ui, st: &mut State) {
    let gap = st.values.get("textGap").and_then(Value::as_f64).unwrap_or(0.0);
    let mut framed = gap < 0.0;
    let check = ui.add_enabled(gap != 0.0, egui::Checkbox::new(&mut framed, crate::tl!("Draw frame around text")));
    if check.on_disabled_hover_text(crate::tl!("Needs an offset from the dimension line above 0.")).changed() {
        st.values.insert("textGap".into(), json!(-gap));
    }
}

/// The kind of center mark (DIMCEN: 0 none, positive a mark, negative center lines too) and its
/// size, beside Mark.
fn center_marks(ui: &mut egui::Ui, d: &Drawing, st: &mut State) {
    let cur = st.values.get("centerMark").and_then(Value::as_f64).unwrap_or(0.0);
    let sign = if cur == 0.0 { 0.0 } else { cur.signum() };
    let mut new = None;
    radio_group(ui, crate::tl!("Center marks"), |ui| {
        for (s, label) in [(0.0, crate::tl!("None")), (1.0, crate::tl!("Mark")), (-1.0, crate::tl!("Line"))] {
            ui.horizontal(|ui| {
                if ui.radio(s == sign, label).clicked() && s != sign {
                    new = Some(if s == 0.0 { 0.0 } else { s * st.center_size });
                }
                if s != 1.0 {
                    return;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(sign != 0.0, |ui| {
                        let shown = cadcraft_engine::units::format_distance(st.center_size, d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4));
                        let id = egui::Id::unique(("dimstyle_field", &st.editing, "centerMark"));
                        let size = crate::parametric::named_expr_field(ui, id, &shown, crate::tl!("Center mark size"), 100.0)
                            .and_then(|t| cadcraft_engine::units::parse_distance(&t))
                            .filter(|f| f.is_finite());
                        if let Some(f) = size.map(f64::abs) {
                            new = Some(if f == 0.0 { 0.0 } else { sign * f });
                        }
                    });
                });
            });
        }
    });
    if let Some(v) = new {
        if v != 0.0 {
            st.center_size = v.abs();
        }
        st.values.insert("centerMark".into(), json!(v));
    }
}

/// Radio buttons one under the other, which a screen reader calls `name`.
fn radio_group(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui)) {
    let builder = egui::UiBuilder::new().accessibility_role(egui::accesskit::Role::RadioGroup).accessibility_label(name);
    ui.scope_builder(builder, add);
}

/// A field that can't be edited, because of `why`.
fn fixed_field(ui: &mut egui::Ui, label: egui::Id, mut shown: String, why: &str) {
    ui.add_enabled(false, egui::TextEdit::singleline(&mut shown).desired_width(100.0)).labelled_by(label).on_disabled_hover_text(why);
}

/// A [`group`] as wide as its column.
fn wide_group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    group(ui, title, |ui| {
        ui.set_min_width(ui.available_width());
        add(ui);
    })
}

/// Between a group's edge and its controls.
const GROUP_MARGIN: egui::Margin = egui::Margin { left: 8, right: 8, top: 2, bottom: 8 };

/// A thin box around some controls, with its title set in the top edge; where the box is.
fn group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    ui.vertical(|ui| {
        // The edge goes under the title, but its size is known only after the controls.
        let edge = ui.painter().add(egui::Shape::Noop);
        let title = ui
            .horizontal(|ui| {
                ui.add_space(12.0);
                ui.strong(title)
            })
            .inner
            .rect;
        let inside = egui::Frame::NONE.inner_margin(GROUP_MARGIN).show(ui, |ui| ui.vertical(add)).response.rect;
        let rect = egui::Rect::from_min_max(egui::pos2(inside.left(), title.center().y), inside.max);
        let stroke = egui::Stroke::new(1.0, Tokens::get().text_faint);
        ui.painter().set(
            edge,
            egui::Shape::Vec(vec![
                egui::Shape::rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside),
                egui::Shape::rect_filled(title.expand2(vec2(4.0, 0.0)), 0.0, ui.visuals().window_fill),
            ]),
        );
        rect
    })
    .inner
}

/// A grid of the variables `shown` (field, label).
fn rows(ui: &mut egui::Ui, d: &Drawing, st: &mut State, shown: &[(&str, &str)]) {
    egui::Grid::new(("dimstyle_rows", shown.first().map(|(f, _)| *f))).num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
        for (field, label) in shown {
            if let Some(p) = DIM_PROPS.iter().find(|p| p.field == *field) {
                row(ui, d, st, p, label);
            }
        }
    });
}

/// A check box, with its label beside it, of the yes/no variable `field`.
fn check(ui: &mut egui::Ui, st: &mut State, field: &str, label: &str) {
    let mut on = st.values.get(field).and_then(Value::as_bool).unwrap_or(false);
    if ui.checkbox(&mut on, label).changed() {
        st.values.insert(field.into(), json!(on));
    }
}

/// The fields of the chosen tab.
fn fields(ui: &mut egui::Ui, d: &Drawing, st: &mut State) {
    let tab = st.tab;
    for p in DIM_PROPS.iter().filter(|p| tab_of(p) == tab) {
        match p.field {
            // Shown as a prefix and a suffix.
            "post" | "altPost" => {
                let template = st.values.get(p.field).and_then(Value::as_str).unwrap_or_default().to_string();
                let (pre, suf) = split_post(&template);
                let alt = p.field == "altPost";
                let (lp_, ls_) = if alt { ("Alt prefix", "Alt suffix") } else { ("Dim prefix", "Dim suffix") };
                let (mut pre2, mut suf2) = (pre.clone(), suf.clone());
                let pre_label = ui.label(crate::i18n::t(lp_));
                ui.add(egui::TextEdit::singleline(&mut pre2).desired_width(160.0)).labelled_by(pre_label.id);
                ui.end_row();
                let suf_label = ui.label(crate::i18n::t(ls_));
                ui.add(egui::TextEdit::singleline(&mut suf2).desired_width(160.0)).labelled_by(suf_label.id);
                ui.end_row();
                if pre2 != pre || suf2 != suf {
                    st.values.insert(p.field.into(), json!(join_post(&pre2, &suf2)));
                }
                continue;
            }
            // Leading and trailing zeros (DIMZIN bits 4 and 8; DIMAZIN 1 and 2).
            "zeroSuppression" | "altZeroSuppression" | "tolZeroSuppression" | "angularZeroSuppression" => {
                let bits = st.values.get(p.field).and_then(Value::as_u64).unwrap_or(0);
                let (lead, trail) = if p.field == "angularZeroSuppression" { (1, 2) } else { (4, 8) };
                ui.label(crate::i18n::t(p.label));
                let mut b = bits;
                ui.horizontal(|ui| {
                    let mut l = b & lead != 0;
                    let mut t = b & trail != 0;
                    if ui.checkbox(&mut l, crate::tl!("Leading")).changed() {
                        b ^= lead;
                    }
                    if ui.checkbox(&mut t, crate::tl!("Trailing")).changed() {
                        b ^= trail;
                    }
                });
                if b != bits {
                    st.values.insert(p.field.into(), json!(b));
                }
                ui.end_row();
                continue;
            }
            _ => {}
        }
        row(ui, d, st, p, crate::i18n::t(p.label));
    }
}

/// Why the field of variable `field` is off with the settings `values`, if it is.
fn off(field: &str, values: &Map<String, Value>) -> Option<&'static str> {
    match field {
        "dimLineExtend" => {
            // As the dimension is drawn: DIMDLE counts with ticks (DIMTSZ), or when the line runs
            // through both arrowheads.
            let ticks = values.get("tickSize").and_then(Value::as_f64).is_some_and(|t| t > 0.0);
            let values = Value::Object(values.clone());
            let through = |end: &str| {
                let name = dim_prop(end).map(|p| dim_value(p, &values));
                Arrowhead::parse(name.as_ref().and_then(Value::as_str).unwrap_or_default()).is_tick()
            };
            (!ticks && !(through("arrowBlock1") && through("arrowBlock2")))
                .then(|| crate::tl!("Used only with oblique or tick arrowheads at both ends."))
        }
        "tolScale" => {
            let on = |field: &str| values.get(field).and_then(Value::as_bool).unwrap_or(false);
            (!on("tolerance") && !on("limits"))
                .then(|| crate::tl!("Used only with tolerances or limits: the fractions of a measurement keep their own height."))
        }
        "fixedExtLength" => {
            (!values.get("fixedExt").and_then(Value::as_bool).unwrap_or(false)).then(|| crate::tl!("Used only with fixed-length extension lines."))
        }
        _ => None,
    }
}

/// The grid row of variable `p`: `label` and its field, check box or drop-down.
fn row(ui: &mut egui::Ui, d: &Drawing, st: &mut State, p: &DimProp, label: &str) {
    // A fixed-height text style decides the text height (as in AutoCAD the field is off).
    let fixed = st
        .values
        .get("textStyle")
        .and_then(Value::as_str)
        .and_then(|n| d.text_style(n))
        .filter(|ts| ts.height > 0.0)
        .map(|ts| (ts.name.clone(), ts.height));
    let (lu, lp) = (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4));
    let label = ui.add_enabled(off(p.field, &st.values).is_none(), egui::Label::new(label));
    let id = ("dimstyle_field", &st.editing, p.field);
    // A tick size (DIMTSZ) draws oblique strokes in place of both arrowheads.
    let ticks = matches!(p.field, "arrowBlock1" | "arrowBlock2") && st.values.get("tickSize").and_then(Value::as_f64).is_some_and(|t| t > 0.0);
    // A per-end arrowhead left empty shows the one DIMBLK draws.
    let cur = if ticks {
        json!("_OBLIQUE")
    } else if p.kind == DimPropKind::Arrow {
        dim_value(p, &Value::Object(st.values.clone()))
    } else if p.field == "textGap" {
        json!(st.values.get(p.field).and_then(Value::as_f64).unwrap_or(0.0).abs())
    } else {
        st.values.get(p.field).cloned().unwrap_or(Value::Null)
    };
    // The row's label names its field, check box or drop-down.
    let new = ui.label_inputs_by(label.id, |ui| match p.kind {
        DimPropKind::Distance | DimPropKind::Number | DimPropKind::Angle => {
            if p.field == "textHeight"
                && let Some((name, h)) = &fixed
            {
                ui.add_enabled(false, egui::Label::new(cadcraft_engine::units::format_distance(*h, lu, lp))).on_disabled_hover_text(crate::tf!(
                    "Set by text style \"{style}\", which has a fixed height. Give the style a height of 0 to use the dimension text height.",
                    style = name
                ));
                None
            } else if let Some(why) = off(p.field, &st.values) {
                // The setting itself is kept, for when the field is on again.
                let v = if p.field == "dimLineExtend" { 0.0 } else { cur.as_f64().unwrap_or(0.0) };
                let mut shown = cadcraft_engine::units::format_distance(v, lu, lp);
                ui.add_enabled(false, egui::TextEdit::singleline(&mut shown).desired_width(150.0)).labelled_by(label.id).on_disabled_hover_text(why);
                None
            } else {
                let v = cur.as_f64().unwrap_or(0.0);
                let shown = if p.kind == DimPropKind::Distance { cadcraft_engine::units::format_distance(v, lu, lp) } else { format!("{v}") };
                expr_field(ui, egui::Id::unique(id), &shown, Some(label.id))
                    .and_then(|t| cadcraft_engine::units::parse_distance(&t))
                    .filter(|f| f.is_finite())
                    .map(|f| json!(f))
            }
        }
        DimPropKind::Bool => {
            let mut b = cur.as_bool().unwrap_or(false);
            ui.checkbox(&mut b, "").changed().then(|| json!(b))
        }
        DimPropKind::Color => {
            let c = serde_json::from_value(cur.clone()).unwrap_or(Color::ByBlock);
            match color_combo(ui, egui::Id::unique(id), Ink::Color(c), &[]) {
                Some(Ink::Color(c)) => serde_json::to_value(c).ok(),
                _ => None,
            }
        }
        DimPropKind::TextStyle => {
            ui.horizontal(|ui| {
                let new = combo(ui, egui::Id::unique(id), &cur, d.text_styles.iter().map(|s| (json!(s.name), s.name.clone())).collect());
                let side = ui.spacing().interact_size.y;
                let more = ui.add(egui::Button::new("...").min_size(vec2(side, side))).on_hover_text(crate::tl!("Text Style"));
                if more.clicked() {
                    textstyle::choose(ui.ctx(), st.doc, cur.as_str().unwrap_or_default());
                    st.text_styles = true;
                }
                more.accessible_name(format!("... {}", crate::tl!("Text Style")));
                new
            })
            .inner
        }
        DimPropKind::Linetype => linetype_combo(ui, egui::Id::unique(id), d, cur.as_str().unwrap_or_default()).map(|n| json!(n)),
        DimPropKind::Lineweight => {
            let lw = cur.as_i64().and_then(|v| i16::try_from(v).ok()).map_or(Lineweight::ByBlock, Lineweight::from_dxf);
            lineweight_combo(ui, egui::Id::unique(id), lw).map(|lw| json!(lw.to_dxf()))
        }
        DimPropKind::Precision => {
            let options = dim_options(p, &Value::Object(st.values.clone())).into_iter().map(|o| (o.value, o.label)).collect();
            combo(ui, egui::Id::unique(id), &cur, options)
        }
        DimPropKind::Arrow => arrow_combo(ui, egui::Id::unique(id), &cur, p.kind.options()),
        _ => {
            let options = p.kind.options().into_iter().map(|o| (o.value, crate::i18n::t(&o.label).to_string())).collect();
            combo(ui, egui::Id::unique(id), &cur, options)
        }
    });
    let new = new.map(|v| match (p.field, v.as_str()) {
        // An empty per-end name inherits DIMBLK.
        ("arrowBlock1" | "arrowBlock2", Some("")) => json!("_CLOSEDFILLED"),
        // The sign, a frame around the text, has its own check box.
        ("textGap", _) => {
            let framed = st.values.get("textGap").and_then(Value::as_f64).is_some_and(|g| g < 0.0);
            let gap = v.as_f64().unwrap_or(0.0).abs();
            json!(if framed && gap > 0.0 { -gap } else { gap })
        }
        _ => v,
    });
    if let Some(v) = new.filter(|v| *v != cur) {
        if ticks {
            // The arrowhead picked shows only without ticks; the other end stays oblique.
            st.values.insert("tickSize".into(), json!(0.0));
            st.values.insert("arrowBlock1".into(), json!("_OBLIQUE"));
            st.values.insert("arrowBlock2".into(), json!("_OBLIQUE"));
        }
        st.values.insert(p.field.into(), v);
    }
    ui.end_row();
}

/// What a color drop-down offers: a color, or for a background none and the drawing area's.
#[derive(Clone, Copy, PartialEq)]
enum Ink {
    None,
    Background,
    Color(Color),
}

/// A drop-down of `first` and the usual colors, each with a swatch, and Select color, which opens
/// the color palette; the one picked.
fn color_combo(ui: &mut egui::Ui, id: egui::Id, cur: Ink, first: &[Ink]) -> Option<Ink> {
    let item = |ink: Ink| {
        let swatch = egui::Atom::paint(vec2(12.0, 12.0), move |ui, args| {
            let (p, r) = (ui.painter(), args.rect);
            let edge = egui::Stroke::new(1.0, ui.visuals().text_color());
            match ink {
                Ink::Color(c) => crate::layers::swatch(p, r, c),
                Ink::None => {
                    p.rect_stroke(r, 1.0, edge, egui::StrokeKind::Inside);
                    p.line_segment([r.left_bottom(), r.right_top()], edge);
                }
                Ink::Background => {
                    p.rect(r, 1.0, Tokens::get().canvas, edge, egui::StrokeKind::Inside);
                }
            }
        });
        let name = match ink {
            Ink::None => crate::tl!("None").to_string(),
            Ink::Background => crate::tl!("Background").to_string(),
            Ink::Color(c) => crate::i18n::t(&c.name()).to_string(),
        };
        (swatch, name)
    };
    let mut out = None;
    let mut select = false;
    let combo = egui::ComboBox::from_id_salt(id).selected_text(item(cur)).width(160.0).height(320.0).show_ui(ui, |ui| {
        let usual = [Color::ByBlock, Color::ByLayer].into_iter().chain((1..=7).map(Color::Index)).map(Ink::Color);
        for ink in first.iter().copied().chain(usual) {
            if ui.selectable_label(ink == cur, item(ink)).clicked() {
                out = Some(ink);
            }
        }
        select = ui.selectable_label(false, crate::tl!("Select color...")).clicked();
    });
    let shown = if let Ink::Color(c) = cur { c } else { Color::ByBlock };
    egui::Popup::from_response(&combo.response)
        .id(id.with("palette"))
        .open_memory(select.then_some(egui::SetOpenCommand::Bool(true)))
        .width(300.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            if let Some(c) = crate::layers::color_palette(ui, id, shown, false) {
                out = Some(Ink::Color(c));
                ui.close();
            }
        });
    out
}

/// How many points wide the drop-downs and the preview draw a lineweight: steps that can be told
/// apart, where the true widths of the light ones all come to about a point.
fn drawn_width(lw: Lineweight) -> f32 {
    match lw {
        // What these draw depends on the dimension.
        Lineweight::ByLayer | Lineweight::ByBlock | Lineweight::Default => 1.0,
        Lineweight::Mm100(v) => match v {
            0..=18 => 1.0,
            19..=30 => 1.5,
            31..=45 => 2.0,
            46..=65 => 3.0,
            66..=95 => 4.0,
            96..=130 => 5.0,
            131..=180 => 6.0,
            181..=205 => 7.0,
            _ => 8.0,
        },
    }
}

/// A drop-down of the lineweights, each with a line as heavy as the preview draws it; the one
/// picked.
fn lineweight_combo(ui: &mut egui::Ui, id: egui::Id, cur: Lineweight) -> Option<Lineweight> {
    let item = |lw: Lineweight| {
        let width = drawn_width(lw);
        let line = egui::Atom::paint(vec2(36.0, 12.0), move |ui, args| {
            let stroke = egui::Stroke::new(width, ui.visuals().text_color());
            ui.painter().hline(args.rect.x_range(), args.rect.center().y, stroke);
        });
        (line, crate::i18n::t(&lw.name()).to_string())
    };
    let mut out = None;
    egui::ComboBox::from_id_salt(id).selected_text(item(cur)).width(160.0).height(320.0).show_ui(ui, |ui| {
        let logical = [Lineweight::ByLayer, Lineweight::ByBlock, Lineweight::Default];
        for lw in logical.into_iter().chain(Lineweight::STANDARD.map(Lineweight::Mm100)) {
            if ui.selectable_label(lw == cur, item(lw)).clicked() {
                out = Some(lw);
            }
        }
    });
    out
}

/// A drop-down of ByBlock (the empty name), ByLayer and the drawing's linetypes, each with a line
/// in its pattern; the name picked.
fn linetype_combo(ui: &mut egui::Ui, id: egui::Id, d: &Drawing, cur: &str) -> Option<String> {
    let by_block = |n: &str| n.is_empty() || n.eq_ignore_ascii_case("ByBlock");
    let item = |name: &str| {
        let lt = d.linetype(name).cloned();
        let line = egui::Atom::paint(vec2(36.0, 12.0), move |ui, args| {
            crate::layers::lt_sample(ui.painter(), args.rect, lt.as_ref(), ui.visuals().text_color());
        });
        let label = match name {
            n if by_block(n) => crate::tl!("ByBlock").to_string(),
            n if n.eq_ignore_ascii_case("ByLayer") => crate::tl!("ByLayer").to_string(),
            n => n.to_string(),
        };
        (line, label)
    };
    let mut out = None;
    // A long name is cut short, so the box stays as wide as the others.
    egui::ComboBox::from_id_salt(id).selected_text(item(cur)).width(160.0).height(320.0).truncate().show_ui(ui, |ui| {
        let loaded = d.linetypes.iter().map(|l| l.name.as_str()).filter(|n| !by_block(n) && !n.eq_ignore_ascii_case("ByLayer"));
        for name in ["", "ByLayer"].into_iter().chain(loaded) {
            let on = name.eq_ignore_ascii_case(cur) || (by_block(name) && by_block(cur));
            if ui.selectable_label(on, item(name)).clicked() && !on {
                out = Some(name.to_string());
            }
        }
    });
    out
}

/// A drop-down of the arrowheads, each with its shape at the end of a line; the one picked.
fn arrow_combo(ui: &mut egui::Ui, id: egui::Id, cur: &Value, options: Vec<Choice>) -> Option<Value> {
    let item = |name: &str, label: &str| {
        let kind = Arrowhead::parse(name);
        let icon = egui::Atom::paint(vec2(28.0, 14.0), move |ui, args| arrow_icon(ui.painter(), args.rect, kind, ui.visuals().text_color()));
        (icon, crate::i18n::t(label).to_string())
    };
    let name = cur.as_str().unwrap_or_default();
    let label = options.iter().find(|o| o.value == *cur).map_or(name, |o| o.label.as_str());
    let mut out = None;
    egui::ComboBox::from_id_salt(id).selected_text(item(name, label)).width(190.0).height(320.0).truncate().show_ui(ui, |ui| {
        for o in &options {
            if ui.selectable_label(o.value == *cur, item(o.value.as_str().unwrap_or_default(), &o.label)).clicked() {
                out = Some(o.value.clone());
            }
        }
    });
    out
}

/// The left end of a dimension line with arrowhead `kind`, from the geometry drawings show.
fn arrow_icon(p: &egui::Painter, r: egui::Rect, kind: Arrowhead, color: egui::Color32) {
    let size = f64::from(r.height()) - 2.0;
    let g = arrowhead(kind, Vec2::ZERO, -Vec2::X, size);
    // The leftmost point of the shape goes to the left edge.
    let left = g.lines.iter().flatten().chain(&g.tris).map(|q| q.x).fold(0.0, f64::min);
    let at = |q: Vec2| egui::pos2(r.left() + 1.0 + (q.x - left) as f32, r.center().y - q.y as f32);
    let stroke = egui::Stroke::new(1.0, color);
    p.line_segment([at(Vec2::X * kind.inset(size)), egui::pos2(r.right(), r.center().y)], stroke);
    if g.tris.len() == 3 {
        p.add(egui::Shape::convex_polygon(g.tris.iter().map(|q| at(*q)).collect(), color, egui::Stroke::NONE));
    } else {
        // One mesh: soft edges around each of a disc's thin triangles would leave it ragged.
        let mut filled = egui::Mesh::default();
        for (i, q) in (0u32..).zip(&g.tris) {
            filled.colored_vertex(at(*q), color);
            filled.indices.push(i);
        }
        p.add(filled);
    }
    for l in &g.lines {
        p.add(egui::Shape::line(l.iter().map(|q| at(*q)).collect(), stroke));
    }
}

/// A drop-down of `options` (value, label) showing `cur`'s label; the value picked.
fn combo(ui: &mut egui::Ui, id: egui::Id, cur: &Value, options: Vec<(Value, String)>) -> Option<Value> {
    let shown = options
        .iter()
        .find(|(v, _)| v == cur)
        .map_or_else(|| cur.as_str().map(str::to_string).unwrap_or_else(|| cur.to_string()), |(_, l)| l.clone());
    let mut out = None;
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(160.0).show_ui(ui, |ui| {
        for (v, label) in options {
            if ui.selectable_label(v == *cur, label).clicked() {
                out = Some(v);
            }
        }
    });
    out
}

fn compare_page(ui: &mut egui::Ui, d: &Drawing, st: &mut State, current: &str, overrides: &Map<String, Value>) {
    let mut names: Vec<String> = d.dim_styles.iter().map(|s| s.name.clone()).collect();
    // The current settings can be compared too: the current style with its overrides.
    if !overrides.is_empty() {
        names.push(OVERRIDES.to_string());
    }
    if !names.contains(&st.selected) {
        st.selected = current.to_string();
    }
    ui.horizontal(|ui| {
        let compare_label = ui.label(crate::tl!("Compare"));
        let a = egui::ComboBox::from_id_salt("dimstyle_compare_a").selected_text(st.selected.clone()).show_ui(ui, |ui| {
            for n in &names {
                ui.selectable_value(&mut st.selected, n.clone(), n);
            }
        });
        a.response.labelled_by(compare_label.id);
        let with_label = ui.label(crate::tl!("With"));
        let b = egui::ComboBox::from_id_salt("dimstyle_compare_b").selected_text(st.compare_with.clone()).show_ui(ui, |ui| {
            for n in &names {
                ui.selectable_value(&mut st.compare_with, n.clone(), n);
            }
        });
        b.response.labelled_by(with_label.id);
    });
    let style = |n: &str| {
        let st = if n == OVERRIDES {
            d.dim_style(current).cloned().unwrap_or_default().with_overrides(overrides)
        } else {
            d.dim_style(n).cloned().unwrap_or_default()
        };
        Value::Object(style_json(&st))
    };
    let (a, b) = (style(&st.selected), style(&st.compare_with));
    let same = st.selected == st.compare_with;
    let rows: Vec<&DimProp> = DIM_PROPS.iter().filter(|p| same || dim_value(p, &a) != dim_value(p, &b)).collect();
    ui.label(if same { crate::tf!("All properties of {style}", style = st.selected) } else { crate::tf!("{count} differences", count = rows.len()) });
    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
        egui::Grid::new("dimstyle_compare").num_columns(4).striped(true).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
            ui.label(RichText::new(crate::tl!("Description")).strong());
            ui.label(RichText::new(crate::tl!("Variable")).strong());
            ui.label(RichText::new(&st.selected).strong());
            if !same {
                ui.label(RichText::new(&st.compare_with).strong());
            }
            ui.end_row();
            for p in rows {
                let var = cadcraft_engine::doc::DIMVARS.iter().find(|(_, f)| *f == p.field).map_or("", |(v, _)| *v);
                ui.label(crate::i18n::t(p.label));
                ui.label(var);
                ui.label(shown(p, &a));
                if !same {
                    ui.label(shown(p, &b));
                }
                ui.end_row();
            }
        });
    });
    if ui.button(crate::tl!("Close")).clicked() {
        st.page = Page::List;
    }
}

/// Sample dimensions drawn with `style`: a plate with a hole and a slanted edge, dimensioned
/// linear, aligned, angular and diameter, sized to the style's text.
fn preview(ui: &mut egui::Ui, d: &Drawing, style: &DimStyle, size: egui::Vec2) {
    let mut hasher = std::hash::DefaultHasher::new();
    serde_json::to_string(style).unwrap_or_default().hash(&mut hasher);
    serde_json::to_string(&d.text_styles).unwrap_or_default().hash(&mut hasher);
    serde_json::to_string(&d.linetypes).unwrap_or_default().hash(&mut hasher);
    super::sample_picture(ui, "dimstyle_preview", hasher.finish(), size, egui::Color32::BLACK, || sample(d, style));
}

fn sample(d: &Drawing, style: &DimStyle) -> Option<cadcraft_engine::Session> {
    let mut s = cadcraft_engine::Session::new();
    // An annotative style as at the scale 1:1, where its overall scale doesn't count.
    let style = &DimStyle { annotative: false, scale: if style.annotative { 1.0 } else { style.scale }, ..style.clone() };
    {
        let doc = s.doc_mut().ok()?;
        doc.text_styles.clone_from(&d.text_styles);
        doc.linetypes.clone_from(&d.linetypes);
        // The weight the picture draws as wide as the drop-downs' sample line.
        let weight = |v: i16| (drawn_width(Lineweight::from_dxf(v)) / super::LINEWEIGHT_SCALE * 100.0).round() as i16;
        doc.dim_styles = vec![DimStyle {
            name: "Preview".into(),
            dim_lineweight: weight(style.dim_lineweight),
            ext_lineweight: weight(style.ext_lineweight),
            ..style.clone()
        }]
        .into();
        doc.header.set_str("DIMSTYLE", "Preview");
        doc.sync_dim_vars();
    }
    // Sizes in text heights, so any style's text reads at preview size.
    let text = d.text_style(&style.text_style).map(|t| t.height).filter(|h| *h > 0.0).unwrap_or(style.text_height * style.effective_scale(1.0));
    let u = if text.is_finite() && text > 1e-9 { text } else { 0.18 };
    // Patterns repeat every 1.5 text heights, so each shows on lines this short whatever its size.
    for lt in s.doc_mut().ok()?.linetypes.iter_mut() {
        let k = 1.5 * u / lt.pattern_length();
        if k.is_finite() {
            for e in &mut lt.pattern {
                e.length *= k;
                e.scale *= k;
                e.offset = e.offset * k;
            }
        }
    }
    let (l, ht) = (14.0 * u, 9.0 * u);
    let run = |s: &mut cadcraft_engine::Session, cmd: &str, p: Value| s.execute(cmd, &p).ok();
    // The part in yellow, its dimensions in the style's colors.
    s.doc_mut().ok()?.header.set_i64("CECOLOR", 2);
    run(&mut s, "pline", json!({ "vertices": [[0, 0], [l, 0], [l, ht * 0.6], [l * 0.7, ht], [0, ht]], "closed": true }))?;
    let c = run(&mut s, "circle", json!({ "center": [l * 0.28, ht * 0.5], "radius": ht * 0.2 }))?;
    let circle = c.get("handle").or_else(|| c.get("handles").and_then(|h| h.get(0))).cloned().unwrap_or(Value::Null);
    s.doc_mut().ok()?.header.set_i64("CECOLOR", 256);
    run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [l, 0], "at": [l / 2.0, -3.0 * u] }));
    run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [0, ht], "at": [-3.0 * u, ht / 2.0] }));
    run(&mut s, "dimaligned", json!({ "p1": [l, ht * 0.6], "p2": [l * 0.7, ht], "at": [l + 1.5 * u, ht + 1.5 * u] }));
    run(&mut s, "dimangular", json!({ "vertex": [l * 0.7, ht], "p1": [0, ht], "p2": [l, ht * 0.6], "at": [l * 0.616, ht * 0.646] }));
    run(&mut s, "dimdiameter", json!({ "handle": circle, "at": [l * 0.74, ht * 0.16] }));
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The preview draws the dimension and extension lines at their own lineweights.
    #[test]
    fn the_preview_shows_lineweights() {
        let d = Drawing::default();
        let drawn = |style: DimStyle| {
            let s = sample(&d, &style).unwrap();
            let image = super::super::draw_model(s.doc().unwrap(), 300, 225, egui::Color32::BLACK).unwrap();
            image.pixels.iter().filter(|p| **p != egui::Color32::BLACK).count()
        };
        let plain = drawn(DimStyle::default());
        let light = drawn(DimStyle { dim_lineweight: 35, ..DimStyle::default() });
        assert!(light > plain && drawn(DimStyle { dim_lineweight: 200, ..DimStyle::default() }) > light);
        assert!(drawn(DimStyle { ext_lineweight: 200, ..DimStyle::default() }) > plain);
    }

    /// The preview breaks each line by its linetype, also one whose pattern is longer than the
    /// sample's lines.
    #[test]
    fn the_preview_shows_linetypes() {
        let mut d = Drawing::default();
        d.linetypes.push(cadcraft_engine::doc::Linetype::simple("LONG", "", &[500.0, -250.0]));
        let drawn = |style: DimStyle| {
            let s = sample(&d, &style).unwrap();
            let image = super::super::draw_model(s.doc().unwrap(), 300, 225, egui::Color32::BLACK).unwrap();
            image.pixels.iter().filter(|p| **p != egui::Color32::BLACK).count()
        };
        let plain = drawn(DimStyle::default());
        let long = || "LONG".to_string();
        assert!(drawn(DimStyle { dim_linetype: long(), ..DimStyle::default() }) < plain);
        assert!(drawn(DimStyle { ext_linetype1: long(), ..DimStyle::default() }) < plain);
        assert!(drawn(DimStyle { ext_linetype2: long(), ..DimStyle::default() }) < plain);
    }
}
