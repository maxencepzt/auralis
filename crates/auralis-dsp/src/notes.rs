//! Equal-tempered note naming. Scientific octave numbering: La4 / A4 = reference (440 Hz),
//! so 110 Hz is La2.

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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

const FRENCH: [&str; 12] = [
    "Do", "Do#", "Ré", "Ré#", "Mi", "Fa", "Fa#", "Sol", "Sol#", "La", "La#", "Si",
];
const ENGLISH: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub fn nearest_note(freq_hz: f32, a4_hz: f32) -> NoteInfo {
    let exact = 69.0 + 12.0 * (freq_hz / a4_hz).log2();
    let nearest = exact.round();
    NoteInfo {
        // `as` saturates, so 0 Hz (−inf) yields i32::MIN instead of panicking.
        midi: nearest as i32,
        cents: 100.0 * (exact - nearest),
        target_hz: midi_to_hz(nearest, a4_hz),
    }
}

pub fn midi_to_hz(midi: f32, a4_hz: f32) -> f32 {
    a4_hz * ((midi - 69.0) / 12.0).exp2()
}

/// Pitch class without octave: "Do", "Do#", "Ré"… or "C", "C#", "D"…
pub fn pitch_class(midi: i32, notation: Notation) -> &'static str {
    let names = match notation {
        Notation::French => &FRENCH,
        Notation::English => &ENGLISH,
    };
    names[midi.rem_euclid(12) as usize]
}

/// Octave number in scientific notation (MIDI 60 → 4).
pub fn octave(midi: i32) -> i32 {
    midi.div_euclid(12) - 1
}

/// Pitch class followed by octave: "La2", "Do#4", "A2".
pub fn note_name(midi: i32, notation: Notation) -> String {
    format!("{}{}", pitch_class(midi, notation), octave(midi))
}
