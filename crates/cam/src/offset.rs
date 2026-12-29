//! Tool radius compensation: the paths the tool's centre follows so its edge cuts on the contour.
//!
//! Each contour is offset segment by segment, the result is split wherever it crosses itself, and
//! only the pieces a full radius away from the contour are kept. The finished paths are checked
//! against every contour, so a path that would cut into one is an error and never comes out.

use cadcraft_geom::{Line, Vec2, point_in_polygon, shoelace};

use crate::join::is_closed;

/// How far outside the exact offset the path may run round a corner, in mm.
const CORNER_TOLERANCE_MM: f64 = 0.01;
/// Rounding allowed when a distance is compared with the radius, in mm.
const SLACK_MM: f64 = 1e-6;
/// Points this close, in mm, are one when pieces are put back together.
const STITCH_MM: f64 = 1e-5;
/// Contours closer than this, in mm, touch.
const TOUCH_MM: f64 = 1e-3;
/// Turns up to this angle away from the tool, in radians, are joined where the offsets meet.
const SMALL_TURN: f64 = 0.1;
/// The most segments an offset may have (every pair of them is compared).
const MAX_SEGMENTS: usize = 20_000;

/// Which side of the contours the tool runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Round the outermost contours; inside the ones within them (holes), and so on alternately.
    Outside,
    /// Inside the outermost contours; round the ones within them (islands), and so on alternately.
    Inside,
}

/// The compensated paths, innermost contours first, so a part is cut free last.
#[derive(Debug, Default)]
pub struct Compensated {
    pub paths: Vec<Vec<Vec2>>,
    /// Contours the tool runs round.
    pub outside: usize,
    /// Contours the tool runs inside of.
    pub inside: usize,
    /// Contours the tool doesn't fit in: they have no path.
    pub too_small: usize,
}

/// Why contours can't be compensated; places are in mm.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum OffsetError {
    #[error("{count} contours are open, so they have no inside or outside; one ends near ({x:.2}, {y:.2}) mm")]
    Open { count: usize, x: f64, y: f64 },
    #[error("contours touch or cross near ({x:.2}, {y:.2}) mm, so which side to cut is unclear")]
    Touching { x: f64, y: f64 },
    #[error("the tool is too wide to pass near ({x:.2}, {y:.2}) mm without cutting into another contour")]
    NoRoom { x: f64, y: f64 },
    #[error("a contour has too much detail to offset")]
    TooComplex,
    #[error("the offset of the contour near ({x:.2}, {y:.2}) mm could not be worked out")]
    Failed { x: f64, y: f64 },
}

/// The paths of a tool of `radius` mm along `contours`, on `side` of them.
pub fn compensate(contours: &[Vec<Vec2>], radius: f64, side: Side) -> Result<Compensated, OffsetError> {
    let open: Vec<Vec2> = contours.iter().filter(|c| !is_closed(c)).filter_map(|c| c.last().copied()).collect();
    if let Some(p) = open.first() {
        return Err(OffsetError::Open { count: open.len(), x: p.x, y: p.y });
    }
    let loops: Vec<Vec<Vec2>> = contours.iter().map(|c| counter_clockwise(c)).collect();
    if loops.iter().any(|l| l.len() > MAX_SEGMENTS) {
        return Err(OffsetError::TooComplex);
    }
    for (i, a) in loops.iter().enumerate() {
        if let Some(p) = crosses_itself(a).or_else(|| loops.iter().skip(i + 1).find_map(|b| closer_than(a, b, TOUCH_MM))) {
            return Err(OffsetError::Touching { x: p.x, y: p.y });
        }
    }

    // Contours don't touch, so one point tells whether a whole contour is inside another.
    let depth = |i: usize, l: &[Vec2]| l.first().map_or(0, |p| loops.iter().enumerate().filter(|(j, o)| *j != i && point_in_polygon(o, *p)).count());
    let mut order: Vec<(usize, &Vec<Vec2>)> = loops.iter().enumerate().map(|(i, l)| (depth(i, l), l)).collect();
    order.sort_by_key(|(depth, _)| std::cmp::Reverse(*depth));

    let mut out = Compensated::default();
    for (depth, l) in order {
        let outside = depth.is_multiple_of(2) == (side == Side::Outside);
        let paths = if outside { offset_right(l, radius)? } else { offset_right(&l.iter().rev().copied().collect::<Vec<_>>(), radius)? };
        if let Some(p) = paths.iter().find_map(|p| loops.iter().find_map(|o| closer_than(p, o, radius - 2.0 * SLACK_MM))) {
            return Err(OffsetError::NoRoom { x: p.x, y: p.y });
        }
        *(if paths.is_empty() {
            &mut out.too_small
        } else if outside {
            &mut out.outside
        } else {
            &mut out.inside
        }) += 1;
        out.paths.extend(paths);
    }
    Ok(out)
}

