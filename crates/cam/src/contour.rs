//! The contours of a drawing's model space, in millimetres, for the tool to follow.

use std::collections::BTreeMap;

use cadcraft_doc::{Drawing, Entity, EntityKind, Prim};
use cadcraft_geom::{EPS, Vec2, Vec3};

use crate::postprocessor::Move;

/// How far a chord may run from the curve it replaces, in mm.
const CHORD_TOLERANCE_MM: f64 = 0.01;

/// What [`contours`] took from a drawing, and what it left out.
#[derive(Debug, Default)]
pub struct Contours {
    /// One path per entity, in mm; a closed one ends where it starts.
    pub paths: Vec<Vec<Vec2>>,
    /// Entities with no contour to follow (text, blocks, geometry not parallel to XY), by DXF type.
    pub unsupported: BTreeMap<String, usize>,
    /// Entities that are invisible or on a layer that is off, frozen or not plotted.
    pub hidden: usize,
}

/// The contours of `d`'s model space, where `units_per_mm` drawing units make a millimetre.
pub fn contours(d: &Drawing, units_per_mm: f64) -> Contours {
    let mut out = Contours::default();
    for e in d.model.iter() {
        let layer_shown = d.layer(&e.common.layer).is_none_or(|l| l.on && !l.frozen && l.plot);
        if !e.common.visible || !layer_shown {
            out.hidden += 1;
            continue;
        }
        let path = path(e, CHORD_TOLERANCE_MM * units_per_mm).map(|p| p.into_iter().map(|v| v / units_per_mm).collect::<Vec<_>>());
        match path {
            Some(p) if p.len() > 1 && p.iter().all(|v| v.is_finite()) => out.paths.push(p),
            _ => *out.unsupported.entry(e.kind.dxf_name().to_string()).or_insert(0) += 1,
        }
    }
    out
}

/// The points along `e` in drawing units, or `None` when it is not a flat curve parallel to XY.
fn path(e: &Entity, tol: f64) -> Option<Vec<Vec2>> {
    let level = |a: &Vec3, b: &Vec3| (a.z - b.z).abs() <= tol;
    let upright = e.common.extrusion.x.abs() <= EPS && e.common.extrusion.y.abs() <= EPS;
    let flat = match &e.kind {
        EntityKind::Line(l) => level(&l.a, &l.b),
        EntityKind::Polyline3d(p) => p.points.iter().zip(p.points.iter().skip(1)).all(|(a, b)| level(a, b)),
        EntityKind::Circle(_) | EntityKind::Arc(_) | EntityKind::Ellipse(_) | EntityKind::LwPolyline(_) => upright,
        // An invalid spline would come back as its control polygon, which is not the curve.
        EntityKind::Spline(s) => s.is_valid(),
        _ => false,
    };
    if !flat {
        return None;
    }
    let mut out: Vec<Vec2> = Vec::new();
    for prim in e.kind.prims() {
        let mut pts = Vec::new();
        match prim {
            Prim::Seg(s) => s.tessellate(tol, &mut pts),
            Prim::Circle(c) => c.tessellate(tol, &mut pts),
            Prim::Ellipse(c) => c.tessellate(tol, &mut pts),
            Prim::Spline(s) => pts = s.tessellate(tol),
            Prim::Point(_) | Prim::Infinite { .. } | Prim::Fill(_) => return None,
        }
        let joined = out.last().zip(pts.first()).is_some_and(|(a, b)| a.near(*b, EPS));
        out.extend(pts.into_iter().skip(usize::from(joined)));
    }
    Some(out)
}

/// Moves that cut each path `depth` mm below Z 0, travelling between paths at `safe_z`.
pub fn cut_moves(paths: &[Vec<Vec2>], depth: f64, safe_z: f64) -> Vec<Move> {
    let mut moves = Vec::new();
    for p in paths {
        let (Some(first), Some(last)) = (p.first(), p.last()) else { continue };
        moves.push(Move::Rapid { x: first.x, y: first.y, z: safe_z });
        moves.extend(p.iter().map(|v| Move::Linear { x: v.x, y: v.y, z: -depth }));
        // Straight up before the next path, so no rapid crosses the material.
        moves.push(Move::Rapid { x: last.x, y: last.y, z: safe_z });
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapids_never_travel_sideways_below_the_safe_height() {
        let square = |x: f64| vec![Vec2::new(x, 0.0), Vec2::new(x + 5.0, 0.0), Vec2::new(x + 5.0, 5.0)];
        let moves = cut_moves(&[square(0.0), square(50.0)], 2.0, 5.0);
        let mut at = (0.0, 0.0, 5.0);
        for m in &moves {
            let (Move::Rapid { x, y, z } | Move::Linear { x, y, z }) = *m;
            if matches!(m, Move::Rapid { .. }) && (x, y) != (at.0, at.1) {
                assert!(at.2 >= 5.0 && z >= 5.0, "{moves:?}");
            }
            at = (x, y, z);
        }
        assert!(at.2 >= 5.0, "the tool ends clear of the material: {moves:?}");
    }
}
