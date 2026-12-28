use crate::tool::Tool;

#[derive(Debug, Clone)]
pub enum Move {
    Rapid { x: f64, y: f64, z: f64 },   // G00
    Linear { x: f64, y: f64, z: f64 },  // G01
}

pub fn generate_gcode(tool: &Tool, moves: &[Move], safe_z: f64) -> String {
    let mut out = String::new();

    // Encabezado de seguridad
    out.push_str("(Generado por cadcraft_cnc)\n");
    out.push_str("G21 (Milimetros)\n");
    out.push_str("G90 (Coordenadas absolutas)\n");
    out.push_str(&format!("G00 Z{:.3}\n", safe_z));
    out.push_str(&format!("M03 S{}\n", tool.spindle_rpm));

    // Movimientos
    for m in moves {
        match m {
            Move::Rapid { x, y, z } => {
                out.push_str(&format!("G00 X{:.3} Y{:.3} Z{:.3}\n", x, y, z));
            }
            Move::Linear { x, y, z } => {
                out.push_str(&format!(
                    "G01 X{:.3} Y{:.3} Z{:.3} F{:.1}\n",
                    x, y, z, tool.feed_rate
                ));
            }
        }
    }

    // Pie de programa
    out.push_str(&format!("G00 Z{:.3}\n", safe_z));
    out.push_str("M05 (Apagar husillo)\n");
    out.push_str("M30 (Fin de programa)\n");

    out
}
