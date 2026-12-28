//! `gcode`: the contours of a drawing as G-code in millimetres.

use cadcraft_cam::contour::{Contours, contours, cut_moves};
use cadcraft_cam::postprocessor::generate_gcode;
use cadcraft_cam::tool::Tool;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, units_per_mm};

use crate::args::GcodeArgs;
use crate::error::Result;
use crate::output::{Streams, read_note_messages, report_new_folder, skipped_message, write_atomic};
use crate::{open, unicode};

/// Why a drawing gave no G-code.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GcodeError {
    #[error("{0}: the drawing doesn't say what its units are; give them with --units (mm, cm, m, in or ft)")]
    NoUnits(String),
    #[error("{0}: model space has no contours to cut")]
    NoContours(String),
}

pub(crate) fn run(args: &GcodeArgs, io: &mut Streams) -> Result {
    let name = unicode(&args.file)?;
    let mut s = Session::empty();
    open(&mut s, &args.file)?;
    let d = s.doc()?;
    for m in read_note_messages(d, name).into_iter().chain(skipped_message(d, name)) {
        io.errln(format_args!("{m}"));
    }
    let found = contours(d, scale(args, d, name, io)?);
    report_left_out(&found, name, io);
    if found.paths.is_empty() {
        return Err(GcodeError::NoContours(name.to_string()).into());
    }

    let tool = Tool {
        number: 1,
        name: format!("Fresa plana {:.1}mm", args.tool_diameter),
        diameter: args.tool_diameter,
        spindle_rpm: args.rpm,
        feed_rate: args.feed,
        plunge_rate: args.feed / 2.0,
    };
    let gcode = generate_gcode(&tool, &cut_moves(&found.paths, args.depth, args.safe_z), args.safe_z);
    match &args.output {
        Some(output) => {
            report_new_folder(write_atomic(output, gcode.as_bytes())?, io);
            io.errln(format_args!("wrote {} ({} contours)", output.display(), found.paths.len()));
        }
        None => io.outln(format_args!("{}", gcode.trim_end())),
    }
    Ok(())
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

fn report_left_out(found: &Contours, name: &str, io: &mut Streams) {
    if !found.unsupported.is_empty() {
        let list: Vec<String> = found.unsupported.iter().map(|(t, n)| format!("{t}: {n}")).collect();
        io.errln(format_args!("{name}: not in the G-code, no flat contour to follow ({})", list.join(", ")));
    }
    if found.hidden > 0 {
        io.errln(format_args!("{name}: not in the G-code, hidden or on a layer that is off, frozen or not plotted: {}", found.hidden));
    }
}
