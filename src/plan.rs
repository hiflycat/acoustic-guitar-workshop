use serde::Serialize;

/// String 6 (bass) to 1 (treble), or in stroke order for a brush.
pub type Frets = Vec<(usize, i32)>;

#[derive(Clone, Debug, Default)]
pub struct Pick {
    pub t: f64,
    pub stop: f64,
    pub rel: f64,
    pub midi: i32,
    pub string: usize,
    pub strength: f64,
    pub kind: char,  // p = pluck; v, ^ = layers of a brush
    pub art: String, // H, P, S or empty
    pub smove: f64,
    pub legato: f64,
    pub slot: i32, // sixteenth-note index, -1 for the lead
}

#[derive(Clone, Debug, Default)]
pub struct Brush {
    pub t: f64,
    pub end: f64,
    pub mode: usize,
    pub weight: f64,
    pub slot: i32,
    pub frets: Frets,
    pub key: Option<String>, // only for a sampled stroke
}

#[derive(Clone, Debug, Default)]
pub struct Touch {
    pub t: f64,
    pub lead: bool,
    pub what: String,
    pub db: f64,
    pub strong: bool,
    pub duration: Option<f64>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Texture {
    pub beat: usize,
    pub pattern: String,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub lead: Vec<Pick>,
    pub backing: Vec<Pick>,
    pub brushes: Vec<Brush>,
    pub touches: Vec<Touch>,
    pub textures: Vec<Texture>,
}
