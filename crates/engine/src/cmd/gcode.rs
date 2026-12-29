//! GCODE: the contours of model space as a G-code program for a milling machine
//! ([`cadcraft_cam::program`]).

use cadcraft_cam::program::{Cut, CutSide, Direction, program, unit_code};
use cadcraft_cam::tool::Tool;
use serde_json::{Value, json};

use super::{CommandSpec, bad, size_param, str_param};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("gcode", "Export G-Code...", run_gcode)
            .menu(&["File", "Export G-Code..."])
            .params("{path? (else returns the program as text in `gcode`), units?: mm|cm|m|in|ft (default: the drawing's own; required when it has none), safeZ?: mm (default 5), side?: on|outside|inside (default on; outside keeps the part: round its outline and inside its holes), direction?: auto|cw|ccw (default auto; which way round closed contours are cut, seen from above), depth?: final depth in mm, 9 or -9 (default 1), step?: mm deeper each pass (default: one pass), tool?: number (default 1), diameter?: mm (default 6), rpm?: (default 12000), feed?: mm/min (default 800), plunge?: mm/min going down (default half of feed), cuts?: [{layer, side?, direction?, depth?, step?, tool?, diameter?, rpm?, feed?, plunge?}] (only these layers, in this order; what an entry leaves out comes from the values above, except side, which is on)} → {paths, path? | gcode, warnings?: what is left out and what to check before cutting}")
            .noundo(),
    ]
}

fn run_gcode(s: &mut Session, p: &Value) -> Result<Value> {
    let units = match str_param(p, "units") {
        Some(u) => Some(unit_code(u).ok_or_else(|| bad("gcode", "`units` must be mm, cm, m, in or ft"))?),
        None => None,
    };
    let safe_z = size_param("gcode", p, "safeZ", false)?.unwrap_or(5.0);
    let every_layer = cut(p, &Value::Null, None)?;
    let cuts = match p.get("cuts").filter(|v| !v.is_null()) {
        None => vec![every_layer],
        Some(v) => v
            .as_array()
            .ok_or_else(|| bad("gcode", "`cuts` must be a list"))?
            .iter()
            .map(|c| {
                let layer = str_param(c, "layer").ok_or_else(|| bad("gcode", "each of `cuts` needs a `layer`"))?;
                cut(c, p, Some(layer.to_string()))
            })
            .collect::<Result<_>>()?,
    };
    let mut notes = Vec::new();
    let made = program(&s.state()?.shown_drawing(), units, &cuts, safe_z, &mut notes);
    let made = match made {
        Ok(made) => made,
        Err(e) => {
            // What was left out is often why nothing could be cut.
            for note in notes {
                s.echo(note);
            }
            return Err(bad("gcode", e.to_string()));
        }
    };
    let path = str_param(p, "path");
    let folder = path.and_then(super::file::new_folder);
    let mut r = match path {
        Some(path) => {
            super::exchange::write_file("gcode", path, made.gcode.as_bytes())?;
            json!({ "path": path, "paths": made.paths, "message": format!("Exported to {path}") })
        }
        None => json!({ "gcode": made.gcode, "paths": made.paths }),
    };
    super::file::report_new_folder(s, &mut r, folder);
    super::file::report_notes(s, &mut r, notes);
    Ok(r)
}

/// The cut `c` describes, with what it leaves out taken from `defaults`.
fn cut(c: &Value, defaults: &Value, layer: Option<String>) -> Result<Cut> {
    let size = |key: &str| Ok::<_, crate::EngineError>(size_param("gcode", c, key, false)?.or(size_param("gcode", defaults, key, false)?));
    let whole = |key: &str, default: u32| match c.get(key).filter(|v| !v.is_null()).or(defaults.get(key).filter(|v| !v.is_null())) {
        None => Ok(default),
        Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad("gcode", format!("`{key}` must be a whole number"))),
    };
    // A depth is below Z 0 whether or not it is written with its sign.
    let depth = match c.get("depth").filter(|v| !v.is_null()).or(defaults.get("depth").filter(|v| !v.is_null())) {
        None => 1.0,
        Some(v) => v.as_f64().ok_or_else(|| bad("gcode", "`depth` must be a number"))?.abs(),
    };
    let side = match c.get("side").filter(|v| !v.is_null()) {
        None => CutSide::On,
        Some(v) => v.as_str().and_then(CutSide::parse).ok_or_else(|| bad("gcode", "`side` must be on, outside or inside"))?,
    };
    let direction = match c.get("direction").filter(|v| !v.is_null()).or(defaults.get("direction").filter(|v| !v.is_null())) {
        None => Direction::Auto,
        Some(v) => v.as_str().and_then(Direction::parse).ok_or_else(|| bad("gcode", "`direction` must be auto, cw or ccw"))?,
    };
    let mut tool = Tool::flat(whole("tool", 1)?, size("diameter")?.unwrap_or(6.0), whole("rpm", 12_000)?, size("feed")?.unwrap_or(800.0));
    if let Some(plunge) = size("plunge")? {
        tool.plunge_rate = plunge;
    }
    Ok(Cut { layer, tool, side, direction, depth, step: size("step")? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layer_is_cut_with_its_own_values_and_the_common_ones() {
        let mut s = Session::new();
        s.execute("circle", &json!({ "center": [0, 0], "radius": 20 })).unwrap();
        let depths = |v: &Value| {
            let mut z: Vec<String> =
                v["gcode"].as_str().unwrap().lines().filter_map(|l| Some(l.split(" Z-").nth(1)?.split(' ').next()?.to_string())).collect();
            z.dedup();
            z
        };
        let r = s.execute("gcode", &json!({ "units": "mm", "depth": -9, "step": 3, "side": "outside" })).unwrap();
        assert_eq!(depths(&r), ["3.000", "6.000", "9.000"]);
        let r = s.execute("gcode", &json!({ "units": "mm", "depth": -9, "step": 3, "cuts": [{ "layer": "0", "depth": 4 }] })).unwrap();
        assert_eq!(depths(&r), ["3.000", "4.000"]);
        // The other way round is the other arc code, and only that one.
        for (direction, code, other) in [("cw", "G02", "G03"), ("ccw", "G03", "G02")] {
            let r = s.execute("gcode", &json!({ "units": "mm", "direction": direction })).unwrap();
            let text = r["gcode"].as_str().unwrap();
            assert!(text.contains(code) && !text.contains(other), "{text}");
        }
        assert!(s.execute("gcode", &json!({ "units": "mm", "cuts": [] })).is_err());
        assert!(s.execute("gcode", &json!({ "units": "mm", "side": "left" })).is_err());
    }
}
