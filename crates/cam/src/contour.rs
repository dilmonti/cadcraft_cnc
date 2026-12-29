//! The contours of a drawing's model space, in millimetres, for the tool to follow.

use std::collections::BTreeMap;

use cadcraft_doc::{Drawing, Entity, EntityKind, Prim};
use cadcraft_geom::{EPS, Vec2, Vec3};

use crate::path::{Path, Step};
use crate::postprocessor::Move;

/// How far a chord may run from the curve it replaces, in mm.
const CHORD_TOLERANCE_MM: f64 = 0.001;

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

/// The contours of `d`'s model space, or of its layer `only`, where `units_per_mm` drawing units
/// make a millimetre.
pub fn contours(d: &Drawing, units_per_mm: f64, only: Option<&str>) -> Contours {
    let mut out = Contours::default();
    for e in d.model.iter().filter(|e| only.is_none_or(|l| same_layer(l, &e.common.layer))) {
        if !shown(d, e) {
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

/// Whether `e` is visible, on a layer that is on, thawed and plotted.
fn shown(d: &Drawing, e: &Entity) -> bool {
    e.common.visible && d.layer(&e.common.layer).is_none_or(|l| l.on && !l.frozen && l.plot)
}

/// The layers of `d` with something [`contours`] can follow, by name.
pub fn cuttable_layers(d: &Drawing) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in d.model.iter() {
        let layer = &e.common.layer;
        if !out.iter().any(|l| same_layer(l, layer)) && shown(d, e) && path(e, 1.0).is_some() {
            out.push(layer.clone());
        }
    }
    out.sort_by_cached_key(|l| l.to_lowercase());
    out
}

/// Whether two layer names are the same layer: case doesn't count.
pub fn same_layer(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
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

/// The most passes one cut may take.
const MAX_PASSES: f64 = 1000.0;

/// How deep each pass goes, in mm: `step` further each time, the last one at `depth` exactly.
/// Without a step, or with one deeper than the cut, there is one pass. `None` when it would take
/// more than 1000 passes.
pub fn pass_depths(depth: f64, step: Option<f64>) -> Option<Vec<f64>> {
    let step = step.unwrap_or(depth);
    if depth / step > MAX_PASSES {
        return None;
    }
    let mut out = Vec::new();
    let mut z = step;
    // Rounding must not add a last pass that cuts nothing.
    while z < depth - 1e-6 {
        out.push(z);
        z += step;
    }
    out.push(depth);
    Some(out)
}

/// Moves that cut each path at every depth of `passes` (mm below Z 0) before going on to the next,
/// travelling between paths at `safe_z`. The tool stays down between passes: a closed path goes
/// round again from its start, an open one is cut back the other way.
pub fn cut_moves(paths: &[Path], passes: &[f64], safe_z: f64) -> Vec<Move> {
    let mut moves = Vec::new();
    for p in paths {
        moves.push(Move::Rapid { x: p.start.x, y: p.start.y, z: safe_z });
        let back = p.reversed();
        let mut at = p.start;
        for (i, depth) in passes.iter().enumerate() {
            let pass = if p.is_closed() || i % 2 == 0 { p } else { &back };
            // Down to this pass, then along it.
            moves.push(Move::Linear { x: pass.start.x, y: pass.start.y, z: -depth });
            moves.extend(pass.steps.iter().map(|s| match *s {
                Step::Line { to } => Move::Linear { x: to.x, y: to.y, z: -depth },
                Step::Arc { to, center, ccw } => Move::Arc { x: to.x, y: to.y, z: -depth, cx: center.x, cy: center.y, ccw },
            }));
            at = pass.end();
        }
        // Straight up before the next path, so no rapid crosses the material.
        moves.push(Move::Rapid { x: at.x, y: at.y, z: safe_z });
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_go_down_by_the_step_and_end_at_the_depth() {
        assert_eq!(pass_depths(9.0, Some(3.0)).unwrap(), [3.0, 6.0, 9.0]);
        // What is left over is the last pass, and rounding adds none.
        assert_eq!(pass_depths(8.0, Some(3.0)).unwrap(), [3.0, 6.0, 8.0]);
        assert_eq!(pass_depths(0.3, Some(0.1)).unwrap().len(), 3);
        assert_eq!(pass_depths(9.0, None).unwrap(), [9.0]);
        assert_eq!(pass_depths(2.0, Some(3.0)).unwrap(), [2.0]);
        assert!(pass_depths(9.0, Some(1e-9)).is_none());
    }

    #[test]
    fn the_tool_only_moves_sideways_at_the_safe_height_or_along_the_path() {
        let open = vec![Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 5.0)];
        let closed = vec![Vec2::new(50.0, 0.0), Vec2::new(55.0, 0.0), Vec2::new(55.0, 5.0), Vec2::new(50.0, 0.0)];
        for passes in [&[3.0, 6.0][..], &[3.0, 6.0, 9.0]] {
            let paths = [open.clone(), closed.clone()];
            let moves = cut_moves(&paths.clone().map(|p| Path::fit(&p).unwrap()), passes, 5.0);
            let mut at = (Vec2::new(0.0, 0.0), 5.0);
            for m in &moves {
                let (Move::Rapid { x, y, z } | Move::Linear { x, y, z } | Move::Arc { x, y, z, .. }) = *m;
                let to = Vec2::new(x, y);
                if to != at.0 {
                    let along = paths.iter().any(|p| p.windows(2).any(|w| (w[0], w[1]) == (at.0, to) || (w[1], w[0]) == (at.0, to)));
                    let level = at.1 == z;
                    assert!((at.1 >= 5.0 && z >= 5.0) || (along && level && matches!(m, Move::Linear { .. })), "{m:?} from {at:?}");
                }
                at = (to, z);
            }
            assert!(at.1 >= 5.0, "the tool ends clear of the material: {moves:?}");
        }
    }
}
