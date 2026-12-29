//! Tool paths of straight cuts and circular arcs. Contours arrive as chains of short chords; the
//! chords that came from an arc or a circle are put back together, so the machine gets one G02 or
//! G03 in place of hundreds of short lines.

use cadcraft_geom::{Arc, Circle, Segment, Vec2, norm_angle};

/// How far a point may be from the arc that replaces it, in mm.
const FIT_MM: f64 = 0.002;
/// How far an arc may bulge from the chords it replaces, in mm: chords this close came from a
/// curve, and the corners of a drawn polygon stay corners.
const BULGE_MM: f64 = 0.02;
/// Larger arcs, in mm, stay lines: controllers lose precision on them.
const MAX_RADIUS_MM: f64 = 10_000.0;
/// Arcs whose ends are closer than this, in mm, stay lines: rounded to the same coordinates they
/// would mean a full turn.
const MIN_SPAN_MM: f64 = 0.05;
/// The fewest chords an arc replaces: three points always lie on a circle, four on one by design.
const MIN_CHORDS: usize = 3;

/// One cut, from where the last one ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Line {
        to: Vec2,
    },
    /// At most half a turn.
    Arc {
        to: Vec2,
        center: Vec2,
        ccw: bool,
    },
}

impl Step {
    pub fn to(&self) -> Vec2 {
        match self {
            Step::Line { to } | Step::Arc { to, .. } => *to,
        }
    }
}

/// Where the tool goes down, and what it cuts from there.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub start: Vec2,
    pub steps: Vec<Step>,
}

impl Path {
    /// The path through `points` (in mm), with arcs in place of the chords that follow one.
    /// `None` without two points.
    pub fn fit(points: &[Vec2]) -> Option<Path> {
        let (start, last) = (*points.first()?, points.len().checked_sub(1).filter(|n| *n > 0)?);
        let mut steps = Vec::new();
        let mut at = 0;
        while at < last {
            let mut arc = None;
            let mut end = at + MIN_CHORDS;
            while let Some(found) = points.get(at..=end).and_then(arc_through) {
                arc = Some((end, found));
                end += 1;
            }
            let (next, step) = match arc {
                Some((end, step)) => (end, step),
                None => (at + 1, Step::Line { to: *points.get(at + 1)? }),
            };
            steps.push(step);
            at = next;
        }
        Some(Path { start, steps })
    }

    pub fn end(&self) -> Vec2 {
        self.steps.last().map_or(self.start, Step::to)
    }

    pub fn is_closed(&self) -> bool {
        self.end() == self.start
    }

    /// The same path cut the other way.
    pub fn reversed(&self) -> Path {
        let from = std::iter::once(self.start).chain(self.steps.iter().map(Step::to));
        let mut steps: Vec<Step> = from
            .zip(&self.steps)
            .map(|(to, s)| match *s {
                Step::Line { .. } => Step::Line { to },
                Step::Arc { center, ccw, .. } => Step::Arc { to, center, ccw: !ccw },
            })
            .collect();
        steps.reverse();
        Path { start: self.end(), steps }
    }

    /// Points along the path in cutting order, chords within `tol` of its arcs.
    pub fn points(&self, tol: f64) -> Vec<Vec2> {
        let mut out = vec![self.start];
        let mut at = self.start;
        for s in &self.steps {
            if let Step::Arc { to, center, ccw } = *s {
                let (a, b) = if ccw { (at, to) } else { (to, at) };
                let mut pts = Vec::new();
                Segment::Arc { arc: Arc::from_start_center_end(a, center, b), ccw }.tessellate(tol, &mut pts);
                // The ends are the path's own points.
                pts.pop();
                out.extend(pts.into_iter().skip(1));
            }
            out.push(s.to());
            at = s.to();
        }
        out
    }
}

/// The arc through all of `points` in order, when they lie on one of at most half a turn.
fn arc_through(points: &[Vec2]) -> Option<Step> {
    let (first, mid, last) = (*points.first()?, *points.get(points.len() / 2)?, *points.last()?);
    if first.dist(last) < MIN_SPAN_MM {
        return None;
    }
    let c = Circle::from_3_points(first, mid, last).filter(|c| c.radius <= MAX_RADIUS_MM)?;
    let ccw = (mid - first).cross(last - mid) > 0.0;
    let mut sweep = 0.0;
    for (a, b) in points.iter().zip(points.iter().skip(1)) {
        // The turn from `a` to `b` in the arc's own direction: going back would be nearly a full one.
        let turn = c.center.angle_to(*b) - c.center.angle_to(*a);
        let turn = norm_angle(if ccw { turn } else { -turn });
        let bulge = c.radius * (1.0 - (turn / 2.0).cos());
        if (b.dist(c.center) - c.radius).abs() > FIT_MM || bulge > BULGE_MM {
            return None;
        }
        sweep += turn;
    }
    (sweep <= std::f64::consts::PI + 1e-6).then_some(Step::Arc { to: last, center: c.center, ccw })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arcs(p: &Path) -> usize {
        p.steps.iter().filter(|s| matches!(s, Step::Arc { .. })).count()
    }
    fn chords(center: Vec2, r: f64, from: f64, to: f64) -> Vec<Vec2> {
        (0..=60).map(|i| Vec2::polar(center, r, from + (to - from) * f64::from(i) / 60.0)).collect()
    }

    #[test]
    fn a_slot_is_two_lines_and_two_arcs_either_way_round() {
        use std::f64::consts::FRAC_PI_2;
        let mut points = chords(Vec2::new(20.0, 0.0), 3.0, -FRAC_PI_2, FRAC_PI_2);
        points.extend(chords(Vec2::new(0.0, 0.0), 3.0, FRAC_PI_2, 3.0 * FRAC_PI_2));
        points.extend(points.first().copied());
        let path = Path::fit(&points).unwrap();
        assert_eq!((path.steps.len(), arcs(&path)), (4, 2), "{path:?}");
        assert!(path.is_closed());
        let back = path.reversed();
        for (p, ccw) in [(&path, true), (&back, false)] {
            assert!(p.steps.iter().all(|s| !matches!(s, Step::Arc { ccw: c, .. } if *c != ccw)), "{p:?}");
            // Drawn out again it still runs along the slot, in order.
            for v in p.points(0.001) {
                let d = Segment::Line(cadcraft_geom::Line::new(Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0))).closest(v).dist(v);
                assert!((d - 3.0).abs() < 0.01, "{v:?} is {d} from the middle");
            }
        }
    }

    #[test]
    fn drawn_corners_stay_corners() {
        // The corners of a square and of a hexagon lie on a circle too.
        for n in [4, 6] {
            let points: Vec<Vec2> = (0..=n).map(|i| Vec2::polar(Vec2::ZERO, 10.0, std::f64::consts::TAU * f64::from(i) / f64::from(n))).collect();
            assert_eq!(arcs(&Path::fit(&points).unwrap()), 0);
        }
    }
}
