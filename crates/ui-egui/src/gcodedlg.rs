//! Export G-Code: choose the side, tool and depth of the cut for the whole drawing or layer by
//! layer, then write the program with the registered GCODE command.

use cadcraft_cam::contour::cuttable_layers;
use cadcraft_cam::program::{self, CutSide, Direction, has_units, unit_code};
use cadcraft_cam::tool::Tool;
use cadcraft_engine::doc::Space;
use cadcraft_geom::{Bounds2, Vec2};
use egui::{Pos2, Shape, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::canvas::Xf;
use crate::milltools::MillTool;
use crate::theme::Tokens;
use crate::{CadApp, Pick};

pub(super) const DIALOG: &str = "gcode";
const UNITS: [&str; 5] = ["mm", "cm", "m", "in", "ft"];

/// The settings of one cut.
#[derive(Clone, PartialEq)]
struct Cut {
    side: CutSide,
    direction: Direction,
    /// The number of a tool of the library.
    tool: Option<u32>,
    /// As a Z: below 0.
    depth: f64,
    step: f64,
}

struct Layer {
    name: String,
    on: bool,
    cut: Cut,
}

/// The path drawn over the drawing, and what it was worked out from.
struct Preview {
    of: (u64, Option<&'static str>, Option<String>, Cut, f64),
    /// In drawing units and cutting order, or why there is none.
    paths: Result<Vec<Vec<Vec2>>, String>,
}

/// The program shown as text, and the settings it was made with.
struct Code {
    params: Value,
    text: String,
    /// Where each line of `text` is.
    lines: Vec<std::ops::Range<usize>>,
}

pub(super) struct State {
    /// The drawing the window was opened for.
    uid: u64,
    /// The unit chosen; `None`: the drawing's own.
    units: Option<&'static str>,
    declares_units: bool,
    safe_z: f64,
    by_layer: bool,
    whole: Cut,
    /// In cutting order.
    layers: Vec<Layer>,
    /// Whether the path of the whole drawing is shown, and the layer whose path is.
    show_whole: bool,
    show_layer: Option<String>,
    preview: Option<Preview>,
    code: Option<Code>,
    /// What the last export said, or why it failed.
    done: Option<Result<Vec<String>, String>>,
}

pub(super) fn open(app: &mut CadApp) {
    let Ok(st) = app.session.state() else { return };
    let d = st.shown_drawing();
    let first = Cut { side: CutSide::On, direction: Direction::Auto, tool: app.ui.mill_tools.first().map(|t| t.number), depth: -1.0, step: 1.0 };
    let layers = cuttable_layers(&d).into_iter().map(|name| Layer { name, on: true, cut: first.clone() }).collect();
    let declares_units = has_units(&d);
    app.gcode_dlg = Some(State {
        uid: st.uid,
        units: None,
        declares_units,
        safe_z: 5.0,
        by_layer: false,
        whole: first,
        layers,
        show_whole: false,
        show_layer: None,
        preview: None,
        code: None,
        done: None,
    });
    app.ui.dialog = Some(DIALOG.into());
}

impl State {
    /// The parameters of the GCODE command, but for the file.
    fn params(&self, tools: &[MillTool]) -> Value {
        let cut = |c: &Cut| {
            let mut v = json!({ "side": c.side.name(), "direction": c.direction.name(), "depth": c.depth, "step": c.step });
            if let Some(t) = tool_of(c, tools) {
                v["tool"] = json!(t.number);
                v["diameter"] = json!(t.diameter);
                v["rpm"] = json!(t.rpm);
                v["feed"] = json!(t.feed);
                v["plunge"] = json!(t.plunge);
            }
            v
        };
        let mut p = if self.by_layer {
            let cuts: Vec<Value> = self
                .layers
                .iter()
                .filter(|l| l.on)
                .map(|l| {
                    let mut c = cut(&l.cut);
                    c["layer"] = json!(l.name);
                    c
                })
                .collect();
            json!({ "cuts": cuts })
        } else {
            cut(&self.whole)
        };
        p["safeZ"] = json!(self.safe_z);
        if let Some(u) = self.units {
            p["units"] = json!(u);
        }
        p
    }

    /// The cuts to make.
    fn cuts(&self) -> Vec<&Cut> {
        if self.by_layer { self.layers.iter().filter(|l| l.on).map(|l| &l.cut).collect() } else { vec![&self.whole] }
    }

    /// The cut whose path is shown, with its layer.
    fn shown(&self) -> Option<(Option<&str>, &Cut)> {
        if !self.by_layer {
            return self.show_whole.then_some((None, &self.whole));
        }
        self.layers.iter().find(|l| Some(&l.name) == self.show_layer.as_ref()).map(|l| (Some(l.name.as_str()), &l.cut))
    }

    /// Work out the path to show again when what it depends on changed.
    fn refresh_preview(&mut self, app: &CadApp, tools: &[MillTool]) {
        let Some((layer, c)) = self.shown() else {
            self.preview = None;
            return;
        };
        let (Ok(st), Some(t)) = (app.session.state(), tool_of(c, tools)) else {
            self.preview = None;
            return;
        };
        let of = (st.revision, self.units, layer.map(str::to_string), c.clone(), t.diameter);
        if self.preview.as_ref().is_some_and(|p| p.of == of) {
            return;
        }
        let cut = program::Cut {
            layer: of.2.clone(),
            tool: Tool::flat(t.number, t.diameter, t.rpm, t.feed),
            side: c.side,
            direction: c.direction,
            depth: c.depth.abs(),
            step: Some(c.step),
        };
        let paths = program::preview(&st.shown_drawing(), self.units.and_then(unit_code), &cut)
            .map(|paths| {
                let finely = |p: &cadcraft_cam::path::Path| {
                    // Fine enough for the size of what is drawn, whatever its unit.
                    let size = Bounds2::from_points(p.points(f64::INFINITY));
                    p.points(size.width().max(size.height()) * 1e-4)
                };
                paths.iter().map(finely).collect()
            })
            .map_err(|e| e.to_string());
        self.preview = Some(Preview { of, paths });
    }

    fn ready(&self, tools: &[MillTool]) -> bool {
        let cuts = self.cuts();
        (self.declares_units || self.units.is_some()) && !cuts.is_empty() && cuts.iter().all(|c| tool_of(c, tools).is_some())
    }

    /// Follow tools whose number changed, given as (old, new).
    pub(super) fn renumber(&mut self, numbers: &[(u32, u32)]) {
        for c in self.layers.iter_mut().map(|l| &mut l.cut).chain(std::iter::once(&mut self.whole)) {
            // A tool that was deleted leaves the cut without one.
            c.tool = c.tool.and_then(|n| numbers.iter().find(|(old, _)| *old == n)).map(|(_, new)| *new);
        }
    }
}

fn tool_of<'a>(c: &Cut, tools: &'a [MillTool]) -> Option<&'a MillTool> {
    tools.iter().find(|t| Some(t.number) == c.tool)
}

pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(mut st) = app.gcode_dlg.take() else {
        *open = false;
        return;
    };
    // The layers listed are of the drawing it was opened on.
    if app.session.state().ok().map(|d| d.uid) != Some(st.uid) {
        *open = false;
        return;
    }
    let (mut export, mut close, mut edit_tools, mut view) = (false, false, false, false);
    let tools = app.ui.mill_tools.clone();
    let screen = ctx.content_rect();
    // Wide enough for every column, as far as the screen goes.
    let width = (screen.width() - 40.0).clamp(200.0, 1040.0);
    let window = egui::Window::new(crate::tl!("Export G-Code")).id(egui::Id::unique("cc_gcode_export")).open(open);
    window.collapsible(false).resizable(true).default_width(width).show(ctx, |ui| {
        ui.horizontal(|ui| {
            let label = ui.label(crate::tl!("Drawing units"));
            let own = if st.declares_units { crate::tl!("As in the drawing") } else { crate::tl!("(select)") };
            egui::ComboBox::from_id_salt("cc_gcode_units")
                .selected_text(st.units.unwrap_or(own))
                .show_ui(ui, |ui| {
                    if st.declares_units {
                        ui.selectable_value(&mut st.units, None, own);
                    }
                    for u in UNITS {
                        ui.selectable_value(&mut st.units, Some(u), u);
                    }
                })
                .response
                .labelled_by(label.id);
            let label = ui.label(crate::tl!("Safe height (mm)"));
            ui.add(egui::DragValue::new(&mut st.safe_z).speed(0.5).range(0.1..=1000.0)).labelled_by(label.id);
        });
        if !st.declares_units && st.units.is_none() {
            ui.colored_label(Tokens::get().warn, crate::tl!("The drawing doesn't say what its units are. Choose them."));
        }
        ui.horizontal(|ui| {
            ui.radio_value(&mut st.by_layer, false, crate::tl!("Whole drawing"));
            ui.radio_value(&mut st.by_layer, true, crate::tl!("By layer"));
        });
        ui.separator();
        egui::ScrollArea::both().max_height((screen.height() - 360.0).max(120.0)).show(ui, |ui| cuts_table(ui, &mut st, &tools));
        if let Some(Preview { paths: Err(why), .. }) = &st.preview {
            ui.colored_label(Tokens::get().warn, crate::tf!("No path to show: {why}", why = why));
        }
        if st.cuts().iter().any(|c| tool_of(c, &tools).is_none()) {
            ui.colored_label(Tokens::get().warn, crate::tl!("Choose a tool for every cut. Tools... adds them."));
        }
        ui.separator();
        ui.weak(crate::tl!("Click a name in the first column to see its path on the drawing. The arrows point the way the tool cuts."));
        ui.weak(crate::tl!("Outside keeps the part: it cuts round the outline and inside the holes. Inside cuts an opening."));
        if st.by_layer {
            ui.weak(crate::tl!("Layers are cut from top to bottom. Holes on a layer of their own need Inside."));
        }
        show_result(ui, &st);
        ui.horizontal(|ui| {
            export = ui.add_enabled(st.ready(&tools), egui::Button::new(crate::tl!("Export..."))).clicked();
            view = ui.add_enabled(st.ready(&tools), egui::Button::new(crate::tl!("View G-Code"))).clicked();
            edit_tools = ui.button(crate::tl!("Tools...")).clicked();
            close = ui.button(crate::tl!("Close")).clicked();
        });
    });
    if crate::framework::escape_pressed(ctx) {
        // Escape closes the text first, then the settings.
        close |= st.code.take().is_none();
    }
    if close {
        *open = false;
    }
    if !*open {
        return;
    }
    let params = st.params(&tools);
    st.refresh_preview(app, &tools);
    if st.preview.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if export {
        st.done = None;
    }
    if view {
        // Without a file GCODE gives the program back as text.
        match app.session.execute("gcode", &params) {
            Ok(r) => {
                st.code = Some(Code::new(params.clone(), r["gcode"].as_str().unwrap_or_default()));
                st.done = None;
            }
            Err(e) => {
                st.code = None;
                st.done = Some(Err(e.to_string()));
            }
        }
    }
    code_window(ctx, &mut st.code, &params);
    app.gcode_dlg = Some(st);
    if export {
        start_export(app, params);
    } else if edit_tools {
        crate::milltools::open(app, true);
    }
}

