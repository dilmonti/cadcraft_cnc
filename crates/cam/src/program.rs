//! From a drawing to a G-code program: which layers are cut, with which tool, on which side and
//! how deep. The command line, the engine's GCODE command and the app all go through here.

use std::collections::BTreeSet;

use cadcraft_doc::{Drawing, units_per_mm};
use cadcraft_geom::Vec2;

use crate::contour::{Contours, contours, cut_moves, pass_depths, same_layer};
use crate::join::join_ends;
use crate::offset::{OffsetError, Side, compensate};
use crate::path::{Path, Step};
use crate::postprocessor::{Operation, generate_gcode};
use crate::tool::Tool;

/// Where the tool runs along a contour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CutSide {
    /// Its centre on the line.
    #[default]
    On,
    /// See [`Side::Outside`].
    Outside,
    /// See [`Side::Inside`].
    Inside,
}

impl CutSide {
    pub const ALL: [CutSide; 3] = [CutSide::On, CutSide::Outside, CutSide::Inside];

    pub fn name(self) -> &'static str {
        match self {
            CutSide::On => "on",
            CutSide::Outside => "outside",
            CutSide::Inside => "inside",
        }
    }
    pub fn parse(name: &str) -> Option<CutSide> {
        Self::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }
}

/// Which way round the tool goes along closed contours, seen from above.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// As drawn on the line; beside it, with the material on the tool's left.
    #[default]
    Auto,
    Clockwise,
    Counterclockwise,
}

impl Direction {
    pub const ALL: [Direction; 3] = [Direction::Auto, Direction::Clockwise, Direction::Counterclockwise];

    pub fn name(self) -> &'static str {
        match self {
            Direction::Auto => "auto",
            Direction::Clockwise => "cw",
            Direction::Counterclockwise => "ccw",
        }
    }
    pub fn parse(name: &str) -> Option<Direction> {
        Self::ALL.into_iter().find(|d| d.name().eq_ignore_ascii_case(name.trim()))
    }

    /// Turn the closed ones of `paths` this way round; how many open ones have no way round.
    fn apply(self, paths: &mut [Vec<Vec2>]) -> usize {
        if self == Direction::Auto {
            return 0;
        }
        let mut open = 0;
        for p in paths {
            if p.first() != p.last() {
                open += 1;
            } else if (turn(p) > 0.0) != (self == Direction::Counterclockwise) {
                p.reverse();
            }
        }
        open
    }
}

/// Twice the area inside a closed path, positive when it goes counterclockwise.
fn turn(path: &[Vec2]) -> f64 {
    // From its own start, so a path far from the origin loses no precision.
    let Some(o) = path.first() else { return 0.0 };
    path.iter().zip(path.iter().skip(1)).map(|(a, b)| (*a - *o).cross(*b - *o)).sum()
}

/// The `$INSUNITS` code of the unit called `name`: mm, cm, m, in or ft.
pub fn unit_code(name: &str) -> Option<i64> {
    match name.trim().to_ascii_lowercase().as_str() {
        "in" => Some(1),
        "ft" => Some(2),
        "mm" => Some(4),
        "cm" => Some(5),
        "m" => Some(6),
        _ => None,
    }
}

/// Whether `d` says what its units are, so a program needs no unit given.
pub fn has_units(d: &Drawing) -> bool {
    units_per_mm(d.header.i64("INSUNITS", 0)).is_some()
}

/// One cut: a layer, or the whole drawing, with one tool.
#[derive(Clone, Debug)]
pub struct Cut {
    /// `None`: every layer.
    pub layer: Option<String>,
    pub tool: Tool,
    pub side: CutSide,
    pub direction: Direction,
    /// The final depth below Z 0, in mm.
    pub depth: f64,
    /// How much deeper each pass goes, in mm; `None`: one pass.
    pub step: Option<f64>,
}

/// A finished program.
#[derive(Clone, Debug)]
pub struct Program {
    pub gcode: String,
    pub paths: usize,
}

