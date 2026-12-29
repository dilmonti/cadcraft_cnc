//! `gcode`: the contours of a drawing as G-code in millimetres ([`cadcraft_cam::program`]).

use cadcraft_cam::program::{Cut, program};
use cadcraft_cam::tool::Tool;
use cadcraft_engine::Session;

use crate::args::{DrawingUnits, GcodeArgs, LayerOp};
use crate::error::{CliError, Result};
use crate::output::{Streams, read_note_messages, report_new_folder, skipped_message, write_atomic};
use crate::{open, unicode};

pub(crate) fn run(args: &GcodeArgs, io: &mut Streams) -> Result {
    let cuts = cuts(args)?;
    let name = unicode(&args.file)?;
    let mut s = Session::empty();
    open(&mut s, &args.file)?;
    let d = s.doc()?;
    for m in read_note_messages(d, name).into_iter().chain(skipped_message(d, name)) {
        io.errln(format_args!("{m}"));
    }
    let mut notes = Vec::new();
    let made = program(d, args.units.and_then(DrawingUnits::insunits), &cuts, args.safe_z, &mut notes);
    for note in notes {
        io.errln(format_args!("{name}: {note}"));
    }
    let made = made.map_err(|source| CliError::Gcode { file: name.to_string(), source })?;
    match &args.output {
        Some(output) => {
            report_new_folder(write_atomic(output, made.gcode.as_bytes())?, io);
            io.errln(format_args!("wrote {} ({} paths)", output.display(), made.paths));
        }
        None => io.outln(format_args!("{}", made.gcode.trim_end())),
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
    let every_layer = LayerOp { layer: String::new(), tool: None, side: args.side, direction: None, depth: None, step: None, rpm: None, feed: None };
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
        out.push(Cut {
            layer: (!args.op.is_empty()).then(|| op.layer.clone()),
            tool: Tool::flat(number, diameter, op.rpm.unwrap_or(args.rpm), op.feed.unwrap_or(args.feed)),
            side: op.side.into(),
            direction: op.direction.unwrap_or(args.direction).into(),
            depth: op.depth.unwrap_or(args.depth),
            step: op.step.or(args.step),
        });
    }
    Ok(out)
}