/// `path` counter-clockwise, without points that repeat the one before.
fn counter_clockwise(path: &[Vec2]) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::with_capacity(path.len());
    for p in path {
        if out.last().is_none_or(|l| !l.near(*p, STITCH_MM)) {
            out.push(*p);
        }
    }
    // The end is the start exactly, also when the last points were too close to keep apart.
    if out.len() > 1 {
        out.pop();
    }
    out.extend(out.first().copied());
    if shoelace(&out) < 0.0 {
        out.reverse();
    }
    out
}

/// The segments between consecutive points.
fn segments(path: &[Vec2]) -> impl Iterator<Item = Line> + Clone + '_ {
    path.iter().zip(path.iter().skip(1)).map(|(a, b)| Line::new(*a, *b))
}

/// Whether the boxes round `a` and `b` are within `gap` of each other.
fn boxes_near(a: &Line, b: &Line, gap: f64) -> bool {
    let apart = |a0: f64, a1: f64, b0: f64, b1: f64| a0.min(a1) > b0.max(b1) + gap || b0.min(b1) > a0.max(a1) + gap;
    !apart(a.a.x, a.b.x, b.a.x, b.b.x) && !apart(a.a.y, a.b.y, b.a.y, b.b.y)
}

/// Where `a` and `b` cross or touch, as parameters on each; `None` for parallel segments.
fn crossing(a: &Line, b: &Line) -> Option<(f64, f64)> {
    let (u, v, w) = (a.b - a.a, b.b - b.a, b.a - a.a);
    let det = u.cross(v);
    if det.abs() <= 1e-12 * u.len() * v.len() {
        return None;
    }
    let (s, t) = (w.cross(v) / det, w.cross(u) / det);
    let on = |t: f64, len: f64| t * len >= -SLACK_MM && (t - 1.0) * len <= SLACK_MM;
    (on(s, u.len()) && on(t, v.len())).then_some((s.clamp(0.0, 1.0), t.clamp(0.0, 1.0)))
}

/// A place where two segments of the closed path `l` that aren't neighbours meet.
fn crosses_itself(l: &[Vec2]) -> Option<Vec2> {
    let n = l.len().saturating_sub(1);
    segments(l).enumerate().find_map(|(i, a)| {
        segments(l)
            .enumerate()
            .skip(i + 2)
            .filter(|(j, b)| !(i == 0 && j + 1 == n) && boxes_near(&a, b, SLACK_MM))
            .find_map(|(_, b)| crossing(&a, &b).map(|(s, _)| a.at(s)))
    })
}

/// A place on `a` less than `limit` from `b`.
fn closer_than(a: &[Vec2], b: &[Vec2], limit: f64) -> Option<Vec2> {
    let around = |p: &[Vec2]| {
        let b = cadcraft_geom::Bounds2::from_points(p.iter().copied());
        Line::new(b.min, b.max)
    };
    let box_b = around(b);
    if !boxes_near(&around(a), &box_b, limit) {
        return None;
    }
    segments(a).filter(|s| boxes_near(s, &box_b, limit)).find_map(|s| {
        segments(b).filter(|o| boxes_near(&s, o, limit)).find_map(|o| {
            if let Some((t, _)) = crossing(&s, &o) {
                return Some(s.at(t));
            }
            // Segments that don't cross are nearest at an end of one of them.
            let ends = [(s.a, o.dist(s.a)), (s.b, o.dist(s.b)), (s.closest(o.a), s.dist(o.a)), (s.closest(o.b), s.dist(o.b))];
            ends.into_iter().find(|(_, d)| *d < limit).map(|(p, _)| p)
        })
    })
}