/// Why a drawing gave no program.
#[derive(Debug, thiserror::Error)]
pub enum ProgramError {
    #[error("the drawing doesn't say what its units are; give them with units (mm, cm, m, in or ft)")]
    NoUnits,
    #[error("no layer is chosen to cut")]
    NoCuts,
    #[error("{what} must be a number over 0")]
    NotPositive { what: &'static str },
    #[error("a depth of {depth} mm takes too many passes with that step")]
    TooManyPasses { depth: f64 },
    #[error("tool {number} is given two diameters, {a} and {b} mm; give each tool its own number")]
    ToolTwice { number: u32, a: f64, b: f64 },
    #[error("the drawing has no layer {0}")]
    NoLayer(String),
    #[error("{0}no contours to cut in model space")]
    NoContours(Place),
    #[error("{place}{source}; fix the drawing, or cut on the line with side on")]
    Offset { place: Place, source: OffsetError },
    #[error("{0}the tool doesn't fit inside any contour")]
    TooSmall(Place),
}

/// The layer a message is about, as the start of its text; nothing for the whole drawing.
#[derive(Clone, Debug)]
pub struct Place(Option<String>);

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.as_ref().map_or(Ok(()), |l| write!(f, "layer {l}: "))
    }
}

/// The program that makes `cuts` in `d`, in order, travelling at `safe_z` mm. `units` is the
/// `$INSUNITS` code to use instead of the drawing's own. `notes` gets what the person should know,
/// such as what is left out; it is filled in as far as the work got when this fails.
pub fn program(d: &Drawing, units: Option<i64>, cuts: &[Cut], safe_z: f64, notes: &mut Vec<String>) -> Result<Program, ProgramError> {
    check(cuts, safe_z)?;
    let scale = scale(d, units, notes)?;
    note_other_layers(d, cuts, notes);

    let mut paths = 0usize;
    let mut operations = Vec::new();
    for cut in cuts {
        let passes = pass_depths(cut.depth, cut.step).ok_or(ProgramError::TooManyPasses { depth: cut.depth })?;
        let along = cut_paths(d, scale, cut, notes)?;
        paths = paths.saturating_add(along.len());
        operations.push(Operation { moves: cut_moves(&along, &passes, safe_z), tool: cut.tool.clone() });
    }
    if operations.iter().zip(operations.iter().skip(1)).any(|(a, b)| a.tool.number != b.tool.number) {
        notes.push("the program changes tools with M06 and sets no tool length offset; Z 0 must hold for every tool".into());
    }
    Ok(Program { gcode: generate_gcode(&operations, safe_z), paths })
}

/// Where the centre of the tool goes for `cut`, in drawing units and cutting order: what
/// [`program`] makes of it, to show before cutting.
pub fn preview(d: &Drawing, units: Option<i64>, cut: &Cut) -> Result<Vec<Path>, ProgramError> {
    // The safe height isn't part of what is shown.
    check(std::slice::from_ref(cut), 1.0)?;
    let mut notes = Vec::new();
    let scale = scale(d, units, &mut notes)?;
    let mut paths = cut_paths(d, scale, cut, &mut notes)?;
    for p in &mut paths {
        p.start = p.start * scale;
        for s in &mut p.steps {
            *s = match *s {
                Step::Line { to } => Step::Line { to: to * scale },
                Step::Arc { to, center, ccw } => Step::Arc { to: to * scale, center: center * scale, ccw },
            };
        }
    }
    Ok(paths)
}

/// Drawing units per millimetre: of the unit given, else of the one the drawing declares.
fn scale(d: &Drawing, units: Option<i64>, notes: &mut Vec<String>) -> Result<f64, ProgramError> {
    let declared = units_per_mm(d.header.i64("INSUNITS", 0));
    let given = units.and_then(units_per_mm);
    if given.is_some() && declared.is_some() && given != declared {
        notes.push("the units given replace the ones the drawing declares".into());
    }
    given.or(declared).ok_or(ProgramError::NoUnits)
}

/// The paths of the tool's centre for `cut`, in mm.
fn cut_paths(d: &Drawing, scale: f64, cut: &Cut, notes: &mut Vec<String>) -> Result<Vec<Path>, ProgramError> {
    if let Some(l) = cut.layer.as_ref().filter(|l| d.layer(l).is_none()) {
        return Err(ProgramError::NoLayer(l.clone()));
    }
    let place = Place(cut.layer.clone());
    let found = contours(d, scale, cut.layer.as_deref());
    note_left_out(&found, &place, notes);
    if found.paths.is_empty() {
        return Err(ProgramError::NoContours(place));
    }
    let mut chords = tool_paths(cut, join_ends(found.paths), place.clone(), notes)?;
    let open = cut.direction.apply(&mut chords);
    if open > 0 {
        notes.push(format!("{place}open contours, cut as drawn whatever the direction asked for: {open}"));
    }
    Ok(chords.iter().filter_map(|p| Path::fit(p)).collect())
}

