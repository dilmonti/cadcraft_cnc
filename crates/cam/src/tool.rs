/// Parámetros básicos de una herramienta de fresado CNC
#[derive(Debug, Clone)]
pub struct Tool {
    pub number: u32,      // Número de herramienta (T1, T2...)
    pub name: String,     // Ej: "Fresa plana 6mm"
    pub diameter: f64,    // Diámetro en mm
    pub spindle_rpm: u32, // Velocidad del husillo (S)
    pub feed_rate: f64,   // Avance de corte (F) en mm/min
    pub plunge_rate: f64, // Avance de bajada en Z (mm/min)
}

impl Tool {
    /// A flat end mill that plunges at half its feed rate.
    pub fn flat(number: u32, diameter: f64, spindle_rpm: u32, feed_rate: f64) -> Tool {
        Tool { number, name: format!("Fresa plana {diameter:.1}mm"), diameter, spindle_rpm, feed_rate, plunge_rate: feed_rate / 2.0 }
    }
    pub fn radius(&self) -> f64 {
        self.diameter / 2.0
    }
}
