//! The library of milling tools GCODE cuts with: kept with the interface preferences, so every
//! drawing shares it. Edited in its window, or read and set with `ui.milltools`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::CadApp;
use crate::theme::Tokens;

pub(super) const DIALOG: &str = "milltools";
/// More tools than any machine's changer holds; bounds what a preferences file can bring in.
const MAX_TOOLS: usize = 999;

/// One tool of the library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MillTool {
    /// Its number in the machine.
    pub number: u32,
    pub name: String,
    /// In mm.
    pub diameter: f64,
    pub rpm: u32,
    /// Cutting sideways, in mm/min.
    pub feed: f64,
    /// Going down, in mm/min.
    pub plunge: f64,
}

impl MillTool {
    fn numbered(number: u32) -> MillTool {
        MillTool { number, name: crate::tl!("Flat end mill").into(), diameter: 6.0, rpm: 12_000, feed: 800.0, plunge: 400.0 }
    }

    /// How lists show it.
    pub fn label(&self) -> String {
        format!("T{} – {} ({} mm)", self.number, self.name, self.diameter)
    }
}

/// The library before anyone edits it.
pub(super) fn default_tools() -> Vec<MillTool> {
    vec![MillTool { number: 1, name: "Flat end mill".into(), diameter: 6.0, rpm: 12_000, feed: 800.0, plunge: 400.0 }]
}

/// Why `tools` can't be the library.
fn problem(tools: &[MillTool]) -> Option<String> {
    if tools.len() > MAX_TOOLS {
        return Some(crate::tf!("The library holds {n} tools at most.", n = MAX_TOOLS));
    }
    for (i, t) in tools.iter().enumerate() {
        if t.number == 0 || t.rpm == 0 || [t.diameter, t.feed, t.plunge].iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return Some(crate::tf!("Tool {number}: every value must be over 0.", number = t.number));
        }
        if tools.iter().skip(i + 1).any(|o| o.number == t.number) {
            return Some(crate::tf!("Two tools have the number {number}. Give each its own.", number = t.number));
        }
    }
    None
}

/// The library a preferences file holds, unless it is damaged.
pub(super) fn from_prefs(v: &Value) -> Option<Vec<MillTool>> {
    Vec::<MillTool>::deserialize(v).ok().filter(|t| problem(t).is_none())
}

/// `ui.dialog.milltools` opens the window; `ui.milltools` reads the library, or sets it with `tools`.
pub(super) fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        "ui.dialog.milltools" => {
            open(app, false);
            Some(Ok(Value::Null))
        }
        "ui.milltools" => Some(command(app, params)),
        _ => None,
    }
}

fn command(app: &mut CadApp, params: &Value) -> Result<Value, String> {
    if let Some(v) = params.get("tools") {
        let mut tools = Vec::<MillTool>::deserialize(v).map_err(|e| format!("`tools`: {e}"))?;
        if let Some(why) = problem(&tools) {
            return Err(why);
        }
        tools.sort_by_key(|t| t.number);
        app.ui.mill_tools = tools;
    }
    Ok(json!({ "tools": app.ui.mill_tools }))
}

struct Row {
    /// The number it had when the window opened; `None` for a new tool.
    was: Option<u32>,
    tool: MillTool,
}

/// The window's draft: nothing changes until Save.
pub(super) struct State {
    rows: Vec<Row>,
    /// Go back to the Export G-Code window.
    back: bool,
    error: Option<String>,
}

pub(super) fn open(app: &mut CadApp, back: bool) {
    let rows = app.ui.mill_tools.iter().map(|t| Row { was: Some(t.number), tool: t.clone() }).collect();
    app.mill_tools_dlg = Some(State { rows, back, error: None });
    app.ui.dialog = Some(DIALOG.into());
}

pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(mut st) = app.mill_tools_dlg.take() else {
        *open = false;
        return;
    };
    let tools: Vec<MillTool> = st.rows.iter().map(|r| r.tool.clone()).collect();
    let why = problem(&tools);
    let (mut save, mut cancel) = (false, false);
    egui::Window::new(crate::tl!("Milling Tools"))
        .id(egui::Id::unique("cc_mill_tools_list"))
        .open(open)
        .collapsible(false)
        .resizable(true)
        .default_width((ctx.content_rect().width() - 40.0).clamp(200.0, 900.0))
        .show(ctx, |ui| {
            egui::ScrollArea::both().max_height((ctx.content_rect().height() - 260.0).max(120.0)).show(ui, |ui| table(ui, &mut st.rows));
            if ui.button(crate::tl!("Add Tool")).clicked() {
                let free = (1..).find(|n| tools.iter().all(|t| t.number != *n)).unwrap_or(1);
                st.rows.push(Row { was: None, tool: MillTool::numbered(free) });
            }
            ui.separator();
            if let Some(why) = why.as_ref().or(st.error.as_ref()) {
                let r = ui.colored_label(Tokens::get().warn, why);
                ui.ctx().accesskit_node_builder(r.id, |node| node.set_live(egui::accesskit::Live::Polite));
            }
            ui.horizontal(|ui| {
                save = ui.add_enabled(why.is_none(), egui::Button::new(crate::tl!("Save"))).clicked();
                cancel = ui.button(crate::tl!("Cancel")).clicked();
            });
        });
    cancel |= crate::framework::escape_pressed(ctx);
    if save && !cancel {
        match app.run("ui.milltools", json!({ "tools": tools })) {
            Ok(_) => {
                // Cuts set up with a tool that got another number go on using that tool.
                let renumbered: Vec<(u32, u32)> = st.rows.iter().filter_map(|r| Some((r.was?, r.tool.number))).collect();
                if let Some(g) = &mut app.gcode_dlg {
                    g.renumber(&renumbered);
                }
                *open = false;
            }
            Err(e) => st.error = Some(e),
        }
    }
    if cancel {
        *open = false;
    }
    if *open {
        app.mill_tools_dlg = Some(st);
    } else if st.back && app.gcode_dlg.is_some() {
        app.ui.dialog = Some(crate::gcodedlg::DIALOG.into());
    }
}

fn table(ui: &mut egui::Ui, rows: &mut Vec<Row>) {
    let mut delete = None;
    egui::Grid::new("cc_mill_tools_grid").striped(true).spacing([10.0, 6.0]).show(ui, |ui| {
        let columns = [
            crate::tl!("Tool no."),
            crate::tl!("Name"),
            crate::tl!("Diameter (mm)"),
            crate::tl!("Speed (rpm)"),
            crate::tl!("Feed (mm/min)"),
            crate::tl!("Plunge (mm/min)"),
        ];
        for title in columns {
            ui.strong(title);
        }
        ui.end_row();
        for (i, row) in rows.iter_mut().enumerate() {
            let t = &mut row.tool;
            // A screen reader hears the column and the tool, which the grid only shows by place.
            let of = format!("T{}", t.number);
            let cells = [
                ui.add(egui::DragValue::new(&mut t.number).speed(0.1).range(1..=9999)),
                ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(160.0)),
                ui.add(egui::DragValue::new(&mut t.diameter).speed(0.1).range(0.01..=500.0)),
                ui.add(egui::DragValue::new(&mut t.rpm).speed(100.0).range(1..=200_000)),
                ui.add(egui::DragValue::new(&mut t.feed).speed(10.0).range(1.0..=100_000.0)),
                ui.add(egui::DragValue::new(&mut t.plunge).speed(10.0).range(1.0..=100_000.0)),
            ];
            for (r, column) in cells.iter().zip(columns) {
                ui.ctx().accesskit_node_builder(r.id, |node| node.set_label(format!("{column}, {of}")));
            }
            let r = ui.button(crate::tl!("Delete"));
            ui.ctx().accesskit_node_builder(r.id, |node| node.set_label(format!("{}, {of}", crate::tl!("Delete"))));
            if r.clicked() {
                delete = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = delete {
        rows.remove(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use cadcraft_engine::Session;

    #[test]
    fn the_library_is_kept_and_a_bad_one_is_refused() {
        let mut app = CadApp::new(Session::new(), Services::default());
        let tool = |n: u32, d: f64| json!({ "number": n, "name": "x", "diameter": d, "rpm": 9000, "feed": 500.0, "plunge": 100.0 });
        app.run("ui.milltools", json!({ "tools": [tool(2, 3.0), tool(1, 6.0)] })).unwrap();
        let mut restored = CadApp::new(Session::new(), Services::default());
        restored.load_prefs(&app.prefs_json());
        assert_eq!(restored.ui.mill_tools, app.ui.mill_tools);
        assert_eq!(restored.ui.mill_tools.len(), 2);
        // Two tools with one number, or one without a size, would cut with the wrong tool.
        for bad in [json!([tool(1, 6.0), tool(1, 3.0)]), json!([tool(1, 0.0)])] {
            assert!(app.run("ui.milltools", json!({ "tools": bad })).is_err());
            restored.load_prefs(&json!({ "millTools": bad }).to_string());
        }
        assert_eq!(restored.ui.mill_tools, app.ui.mill_tools);
    }
}
