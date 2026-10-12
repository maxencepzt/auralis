//! Equal-tempered note naming. Scientific octave numbering: La4 / A4 = reference (440 Hz),
//! so 110 Hz is La2.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Notation {
    /// Do Ré Mi Fa Sol La Si
    #[default]
    French,
    /// C D E F G A B
    English,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteInfo {
    /// MIDI number of the nearest note (69 = La4).
    pub midi: i32,
    /// Deviation from that note, −50..+50.
    pub cents: f32,
    pub target_hz: f32,
}

pub fn nearest_note(freq_hz: f32, a4_hz: f32) -> NoteInfo {
    let _ = (freq_hz, a4_hz);
    unimplemented!("contract stub")
}

pub fn midi_to_hz(midi: f32, a4_hz: f32) -> f32 {
    let _ = (midi, a4_hz);
    unimplemented!("contract stub")
}

/// Pitch class without octave: "Do", "Do#", "Ré"… or "C", "C#", "D"…
pub fn pitch_class(midi: i32, notation: Notation) -> &'static str {
    let _ = (midi, notation);
    unimplemented!("contract stub")
}

/// Octave number in scientific notation (MIDI 60 → 4).
pub fn octave(midi: i32) -> i32 {
    let _ = midi;
    unimplemented!("contract stub")
}

/// Pitch class followed by octave: "La2", "Do#4", "A2".
pub fn note_name(midi: i32, notation: Notation) -> String {
    let _ = (midi, notation);
    unimplemented!("contract stub")
}