/// The closed paths `r` to the right of the closed path `l`; none where the tool doesn't fit.
fn offset_right(l: &[Vec2], r: f64) -> Result<Vec<Vec<Vec2>>, OffsetError> {
    let raw = raw_offset(l, r);
    if raw.len() > MAX_SEGMENTS {
        return Err(OffsetError::TooComplex);
    }
    let clear = |p: Vec2| segments(l).all(|s| s.dist(p) >= r - SLACK_MM);
    let pieces: Vec<Line> = split(&raw).into_iter().filter(|s| clear(s.mid())).collect();
    let at = l.first().copied().unwrap_or(Vec2::ZERO);
    stitch(pieces).ok_or(OffsetError::Failed { x: at.x, y: at.y })
}

/// Every segment of `l` moved `r` to its right and joined to the next, crossings and all.
#[expect(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a corner has a few thousand steps at most")]
fn raw_offset(l: &[Vec2], r: f64) -> Vec<Vec2> {
    // Half the turn one straight step may take while its ends stay within the tolerance.
    let half_step = (r / (r + CORNER_TOLERANCE_MM)).acos().max(1e-3);
    let mut out = Vec::new();
    for (a, b) in segments(l).zip(segments(l).cycle().skip(1)) {
        let (da, db) = (a.dir(), b.dir());
        let turn = da.cross(db).atan2(da.dot(db));
        let corner = a.b;
        let right = -da.perp();
        if turn < -SMALL_TURN {
            // Towards the tool: the offsets cross, and what lies past the crossing is dropped later.
            out.extend([corner + right * r, corner - db.perp() * r]);
            continue;
        }
        // Away from the tool: round the corner on lines that touch the circle from outside, so no
        // point is nearer than `r`. One step is the point where the two offsets meet.
        let steps = (turn / (2.0 * half_step)).ceil().max(1.0);
        let half = turn / steps / 2.0;
        for i in 0..steps as usize {
            let (sin, cos) = (half * (2.0 * i as f64 + 1.0)).sin_cos();
            out.push(corner + (right * cos + right.perp() * sin) * (r / half.cos()));
        }
    }
    out.extend(out.first().copied());
    out
}

