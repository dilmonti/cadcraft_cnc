//! `gcode` cuts a drawing at its real size and says what it leaves out.

use std::process::{Command, Output};

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cc-cli-gcode-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).expect("create scratch dir");
        Scratch(dir)
    }

    /// Run `gcode` on a DXF with `$INSUNITS` `units` (none: no header) and these entities.
    fn gcode(&self, units: Option<i64>, entities: &str, extra: &[&str]) -> Output {
        let header = units.map(|u| format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n{u}\n0\nENDSEC\n")).unwrap_or_default();
        let file = self.0.join("in.dxf");
        std::fs::write(&file, format!("{header}0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n")).unwrap();
        Command::new(env!("CARGO_BIN_EXE_cadcraft-cli")).arg("gcode").arg(file).args(extra).output().unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const LINE: &str = "0\nLINE\n8\n0\n10\n0\n20\n0\n11\n2\n21\n0\n";
const CIRCLE: &str = "0\nCIRCLE\n8\n0\n10\n0\n20\n0\n40\n10\n";
const TEXT: &str = "0\nTEXT\n8\n0\n10\n0\n20\n0\n40\n1\n1\nhi\n";
const SLOPE: &str = "0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n2\n21\n0\n31\n9\n";

/// The X and Y of every cutting move.
fn cuts(out: &Output) -> Vec<(f64, f64)> {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let word = |l: &str, c: char| l.split_whitespace().find_map(|w| w.strip_prefix(c)).unwrap().parse::<f64>().unwrap();
    text.lines().filter(|l| ["G01", "G02", "G03"].iter().any(|g| l.starts_with(g))).map(|l| (word(l, 'X'), word(l, 'Y'))).collect()
}

fn reach(out: &Output) -> f64 {
    cuts(out).iter().fold(0.0, |a, p| a.max(p.0))
}

#[test]
fn a_drawing_is_cut_at_its_real_size() {
    let s = Scratch::new("units");
    assert!((reach(&s.gcode(Some(4), LINE, &[])) - 2.0).abs() < 1e-3);
    assert!((reach(&s.gcode(Some(1), LINE, &[])) - 50.8).abs() < 1e-3);
    // --units wins over the drawing's own, and says so.
    let out = s.gcode(Some(1), LINE, &["--units", "cm"]);
    assert!((reach(&out) - 20.0).abs() < 1e-3);
    assert!(String::from_utf8_lossy(&out.stderr).contains("units"));
}

#[test]
fn a_drawing_without_units_is_refused_until_they_are_given() {
    let s = Scratch::new("no-units");
    for units in [None, Some(0)] {
        let out = s.gcode(units, LINE, &[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("units"));
    }
    assert!((reach(&s.gcode(None, LINE, &["--units", "in"])) - 50.8).abs() < 1e-3);
}

#[test]
fn a_circle_is_cut_round_and_closed() {
    let s = Scratch::new("circle");
    // Inches, so a chord tolerance left in drawing units would show.
    let out = s.gcode(Some(1), CIRCLE, &[]);
    let pts = cuts(&out);
    assert_eq!(pts.first(), pts.last());
    // After the plunge there are only arcs, each about the circle's centre from where the last ended.
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let arcs: Vec<&str> = text.lines().filter(|l| l.starts_with("G03")).collect();
    assert_eq!(arcs.len() + 1, pts.len(), "{text}");
    for (from, arc) in pts.iter().zip(arcs) {
        let word = |c: char| arc.split_whitespace().find_map(|w| w.strip_prefix(c)).unwrap().parse::<f64>().unwrap();
        assert!((from.0 + word('I')).hypot(from.1 + word('J')) < 0.01, "{arc}");
        assert!((word('X').hypot(word('Y')) - 254.0).abs() < 0.02, "{arc}");
    }
}

#[test]
fn what_cannot_be_cut_is_named() {
    let s = Scratch::new("left-out");
    let out = s.gcode(Some(4), &format!("{LINE}{TEXT}{SLOPE}"), &[]);
    assert!(out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("LINE: 1") && err.contains("TEXT: 1"), "{err}");
    // Nothing left to cut is a failure, not an empty program.
    let out = s.gcode(Some(4), TEXT, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn loose_lines_are_cut_as_one_part_at_its_drawn_size() {
    let s = Scratch::new("side");
    let line = |a: (i32, i32), b: (i32, i32)| format!("0\nLINE\n8\n0\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a.0, a.1, b.0, b.1);
    let open = [line((-20, -20), (20, -20)), line((20, 20), (20, -20)), line((20, 20), (-20, 20))].concat();
    let part = format!("{open}{}{CIRCLE}", line((-20, -20), (-20, 20)));

    let out = s.gcode(Some(4), &part, &["--side", "outside", "--tool-diameter", "8"]);
    assert!((reach(&out) - 24.0).abs() < 0.02);
    // One plunge for the hole and one for the outline, the hole first and 4 mm within its circle.
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(text.lines().filter(|l| l.contains(" F400.0")).count(), 2, "{text}");
    let first = cuts(&out)[0];
    assert!((first.0.hypot(first.1) - 6.0).abs() < 0.03, "{first:?}");

    let out = s.gcode(Some(4), &open, &["--side", "outside"]);
    assert_eq!(out.status.code(), Some(1), "an open outline has no outside");
    assert!(out.stdout.is_empty());
}

/// The program without its positions: tool changes, spindle starts and the depth of each plunge.
fn outline(out: &Output) -> Vec<String> {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut z = 0.0;
    let mut kept = Vec::new();
    for l in String::from_utf8_lossy(&out.stdout).lines() {
        let to = l.split_whitespace().find_map(|w| w.strip_prefix('Z')).map_or(z, |w| w.parse::<f64>().unwrap());
        if l.starts_with('T') || l.starts_with("M03") {
            kept.push(l.split(" (").next().unwrap().to_string());
        } else if l.starts_with("G01") && to < z {
            kept.push(format!("{to}"));
        }
        z = to;
    }
    kept
}

#[test]
fn a_deep_cut_takes_several_passes() {
    let s = Scratch::new("passes");
    for depth in ["-9", "9"] {
        let out = s.gcode(Some(4), CIRCLE, &["--depth", depth, "--step", "3"]);
        assert_eq!(outline(&out), ["M03 S12000", "-3", "-6", "-9"], "{depth}");
    }
}

#[test]
fn each_layer_is_cut_with_its_own_tool() {
    let s = Scratch::new("tools");
    let on = |layer: &str, r: &str| format!("0\nCIRCLE\n8\n{layer}\n10\n0\n20\n0\n40\n{r}\n");
    let layers: String = ["Holes", "OUTLINE", "NOTES"].iter().map(|l| format!("0\nLAYER\n2\n{l}\n70\n0\n62\n7\n6\nCONTINUOUS\n")).collect();
    // The tables go before the entities, in the same place as the first of them.
    let part = format!(
        "0\nENDSEC\n0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n{layers}0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{}{}{}",
        on("OUTLINE", "20"),
        on("Holes", "5"),
        on("NOTES", "90")
    );
    let args = ["--depth", "-9", "--step", "3", "--tool", "1=6", "--tool", "2=3"];
    let ops = ["--op", "holes,tool=2,side=inside,depth=4,rpm=18000", "--op", "OUTLINE,tool=1,side=outside"];
    let out = s.gcode(Some(4), &part, &[&args[..], &ops].concat());
    assert_eq!(outline(&out), ["T2 M06", "M03 S18000", "-3", "-4", "T1 M06", "M03 S12000", "-3", "-6", "-9"]);
    let r: Vec<f64> = cuts(&out).iter().map(|p| p.0.hypot(p.1)).collect();
    // Each contour is cut to size by its own tool's radius, and the layer not asked for isn't cut.
    assert!((r[0] - 3.5).abs() < 0.02 && (r[r.len() - 1] - 23.0).abs() < 0.02, "{r:?}");
    assert!(r.iter().all(|r| *r < 24.0));
    assert!(String::from_utf8_lossy(&out.stderr).contains("NOTES"));

    // A tool nobody defined, and tools nobody assigned, are usage errors; a missing layer fails.
    assert_eq!(s.gcode(Some(4), &part, &[&args[..], &["--op", "Holes,tool=7"]].concat()).status.code(), Some(2));
    assert_eq!(s.gcode(Some(4), &part, &args).status.code(), Some(2));
    assert_eq!(s.gcode(Some(4), &part, &["--op", "nowhere"]).status.code(), Some(1));
}
