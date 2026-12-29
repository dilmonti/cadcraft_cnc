//! `gcode`: the contours of a drawing as G-code in millimetres.

use cadcraft_cam::contour::{Contours, contours, cut_moves, pass_depths, same_layer};
use cadcraft_cam::join::join_ends;
use cadcraft_cam::offset::{OffsetError, Side, compensate};
use cadcraft_cam::postprocessor::{Operation, generate_gcode};
use cadcraft_cam::tool::Tool;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, units_per_mm};
use cadcraft_engine::geom::Vec2;

use crate::args::{CutSide, GcodeArgs, LayerOp};
use crate::error::{CliError, Result};
use crate::output::{Streams, read_note_messages, report_new_folder, skipped_message, write_atomic};
use crate::{open, unicode};

/// Why a drawing gave no G-code. The text is the drawing's name, with the layer when one was asked for.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GcodeError {
    #[error("{0}: the drawing doesn't say what its units are; give them with --units (mm, cm, m, in or ft)")]
    NoUnits(String),
    #[error("{0}: the drawing has no such layer")]
    NoLayer(String),
    #[error("{0}: no contours to cut in model space")]
    NoContours(String),
    #[error("{place}: {source}; fix the drawing, or cut on the line with side on")]
    Offset { place: String, source: OffsetError },
    #[error("{0}: the tool doesn't fit inside any contour")]
    TooSmall(String),
}

/// One cut with every option settled.
struct Cut {
    /// `None`: every layer.
    layer: Option<String>,
    tool: Tool,
    side: CutSide,
    passes: Vec<f64>,
}

pub(crate) fn run(args: &GcodeArgs, io: &mut Streams) -> Result {
    let cuts = cuts(args)?;
    let name = unicode(&args.file)?;
    let mut s = Session::empty();
    open(&mut s, &args.file)?;
    let d = s.doc()?;
    for m in read_note_messages(d, name).into_iter().chain(skipped_message(d, name)) {
        io.errln(format_args!("{m}"));
    }
    let units_per_mm = scale(args, d, name, io)?;
    report_other_layers(d, &cuts, name, io);

    let mut count = 0usize;
    let mut operations = Vec::new();
    for cut in cuts {
        let place = cut.layer.as_ref().map_or_else(|| name.to_string(), |l| format!("{name}: layer {l}"));
        if cut.layer.as_ref().is_some_and(|l| d.layer(l).is_none()) {
            return Err(GcodeError::NoLayer(place).into());
        }
        let found = contours(d, units_per_mm, cut.layer.as_deref());
        report_left_out(&found, &place, io);
        if found.paths.is_empty() {
            return Err(GcodeError::NoContours(place).into());
        }
        let paths = tool_paths(&cut, join_ends(found.paths), &place, io)?;
        count = count.saturating_add(paths.len());
        operations.push(Operation { moves: cut_moves(&paths, &cut.passes, args.safe_z), tool: cut.tool });
    }
    if operations.windows(2).any(|w| w.first().map(|o| o.tool.number) != w.get(1).map(|o| o.tool.number)) {
        io.errln(format_args!("{name}: the program changes tools with M06 and sets no tool length offset; Z 0 must hold for every tool"));
    }

    let gcode = generate_gcode(&operations, args.safe_z);
    match &args.output {
        Some(output) => {
            report_new_folder(write_atomic(output, gcode.as_bytes())?, io);
            io.errln(format_args!("wrote {} ({count} paths)", output.display()));
        }
        None => io.outln(format_args!("{}", gcode.trim_end())),
    }
    Ok(())
}