impl Code {
    fn new(params: Value, text: &str) -> Code {
        let mut at = 0;
        let mut lines = Vec::new();
        for l in text.split_inclusive('\n') {
            lines.push(at..at + l.trim_end().len());
            at += l.len();
        }
        Code { params, text: text.to_string(), lines }
    }
}

/// The program as text, to read or copy; `params` are the settings as they are now.
fn code_window(ctx: &egui::Context, code: &mut Option<Code>, params: &Value) {
    let Some(c) = code else { return };
    let mut open = true;
    let window = egui::Window::new(crate::tl!("G-Code")).id(egui::Id::unique("cc_gcode_program")).open(&mut open);
    // As wide as the longest line and as tall as the screen allows.
    let screen = ctx.content_rect();
    let font = egui::TextStyle::Monospace.resolve(&ctx.global_style());
    let letter = ctx.fonts_mut(|f| f.glyph_width(&font, 'M'));
    let longest = c.lines.iter().map(|l| l.len()).max().unwrap_or(0) as f32;
    let size = vec2((longest * letter + 60.0).clamp(420.0, (screen.width() - 40.0).max(420.0)), (screen.height() - 120.0).max(200.0));
    let at = pos2((screen.right() - size.x - 30.0).max(screen.left()), screen.top() + 40.0);
    window.collapsible(false).resizable(true).default_size(size).default_pos(at).show(ctx, |ui| {
        ui.horizontal(|ui| {
            if ui.button(crate::tl!("Copy")).clicked() {
                ui.ctx().copy_text(c.text.clone());
            }
            ui.weak(crate::tf!("Lines: {n}", n = c.lines.len()));
        });
        if c.params != *params {
            ui.colored_label(Tokens::get().warn, crate::tl!("The settings have changed. Press View G-Code again to update this."));
        }
        ui.separator();
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        // Only the lines in view are laid out: a program can have many thousands.
        egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, height, c.lines.len(), |ui, rows| {
            for line in rows.filter_map(|i| c.text.get(c.lines.get(i)?.clone())) {
                ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
            }
        });
    });
    if !open {
        *code = None;
    }
}

