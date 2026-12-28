/// Parámetros básicos de una herramienta de fresado CNC
#[derive(Debug, Clone)]
pub struct Tool {
    pub number: u32,       // Número de herramienta (T1, T2...)
    pub name: String,      // Ej: "Fresa plana 6mm"
    pub diameter: f64,     // Diámetro en mm
    pub spindle_rpm: u32,  // Velocidad del husillo (S)
    pub feed_rate: f64,    // Avance de corte (F) en mm/min
    pub plunge_rate: f64,  // Avance de bajada en Z (mm/min)
}

impl Tool {
    pub fn radius(&self) -> f64 {
        self.diameter / 2.0
    }
}
