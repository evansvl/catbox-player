//! What the players on the computer and the phone do with the sound itself.

pub mod equalizer;
mod loudness;

pub use equalizer::{BANDS, FREQUENCIES, MAX_BAND_GAIN};
pub use loudness::{Error, Loudness, Meter};

/// Settings of the equalizer to choose from, in dB from low to high.
pub const PRESETS: [(&str, [f32; BANDS]); 8] = [
    ("Flat", [0.0; BANDS]),
    ("Bass", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    (
        "Less bass",
        [-6.0, -5.0, -4.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ),
    ("Treble", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 4.0, 5.0, 6.0]),
    (
        "Voice",
        [-3.0, -2.0, -1.0, 0.0, 2.0, 4.0, 4.0, 2.0, 0.0, -1.0],
    ),
    ("Rock", [4.0, 3.0, 2.0, 0.0, -1.0, -1.0, 1.0, 2.0, 3.0, 4.0]),
    (
        "Electronic",
        [5.0, 4.0, 1.0, 0.0, -2.0, 1.0, 0.0, 1.0, 4.0, 5.0],
    ),
    (
        "Quiet listening",
        [6.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 4.0],
    ),
];
