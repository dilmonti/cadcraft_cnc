//! Joins paths that meet end to end into longer ones, so a shape drawn as loose lines and arcs is
//! cut in one go and has an inside.

use std::collections::HashMap;

use cadcraft_geom::Vec2;

/// Ends this close, in mm, are the same point.
pub const JOIN_TOLERANCE_MM: f64 = 0.01;

/// Whether `path` ends where it starts.
pub fn is_closed(path: &[Vec2]) -> bool {
    path.len() > 3 && path.first().zip(path.last()).is_some_and(|(a, b)| a.near(*b, JOIN_TOLERANCE_MM))
}

/// One end of a path: its index, and whether it is the last point.
type End = (usize, bool);

/// `paths` without repeats, joined where exactly two ends meet. Where more meet, which one goes on
/// is unknown, so none are joined. Closed paths end exactly where they start.
pub fn join_ends(paths: Vec<Vec<Vec2>>) -> Vec<Vec<Vec2>> {
    let paths = without_repeats(paths);
    let links = links(&paths);
    let mut used = vec![false; paths.len()];
    let mut out = Vec::new();
    // Chains from their free ends first; what is left after that goes round.
    for free_only in [true, false] {
        for i in 0..paths.len() {
            let start = [(i, false), (i, true)].into_iter().find(|e| !links.contains_key(e));
            if used.get(i).copied().unwrap_or(true) || (free_only && start.is_none()) {
                continue;
            }
            out.push(walk(&paths, &links, &mut used, start.unwrap_or((i, false))));
        }
    }
    for p in &mut out {
        if is_closed(p)
            && let Some(first) = p.first().copied()
            && let Some(last) = p.last_mut()
        {
            *last = first;
        }
    }
    out
}

/// The points from the end `at` on, through every link.
fn walk(paths: &[Vec<Vec2>], links: &HashMap<End, End>, used: &mut [bool], mut at: End) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::new();
    while let (Some(p), Some(u)) = (paths.get(at.0), used.get_mut(at.0)) {
        if std::mem::replace(u, true) {
            break;
        }
        // The first point of each later path is the last one of the path before it.
        let skip = usize::from(!out.is_empty());
        if at.1 {
            out.extend(p.iter().rev().skip(skip));
        } else {
            out.extend(p.iter().skip(skip));
        }
        match links.get(&(at.0, !at.1)) {
            Some(next) => at = *next,
            None => break,
        }
    }
    out
}

/// The ends that meet exactly one other end, each with that end.
fn links(paths: &[Vec<Vec2>]) -> HashMap<End, End> {
    let mut grid: HashMap<(i64, i64), Vec<(End, Vec2)>> = HashMap::new();
    let mut ends = Vec::new();
    for (i, p) in paths.iter().enumerate().filter(|(_, p)| !is_closed(p)) {
        for (last, v) in [(false, p.first()), (true, p.last())] {
            if let Some(v) = v {
                ends.push(((i, last), *v));
                grid.entry(cell(*v)).or_default().push(((i, last), *v));
            }
        }
    }
    let only_neighbour = |e: End, v: Vec2| -> Option<End> {
        let (cx, cy) = cell(v);
        let mut found = None;
        for x in cx.saturating_sub(1)..=cx.saturating_add(1) {
            for y in cy.saturating_sub(1)..=cy.saturating_add(1) {
                for (o, w) in grid.get(&(x, y)).into_iter().flatten() {
                    if *o != e && w.near(v, JOIN_TOLERANCE_MM) && found.replace(*o).is_some() {
                        return None;
                    }
                }
            }
        }
        found
    };
    let nearest: HashMap<End, End> = ends.iter().filter_map(|(e, v)| Some((*e, only_neighbour(*e, *v)?))).collect();
    nearest.iter().filter(|(e, o)| nearest.get(o) == Some(e)).map(|(e, o)| (*e, *o)).collect()
}

#[expect(clippy::cast_possible_truncation, reason = "the cast saturates, and a shared cell only means more ends to compare")]
fn cell(v: Vec2) -> (i64, i64) {
    ((v.x / JOIN_TOLERANCE_MM).floor() as i64, (v.y / JOIN_TOLERANCE_MM).floor() as i64)
}

/// `paths` with each one that lies point for point on an earlier one, either way round, dropped.
fn without_repeats(paths: Vec<Vec<Vec2>>) -> Vec<Vec<Vec2>> {
    let same = |a: &[Vec2], b: &[Vec2]| {
        a.len() == b.len()
            && (a.iter().zip(b).all(|(p, q)| p.near(*q, JOIN_TOLERANCE_MM))
                || a.iter().zip(b.iter().rev()).all(|(p, q)| p.near(*q, JOIN_TOLERANCE_MM)))
    };
    let mut out: Vec<Vec<Vec2>> = Vec::new();
    for p in paths {
        if !out.iter().any(|o| same(o, &p)) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: (f64, f64), b: (f64, f64)) -> Vec<Vec2> {
        vec![Vec2::new(a.0, a.1), Vec2::new(b.0, b.1)]
    }

    #[test]
    fn loose_lines_in_any_order_and_direction_make_one_closed_path() {
        // The second line is drawn twice, and one corner is off by less than the tolerance.
        let paths = vec![
            line((0.0, 0.0), (9.0, 0.0)),
            line((9.0, 9.0), (9.0, 0.004)),
            line((0.0, 9.0), (0.0, 0.0)),
            line((9.0, 0.004), (9.0, 9.0)),
            line((9.0, 9.0), (0.0, 9.0)),
        ];
        let out = join_ends(paths);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(is_closed(&out[0]) && out[0].len() == 5, "{out:?}");
    }

    #[test]
    fn a_branch_joins_nothing_there() {
        let out = join_ends(vec![line((0.0, 0.0), (5.0, 0.0)), line((5.0, 0.0), (9.0, 0.0)), line((5.0, 0.0), (5.0, 5.0))]);
        assert_eq!(out.len(), 3, "{out:?}");
    }
}
