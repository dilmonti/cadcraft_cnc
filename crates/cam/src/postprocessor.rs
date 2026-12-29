use crate::tool::Tool;

#[derive(Debug, Clone)]
pub enum Move {
    Rapid {
        x: f64,
        y: f64,
        z: f64,
    }, // G00
    Linear {
        x: f64,
        y: f64,
        z: f64,
    }, // G01
    /// G03 when `ccw`, else G02: around (`cx`, `cy`) at the height the tool is at.
    Arc {
        x: f64,
        y: f64,
        z: f64,
        cx: f64,
        cy: f64,
        ccw: bool,
    },
}

/// The moves one tool makes.
#[derive(Debug, Clone)]
pub struct Operation {
    pub tool: Tool,
    pub moves: Vec<Move>,
}

/// The program that runs `operations` in order. One that uses several tools asks for each with
/// `T.. M06`, with the spindle stopped at `safe_z`; it sets no tool length offset. One that uses a
/// single tool has no tool change.
pub fn generate_gcode(operations: &[Operation], safe_z: f64) -> String {
    let mut out = String::new();

    // Encabezado de seguridad
    out.push_str("(Generado por cadcraft_cnc)\n");
    out.push_str("G21 (Milimetros)\n");
    out.push_str("G17 (Plano XY)\n");
    out.push_str("G90 (Coordenadas absolutas)\n");
    out.push_str(&format!("G00 Z{:.3}\n", safe_z));

    let several = operations.iter().zip(operations.iter().skip(1)).any(|(a, b)| a.tool.number != b.tool.number);
    let mut loaded = None;
    let mut rpm = None;
    for op in operations {
        if several && loaded != Some(op.tool.number) {
            if rpm.take().is_some() {
                out.push_str(&format!("G00 Z{safe_z:.3}\nM05\n"));
            }
            out.push_str(&format!("T{} M06 (D{:.3})\n", op.tool.number, op.tool.diameter));
            // The new tool may be longer: back to the safe height before it moves sideways.
            out.push_str(&format!("G00 Z{safe_z:.3}\n"));
            loaded = Some(op.tool.number);
        }
        if rpm != Some(op.tool.spindle_rpm) {
            out.push_str(&format!("M03 S{}\n", op.tool.spindle_rpm));
            rpm = Some(op.tool.spindle_rpm);
        }
        push_moves(&mut out, op, safe_z);
    }

    // Pie de programa
    out.push_str(&format!("G00 Z{:.3}\n", safe_z));
    out.push_str("M05 (Apagar husillo)\n");
    out.push_str("M30 (Fin de programa)\n");

    out
}

fn push_moves(out: &mut String, op: &Operation, safe_z: f64) {
    let tool = &op.tool;
    // Lowering the tool, straight down or on a slope, uses the plunge rate.
    let mut current_z = safe_z;
    // Where the tool is as the program says it, rounded: arc centres are given from there.
    let rounded = |v: f64| (v * 1000.0).round() / 1000.0;
    let mut at = (0.0, 0.0);
    for m in &op.moves {
        match m {
            Move::Rapid { x, y, z } => {
                out.push_str(&format!("G00 X{:.3} Y{:.3} Z{:.3}\n", x, y, z));
                at = (rounded(*x), rounded(*y));
                current_z = *z;
            }
            Move::Linear { x, y, z } => {
                let feed = if *z < current_z { tool.plunge_rate } else { tool.feed_rate };
                out.push_str(&format!("G01 X{:.3} Y{:.3} Z{:.3} F{:.1}\n", x, y, z, feed));
                at = (rounded(*x), rounded(*y));
                current_z = *z;
            }
            Move::Arc { x, y, z, cx, cy, ccw } => {
                let code = if *ccw { "G03" } else { "G02" };
                let (i, j) = (cx - at.0, cy - at.1);
                out.push_str(&format!("{code} X{x:.3} Y{y:.3} I{i:.4} J{j:.4} F{:.1}\n", tool.feed_rate));
                at = (rounded(*x), rounded(*y));
                current_z = *z;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_moves_that_lower_the_tool_use_the_plunge_rate() {
        let tool = Tool { number: 1, name: "test".into(), diameter: 6.0, spindle_rpm: 1000, feed_rate: 800.0, plunge_rate: 200.0 };
        let moves = vec![
            Move::Rapid { x: 0.0, y: 0.0, z: 5.0 },
            Move::Linear { x: 0.0, y: 0.0, z: -1.0 },
            Move::Linear { x: 9.0, y: 0.0, z: -1.0 },
            Move::Linear { x: 9.0, y: 9.0, z: -2.0 },
            Move::Linear { x: 9.0, y: 9.0, z: 0.0 },
        ];
        let gcode = generate_gcode(&[Operation { tool, moves }], 5.0);
        let feeds: Vec<&str> = gcode.lines().filter(|l| l.starts_with("G01")).filter_map(|l| l.split(" F").nth(1)).collect();
        assert_eq!(feeds, ["200.0", "800.0", "200.0", "800.0"], "{gcode}");
    }
}