fn check(cuts: &[Cut], safe_z: f64) -> Result<(), ProgramError> {
    if cuts.is_empty() {
        return Err(ProgramError::NoCuts);
    }
    let positive = |what: &'static str, v: f64| if v.is_finite() && v > 0.0 { Ok(()) } else { Err(ProgramError::NotPositive { what }) };
    positive("the safe height", safe_z)?;
    for (i, c) in cuts.iter().enumerate() {
        positive("the depth", c.depth)?;
        positive("the depth of each pass", c.step.unwrap_or(c.depth))?;
        positive("the tool's diameter", c.tool.diameter)?;
        positive("the feed rate", c.tool.feed_rate)?;
        positive("the plunge rate", c.tool.plunge_rate)?;
        if let Some(o) = cuts.iter().skip(i + 1).find(|o| o.tool.number == c.tool.number && o.tool.diameter != c.tool.diameter) {
            return Err(ProgramError::ToolTwice { number: c.tool.number, a: c.tool.diameter, b: o.tool.diameter });
        }
    }
    Ok(())
}

/// The paths of the tool's centre along `contours`, on the side `cut` names.
fn tool_paths(cut: &Cut, contours: Vec<Vec<Vec2>>, place: Place, notes: &mut Vec<String>) -> Result<Vec<Vec<Vec2>>, ProgramError> {
    let side = match cut.side {
        CutSide::On => return Ok(contours),
        CutSide::Outside => Side::Outside,
        CutSide::Inside => Side::Inside,
    };
    let done = match compensate(&contours, cut.tool.radius(), side) {
        Ok(done) => done,
        Err(source) => return Err(ProgramError::Offset { place, source }),
    };
    if done.paths.is_empty() {
        return Err(ProgramError::TooSmall(place));
    }
    if done.too_small > 0 {
        notes.push(format!("{place}not in the G-code, contours the tool doesn't fit inside: {}", done.too_small));
    }
    notes.push(format!("{place}contours cut on the outside: {}, on the inside: {}", done.outside, done.inside));
    Ok(done.paths)
}

fn note_left_out(found: &Contours, place: &Place, notes: &mut Vec<String>) {
    if !found.unsupported.is_empty() {
        let list: Vec<String> = found.unsupported.iter().map(|(t, n)| format!("{t}: {n}")).collect();
        notes.push(format!("{place}not in the G-code, no flat contour to follow ({})", list.join(", ")));
    }
    if found.hidden > 0 {
        notes.push(format!("{place}not in the G-code, hidden or on a layer that is off, frozen or not plotted: {}", found.hidden));
    }
}

/// Name the layers with entities that no cut takes.
fn note_other_layers(d: &Drawing, cuts: &[Cut], notes: &mut Vec<String>) {
    let cut = |layer: &str| cuts.iter().any(|c| c.layer.as_ref().is_none_or(|l| same_layer(l, layer)));
    let left: BTreeSet<&str> = d.model.iter().map(|e| e.common.layer.as_str()).filter(|l| !cut(l)).collect();
    if !left.is_empty() {
        notes.push(format!("layers not cut: {}", left.into_iter().collect::<Vec<_>>().join(", ")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_paths_turn_the_way_asked_for_and_open_ones_stay() {
        let square = vec![Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 5.0), Vec2::new(0.0, 5.0), Vec2::new(0.0, 0.0)];
        let back: Vec<Vec2> = square.iter().rev().copied().collect();
        let open = square[..3].to_vec();
        for (direction, want) in [(Direction::Counterclockwise, &square), (Direction::Clockwise, &back)] {
            let mut paths = [square.clone(), back.clone(), open.clone()];
            assert_eq!(direction.apply(&mut paths), 1);
            assert_eq!(paths, [want.clone(), want.clone(), open.clone()]);
        }
    }
}
