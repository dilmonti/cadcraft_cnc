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
    text.lines().filter(|l| l.starts_with("G01")).map(|l| (word(l, 'X'), word(l, 'Y'))).collect()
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
    assert!(String::from_utf8_lossy(&out.stderr).contains("--units"));
}

#[test]
fn a_drawing_without_units_is_refused_until_they_are_given() {
    let s = Scratch::new("no-units");
    for units in [None, Some(0)] {
        let out = s.gcode(units, LINE, &[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("--units"));
    }
    assert!((reach(&s.gcode(None, LINE, &["--units", "in"])) - 50.8).abs() < 1e-3);
}

#[test]
fn a_circle_is_cut_round_and_closed() {
    let s = Scratch::new("circle");
    // Inches, so a chord tolerance left in drawing units would show.
    let pts = cuts(&s.gcode(Some(1), CIRCLE, &[]));
    assert_eq!(pts.first(), pts.last());
    for w in pts.windows(2) {
        let mid = ((w[0].0 + w[1].0) / 2.0).hypot((w[0].1 + w[1].1) / 2.0);
        assert!((mid - 254.0).abs() < 0.02, "{mid}");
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
