use crate::tool::Tool;

#[derive(Debug, Clone)]
pub enum Move {
    Rapid { x: f64, y: f64, z: f64 },  // G00
    Linear { x: f64, y: f64, z: f64 }, // G01
}

pub fn generate_gcode(tool: &Tool, moves: &[Move], safe_z: f64) -> String {
    let mut out = String::new();

    // Encabezado de seguridad
    out.push_str("(Generado por cadcraft_cnc)\n");
    out.push_str("G21 (Milimetros)\n");
    out.push_str("G90 (Coordenadas absolutas)\n");
    out.push_str(&format!("G00 Z{:.3}\n", safe_z));
    out.push_str(&format!("M03 S{}\n", tool.spindle_rpm));

    // Lowering the tool, straight down or on a slope, uses the plunge rate.
    let mut current_z = safe_z;
    for m in moves {
        match m {
            Move::Rapid { x, y, z } => {
                out.push_str(&format!("G00 X{:.3} Y{:.3} Z{:.3}\n", x, y, z));
                current_z = *z;
            }
            Move::Linear { x, y, z } => {
                let feed = if *z < current_z { tool.plunge_rate } else { tool.feed_rate };
                out.push_str(&format!("G01 X{:.3} Y{:.3} Z{:.3} F{:.1}\n", x, y, z, feed));
                current_z = *z;
            }
        }
    }

    // Pie de programa
    out.push_str(&format!("G00 Z{:.3}\n", safe_z));
    out.push_str("M05 (Apagar husillo)\n");
    out.push_str("M30 (Fin de programa)\n");

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_moves_that_lower_the_tool_use_the_plunge_rate() {
        let tool = Tool { number: 1, name: "test".into(), diameter: 6.0, spindle_rpm: 1000, feed_rate: 800.0, plunge_rate: 200.0 };
        let moves = [
            Move::Rapid { x: 0.0, y: 0.0, z: 5.0 },
            Move::Linear { x: 0.0, y: 0.0, z: -1.0 },
            Move::Linear { x: 9.0, y: 0.0, z: -1.0 },
            Move::Linear { x: 9.0, y: 9.0, z: -2.0 },
            Move::Linear { x: 9.0, y: 9.0, z: 0.0 },
        ];
        let gcode = generate_gcode(&tool, &moves, 5.0);
        let feeds: Vec<&str> = gcode.lines().filter(|l| l.starts_with("G01")).filter_map(|l| l.split(" F").nth(1)).collect();
        assert_eq!(feeds, ["200.0", "800.0", "200.0", "800.0"], "{gcode}");
    }
}