/// The segments of the closed path `raw`, cut wherever two of them meet.
fn split(raw: &[Vec2]) -> Vec<Line> {
    let segs: Vec<Line> = segments(raw).collect();
    let mut cuts: Vec<Vec<(f64, Vec2)>> = segs.iter().map(|s| vec![(0.0, s.a), (1.0, s.b)]).collect();
    for (i, a) in segs.iter().enumerate() {
        for (j, b) in segs.iter().enumerate().skip(i + 1) {
            if boxes_near(a, b, SLACK_MM)
                && let Some((s, t)) = crossing(a, b)
            {
                // Both get the same point, so the pieces meet exactly.
                let p = a.at(s);
                for (k, at) in [(i, s), (j, t)] {
                    if let Some(c) = cuts.get_mut(k) {
                        c.push((at, p));
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for mut c in cuts {
        c.sort_by(|a, b| a.0.total_cmp(&b.0));
        let points: Vec<Vec2> = c.into_iter().map(|(_, p)| p).collect();
        out.extend(segments(&points).filter(|s| !s.a.near(s.b, SLACK_MM)));
    }
    out
}

/// The closed paths the pieces make, or `None` when some don't close.
fn stitch(mut pieces: Vec<Line>) -> Option<Vec<Vec<Vec2>>> {
    // A sliver past a crossing leads nowhere: drop pieces until every one has a next and a previous.
    loop {
        let before = pieces.len();
        let starts = PointIndex::new(pieces.iter().map(|p| p.a));
        let ends = PointIndex::new(pieces.iter().map(|p| p.b));
        pieces.retain(|p| starts.near(p.b).next().is_some() && ends.near(p.a).next().is_some());
        if pieces.len() == before {
            break;
        }
    }
    let starts = PointIndex::new(pieces.iter().map(|p| p.a));
    let mut used = vec![false; pieces.len()];
    let mut out = Vec::new();
    for i in 0..pieces.len() {
        if used.get(i).copied()? {
            continue;
        }
        let first = pieces.get(i)?.a;
        let mut path = vec![first];
        let mut at = i;
        loop {
            *used.get_mut(at)? = true;
            let end = pieces.get(at)?.b;
            if end.near(first, STITCH_MM) {
                path.push(first);
                break;
            }
            path.push(end);
            at = starts.near(end).find(|k| used.get(*k) == Some(&false))?;
        }
        // Pieces there and back within rounding of each other are not a path.
        if path.len() > 2 {
            out.push(path);
        }
    }
    Some(out)
}

/// Points sorted by X, to find the ones near a place.
struct PointIndex(Vec<(Vec2, usize)>);

impl PointIndex {
    fn new(points: impl Iterator<Item = Vec2>) -> Self {
        let mut v: Vec<(Vec2, usize)> = points.enumerate().map(|(i, p)| (p, i)).collect();
        v.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        PointIndex(v)
    }

    fn near(&self, p: Vec2) -> impl Iterator<Item = usize> + '_ {
        let from = self.0.partition_point(|(q, _)| q.x < p.x - STITCH_MM);
        self.0.iter().skip(from).take_while(move |(q, _)| q.x <= p.x + STITCH_MM).filter(move |(q, _)| q.near(p, STITCH_MM)).map(|(_, i)| *i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(points: &[(f64, f64)]) -> Vec<Vec2> {
        points.iter().chain(points.first()).map(|p| Vec2::new(p.0, p.1)).collect()
    }
    fn square(x: f64, y: f64, size: f64) -> Vec<Vec2> {
        closed(&[(x, y), (x + size, y), (x + size, y + size), (x, y + size)])
    }
    fn circle(x: f64, y: f64, r: f64) -> Vec<Vec2> {
        let mut out = Vec::new();
        cadcraft_geom::Circle::new(Vec2::new(x, y), r).tessellate(0.01, &mut out);
        out
    }
    fn to_contour(p: Vec2, l: &[Vec2]) -> f64 {
        segments(l).map(|s| s.dist(p)).fold(f64::INFINITY, f64::min)
    }
    /// Every point of the paths is a radius from the nearest contour, up to the corner tolerance.
    fn assert_a_radius_away(paths: &[Vec<Vec2>], contours: &[Vec<Vec2>], r: f64) {
        for p in paths.iter().flat_map(|p| segments(p)).flat_map(|s| [s.a, s.mid()]) {
            let d = contours.iter().map(|c| to_contour(p, c)).fold(f64::INFINITY, f64::min);
            assert!(d > r - 1e-4 && d < r + 0.011, "{p:?} is {d} away, not {r}");
        }
    }

    #[test]
    fn a_part_grows_and_its_hole_shrinks_whichever_way_they_are_drawn() {
        let mut hole = circle(20.0, 20.0, 8.0);
        for _ in 0..2 {
            let contours = [square(0.0, 0.0, 40.0), hole.clone()];
            let out = compensate(&contours, 3.0, Side::Outside).unwrap();
            assert_eq!((out.outside, out.inside, out.paths.len()), (1, 1, 2));
            assert_a_radius_away(&out.paths, &contours, 3.0);
            // The hole comes first, and lies within its contour; the outline lies outside its own.
            assert!(out.paths[0].iter().all(|p| point_in_polygon(&contours[1], *p)));
            assert!(out.paths[1].iter().all(|p| !point_in_polygon(&contours[0], *p)));
            hole.reverse();
        }
        let out = compensate(&[square(0.0, 0.0, 40.0)], 3.0, Side::Inside).unwrap();
        assert!(out.paths[0].iter().all(|p| point_in_polygon(&square(0.0, 0.0, 40.0), *p)));
    }

    #[test]
    fn the_tool_stays_out_of_places_it_does_not_fit_in() {
        // A slot 4 wide, a notch 10 wide and a rounded inner corner of radius 2, for a tool of 6.
        let mut part = vec![(0.0, 0.0), (60.0, 0.0), (60.0, 30.0), (40.0, 30.0), (40.0, 10.0), (36.0, 10.0), (36.0, 30.0), (30.0, 30.0)];
        part.extend([(30.0, 15.0), (20.0, 15.0), (20.0, 30.0), (12.0, 30.0)]);
        part.extend((0..=12).map(|i| f64::from(i) * std::f64::consts::FRAC_PI_2 / 12.0).map(|a| (10.0 + 2.0 * a.cos(), 22.0 - 2.0 * a.sin())));
        part.extend([(0.0, 20.0)]);
        let contours = [closed(&part)];
        for side in [Side::Outside, Side::Inside] {
            let out = compensate(&contours, 3.0, side).unwrap();
            assert!(!out.paths.is_empty());
            assert_a_radius_away(&out.paths, &contours, 3.0);
        }
        let out = compensate(&contours, 3.0, Side::Outside).unwrap();
        let points: Vec<Vec2> = out.paths.concat();
        assert!(points.iter().any(|p| p.x > 20.0 && p.x < 30.0 && p.y < 20.0), "it goes into the notch");
        assert!(!points.iter().any(|p| p.x > 36.0 && p.x < 40.0 && p.y < 30.0), "it passes over the slot");
    }

    #[test]
    fn a_waist_narrower_than_the_tool_splits_the_path() {
        let waist = [closed(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 8.0),
            (30.0, 8.0),
            (30.0, 0.0),
            (50.0, 0.0),
            (50.0, 20.0),
            (30.0, 20.0),
            (30.0, 12.0),
            (20.0, 12.0),
            (20.0, 20.0),
            (0.0, 20.0),
        ])];
        let out = compensate(&waist, 3.0, Side::Inside).unwrap();
        assert_eq!(out.paths.len(), 2);
        assert_a_radius_away(&out.paths, &waist, 3.0);
    }

    #[test]
    fn a_hole_smaller_than_the_tool_is_counted_and_one_its_size_is_not_cut_wider() {
        let out = compensate(&[square(0.0, 0.0, 40.0), circle(20.0, 20.0, 2.0)], 3.0, Side::Outside).unwrap();
        assert_eq!((out.too_small, out.paths.len()), (1, 1));
        // A slot exactly as wide as the tool is cut down its middle.
        let slot = [closed(&[(0.0, 0.0), (20.0, 0.0), (20.0, 6.0), (0.0, 6.0)])];
        let out = compensate(&slot, 3.0, Side::Inside).unwrap();
        assert_a_radius_away(&out.paths, &slot, 3.0);
        assert!(!out.paths.is_empty());
    }

    #[test]
    fn contours_without_a_clear_side_are_refused() {
        let refused = |c: &[Vec<Vec2>]| compensate(c, 3.0, Side::Outside).unwrap_err();
        let mut open = square(0.0, 0.0, 9.0);
        open.pop();
        assert!(matches!(refused(&[open]), OffsetError::Open { count: 1, .. }));
        assert!(matches!(refused(&[square(0.0, 0.0, 9.0), square(5.0, 5.0, 9.0)]), OffsetError::Touching { .. }));
        assert!(matches!(refused(&[closed(&[(0.0, 0.0), (9.0, 9.0), (9.0, 0.0), (0.0, 9.0)])]), OffsetError::Touching { .. }));
        // Two parts 4 apart: the tool of 6 going round one would cut into the other.
        assert!(matches!(refused(&[square(0.0, 0.0, 9.0), square(13.0, 0.0, 9.0)]), OffsetError::NoRoom { .. }));
    }
}
