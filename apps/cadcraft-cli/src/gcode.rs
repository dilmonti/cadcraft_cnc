use std::path::Path;

use cadcraft_cam::postprocessor::{generate_gcode, Move};
use cadcraft_cam::tool::Tool;

use crate::args::GcodeArgs;
use crate::error::CliError;

pub(crate) fn run(args: &GcodeArgs) -> Result<(), CliError> {
    let tool = Tool {
        number: 1,
        name: format!("Fresa plana {:.1}mm", args.tool_diameter),
        diameter: args.tool_diameter,
        spindle_rpm: args.rpm,
        feed_rate: args.feed,
        plunge_rate: args.feed / 2.0,
    };

    // Trayectoria de prueba: cuadrado de 50x50 mm a Z=-1.0 mm
    let moves = vec![
        Move::Rapid { x: 0.0, y: 0.0, z: args.safe_z },
        Move::Linear { x: 0.0, y: 0.0, z: -1.0 },
        Move::Linear { x: 50.0, y: 0.0, z: -1.0 },
        Move::Linear { x: 50.0, y: 50.0, z: -1.0 },
        Move::Linear { x: 0.0, y: 50.0, z: -1.0 },
        Move::Linear { x: 0.0, y: 0.0, z: -1.0 },
    ];

    let gcode = generate_gcode(&tool, &moves, args.safe_z);

    if let Some(output) = &args.output {
        std::fs::write(Path::new(output), &gcode).map_err(|e| CliError::Io(e))?;
        println!("G-Code guardado en {}", output.display());
    } else {
        print!("{gcode}");
    }

    Ok(())
}