/// The settings: one row for the whole drawing, or one for each layer.
fn cuts_table(ui: &mut egui::Ui, st: &mut State, tools: &[MillTool]) {
    let mut up = None;
    egui::Grid::new("cc_gcode_cuts").striped(true).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.strong(if st.by_layer { crate::tl!("Layer") } else { crate::tl!("Path") });
        for title in
            [crate::tl!("Side"), crate::tl!("Direction"), crate::tl!("Tool"), crate::tl!("Final depth Z (mm)"), crate::tl!("Step per pass (mm)")]
        {
            ui.strong(title);
        }
        ui.end_row();
        if !st.by_layer {
            ui.toggle_value(&mut st.show_whole, crate::tl!("Whole drawing"));
            cut_row(ui, "", &mut st.whole, tools);
            ui.end_row();
            return;
        }
        for (i, l) in st.layers.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let r = ui.checkbox(&mut l.on, "").on_hover_text(crate::tl!("Cut this layer"));
                ui.ctx().accesskit_node_builder(r.id, |node| node.set_label(format!("{}, {}", crate::tl!("Cut this layer"), l.name)));
                let shown = st.show_layer.as_ref() == Some(&l.name);
                if ui.selectable_label(shown, &l.name).clicked() {
                    st.show_layer = (!shown).then(|| l.name.clone());
                }
            });
            cut_row(ui, &l.name, &mut l.cut, tools);
            if ui.add_enabled(i > 0, egui::Button::new(crate::tl!("Move Up"))).clicked() {
                up = Some(i);
            }
            ui.end_row();
        }
    });
    if st.by_layer && st.layers.is_empty() {
        ui.label(crate::tl!("No layer has contours to cut."));
    }
    if let Some(i) = up {
        st.layers.swap(i, i - 1);
    }
}

fn side_label(side: CutSide) -> &'static str {
    match side {
        CutSide::On => crate::tl!("On the line"),
        CutSide::Outside => crate::tl!("Outside"),
        CutSide::Inside => crate::tl!("Inside"),
    }
}

fn direction_label(direction: Direction) -> &'static str {
    match direction {
        Direction::Auto => crate::tl!("Automatic"),
        Direction::Clockwise => crate::tl!("Clockwise"),
        Direction::Counterclockwise => crate::tl!("Counterclockwise"),
    }
}

/// The controls of one cut, a grid cell each; `layer` tells the rows apart.
fn cut_row(ui: &mut egui::Ui, layer: &str, c: &mut Cut, tools: &[MillTool]) {
    // A screen reader hears the column and the layer, which the grid only shows by place.
    let name = |ui: &egui::Ui, r: &egui::Response, column: &str| {
        let text = if layer.is_empty() { column.to_string() } else { format!("{column}, {layer}") };
        ui.ctx().accesskit_node_builder(r.id, |node| node.set_label(text));
    };
    let r = egui::ComboBox::from_id_salt(("cc_gcode_side", layer)).selected_text(side_label(c.side)).show_ui(ui, |ui| {
        for side in CutSide::ALL {
            ui.selectable_value(&mut c.side, side, side_label(side));
        }
    });
    name(ui, &r.response, crate::tl!("Side"));
    let r = egui::ComboBox::from_id_salt(("cc_gcode_direction", layer)).width(130.0).selected_text(direction_label(c.direction));
    let r = r.show_ui(ui, |ui| {
        for direction in Direction::ALL {
            ui.selectable_value(&mut c.direction, direction, direction_label(direction));
        }
    });
    name(ui, &r.response, crate::tl!("Direction"));
    let chosen = tool_of(c, tools).map_or_else(|| crate::tl!("(select)").to_string(), MillTool::label);
    let r = egui::ComboBox::from_id_salt(("cc_gcode_tool", layer)).width(220.0).selected_text(chosen).show_ui(ui, |ui| {
        for t in tools {
            ui.selectable_value(&mut c.tool, Some(t.number), t.label());
        }
    });
    name(ui, &r.response, crate::tl!("Tool"));
    let r = ui.add(egui::DragValue::new(&mut c.depth).speed(0.1).range(-1000.0..=1000.0));
    name(ui, &r, crate::tl!("Final depth Z (mm)"));
    // 9 typed for a depth means Z -9.
    if !r.has_focus() && !r.dragged() && c.depth > 0.0 {
        c.depth = -c.depth;
    }
    let r = ui.add(egui::DragValue::new(&mut c.step).speed(0.1).range(0.01..=1000.0));
    name(ui, &r, crate::tl!("Step per pass (mm)"));
}