/// The cuts `args` asks for, in order: one per `--op`, or one of every layer.
fn cuts(args: &GcodeArgs) -> Result<Vec<Cut>> {
    let usage = |m: String| Err(CliError::Usage(m));
    let tools = if args.tool.is_empty() { vec![(1, args.tool_diameter)] } else { args.tool.clone() };
    for (i, (n, _)) in tools.iter().enumerate() {
        if tools.iter().skip(i + 1).any(|(m, _)| m == n) {
            return usage(format!("--tool gives tool {n} twice"));
        }
    }
    let every_layer = LayerOp { layer: String::new(), tool: None, side: args.side, depth: None, step: None, rpm: None, feed: None };
    let ops = if args.op.is_empty() { std::slice::from_ref(&every_layer) } else { &args.op };
    let mut out = Vec::new();
    for op in ops {
        let found = match op.tool {
            Some(n) => tools.iter().find(|(m, _)| *m == n),
            None => tools.first().filter(|_| tools.len() == 1),
        };
        let Some((number, diameter)) = found.copied() else {
            return usage(match op.tool {
                Some(n) => format!("--op {}: no --tool defines tool {n}", op.layer),
                None => "with several --tool, say which layer each one cuts: --op LAYER,tool=N".to_string(),
            });
        };
        let depth = op.depth.unwrap_or(args.depth);
        let Some(passes) = pass_depths(depth, op.step.or(args.step)) else {
            return usage(format!("a depth of {depth} mm takes too many passes with that step"));
        };
        let feed = op.feed.unwrap_or(args.feed);
        let tool = Tool {
            number,
            name: format!("Fresa plana {diameter:.1}mm"),
            diameter,
            spindle_rpm: op.rpm.unwrap_or(args.rpm),
            feed_rate: feed,
            plunge_rate: feed / 2.0,
        };
        out.push(Cut { layer: (!args.op.is_empty()).then(|| op.layer.clone()), tool, side: op.side, passes });
    }
    Ok(out)
}

/// The paths of the tool's centre along `contours`, on the side `cut` names.
fn tool_paths(cut: &Cut, contours: Vec<Vec<Vec2>>, place: &str, io: &mut Streams) -> Result<Vec<Vec<Vec2>>> {
    let side = match cut.side {
        CutSide::On => return Ok(contours),
        CutSide::Outside => Side::Outside,
        CutSide::Inside => Side::Inside,
    };
    let done = compensate(&contours, cut.tool.radius(), side).map_err(|source| GcodeError::Offset { place: place.to_string(), source })?;
    if done.paths.is_empty() {
        return Err(GcodeError::TooSmall(place.to_string()).into());
    }
    if done.too_small > 0 {
        io.errln(format_args!("{place}: not in the G-code, contours the tool doesn't fit inside: {}", done.too_small));
    }
    io.errln(format_args!("{place}: contours cut on the outside: {}, on the inside: {}", done.outside, done.inside));
    Ok(done.paths)
}

/// Drawing units per millimetre: `--units` when given, else what the drawing declares.
fn scale(args: &GcodeArgs, d: &Drawing, name: &str, io: &mut Streams) -> Result<f64> {
    let declared = units_per_mm(d.header.i64("INSUNITS", 0));
    let given = args.units.and_then(|u| units_per_mm(u.insunits()));
    if let (Some(g), Some(f)) = (given, declared)
        && g != f
    {
        io.errln(format_args!("{name}: --units replaces the units the drawing declares"));
    }
    given.or(declared).ok_or_else(|| GcodeError::NoUnits(name.to_string()).into())
}

fn report_left_out(found: &Contours, place: &str, io: &mut Streams) {
    if !found.unsupported.is_empty() {
        let list: Vec<String> = found.unsupported.iter().map(|(t, n)| format!("{t}: {n}")).collect();
        io.errln(format_args!("{place}: not in the G-code, no flat contour to follow ({})", list.join(", ")));
    }
    if found.hidden > 0 {
        io.errln(format_args!("{place}: not in the G-code, hidden or on a layer that is off, frozen or not plotted: {}", found.hidden));
    }
}

/// Name the layers with entities that no `--op` cuts.
fn report_other_layers(d: &Drawing, cuts: &[Cut], name: &str, io: &mut Streams) {
    let cut = |layer: &str| cuts.iter().any(|c| c.layer.as_ref().is_none_or(|l| same_layer(l, layer)));
    let left: std::collections::BTreeSet<&str> = d.model.iter().map(|e| e.common.layer.as_str()).filter(|l| !cut(l)).collect();
    if !left.is_empty() {
        io.errln(format_args!("{name}: layers no --op cuts: {}", left.into_iter().collect::<Vec<_>>().join(", ")));
    }
}