fn show_result(ui: &mut egui::Ui, st: &State) {
    // Focus stays on the button, so the outcome is announced.
    let announce = |ui: &egui::Ui, r: &egui::Response| {
        ui.ctx().accesskit_node_builder(r.id, |node| node.set_live(egui::accesskit::Live::Assertive));
    };
    match &st.done {
        None => {}
        Some(Err(error)) => {
            let r = ui.colored_label(Tokens::get().warn, crate::tf!("Export failed: {error}", error = error));
            announce(ui, &r);
        }
        Some(Ok(lines)) => {
            let r = ui.label(lines.join("\n"));
            announce(ui, &r);
        }
    }
}

/// Ask for the file, write the program to it and keep what the command said for the window.
fn start_export(app: &mut CadApp, params: Value) {
    let title = app.session.state().map(|s| s.title.clone()).unwrap_or_default();
    let stem = std::path::Path::new(&title).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty());
    let name = format!("{}.nc", stem.unwrap_or_else(|| "Drawing".into()));
    let picked = app.pick_then(Pick::Save(name), move |app, path| {
        let mut params = params;
        params["path"] = json!(path);
        let result = app.run("gcode", params);
        if let Some(st) = &mut app.gcode_dlg {
            st.done = Some(result.as_ref().map(said).map_err(Clone::clone));
        }
        result
    });
    let failed = match picked {
        Some(Err(e)) => Some(e),
        Some(Ok(_)) => None,
        None => crate::exchange::no_picker(app, "GCODE", r#"gcode {"path": "part.nc", "side": "outside", "depth": -9, "step": 3}"#).err(),
    };
    if let (Some(e), Some(st)) = (failed, &mut app.gcode_dlg) {
        st.done = Some(Err(e));
    }
}

/// The message and warnings of a GCODE result.
fn said(r: &Value) -> Vec<String> {
    let warnings = r["warnings"].as_array().into_iter().flatten();
    std::iter::once(&r["message"]).chain(warnings).filter_map(Value::as_str).map(str::to_string).collect()
}

/// Draw the path of the cut picked in the window over the drawing: where the tool's centre goes,
/// where it starts, and arrows along the way it cuts.
pub(crate) fn paint(app: &CadApp, painter: &egui::Painter, xf: &Xf) {
    const ARROW_EVERY: f32 = 70.0;
    if app.ui.dialog.as_deref() != Some(DIALOG) {
        return;
    }
    let Some(st) = &app.gcode_dlg else { return };
    let Some(Preview { paths: Ok(paths), .. }) = &st.preview else { return };
    // Paths are of the drawing's model space.
    if !app.session.state().is_ok_and(|s| s.uid == st.uid && s.space == Space::Model) {
        return;
    }
    let color = Tokens::get().toolpath;
    let clip = painter.clip_rect().expand(20.0);
    let seen = Bounds2::new(Vec2::new(clip.left().into(), clip.top().into()), Vec2::new(clip.right().into(), clip.bottom().into()));
    for path in paths {
        let on_screen: Vec<Vec2> = path.iter().map(|p| xf.to_screen(*p)).map(|p| Vec2::new(p.x.into(), p.y.into())).collect();
        // Only what is in view, so a close zoom doesn't draw arrows by the million.
        for piece in cadcraft_render::clip::clip_polyline(&on_screen, &seen) {
            let points: Vec<Pos2> = piece.iter().map(|p| pos2(p.x as f32, p.y as f32)).collect();
            let length: f32 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
            // The first arrow in the middle of a short path, so each shows its direction.
            let mut next = length.min(ARROW_EVERY) / 2.0;
            let mut done = 0.0;
            for w in points.windows(2) {
                let (from, along) = (w[0], w[1] - w[0]);
                let step = along.length();
                while step > 0.0 && next <= done + step {
                    painter.add(arrow(from + along * ((next - done) / step), along / step, color));
                    next += ARROW_EVERY;
                }
                done += step;
            }
            painter.add(Shape::line(points, Stroke::new(2.5, color)));
        }
        if let Some(start) = path.first() {
            painter.circle_filled(xf.to_screen(*start), 5.0, color);
        }
    }
}

/// An arrowhead at `at` pointing along the unit vector `dir`.
fn arrow(at: Pos2, dir: egui::Vec2, color: egui::Color32) -> Shape {
    let side = vec2(-dir.y, dir.x) * 6.0;
    Shape::convex_polygon(vec![at + dir * 9.0, at - dir * 5.0 + side, at - dir * 5.0 - side], color, Stroke::NONE)
}
