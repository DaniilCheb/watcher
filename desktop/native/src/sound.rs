//! The completion chime. macOS plays its Glass sound; other systems don't ship one we can rely on,
//! so this synthesizes a short glass-like ping instead.

use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, Sink};

const RATE: u32 = 44_100;

fn chime() -> Vec<f32> {
    let partials = [(1568.0, 1.0), (2349.0, 0.5), (3136.0, 0.25), (4186.0, 0.12)];
    let length = (RATE as f32 * 0.9) as usize;
    let attack = RATE as f32 * 0.002;
    (0..length)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let rise = (i as f32 / attack).min(1.0);
            let sum: f32 = partials
                .iter()
                .enumerate()
                .map(|(n, (f, a))| {
                    // Higher partials fade faster, like struck glass.
                    let decay = (-t * (5.0 + n as f32 * 3.0)).exp();
                    a * decay * (std::f32::consts::TAU * f * t).sin()
                })
                .sum();
            sum * rise * 0.35 / 1.87
        })
        .collect()
}

/// Plays the chime on its own thread. Does nothing when there is no audio output.
pub fn play() {
    std::thread::spawn(|| {
        let Ok((_stream, handle)) = OutputStream::try_default() else {
            eprintln!("Watcher found no audio output for its completion sound");
            return;
        };
        let Ok(sink) = Sink::try_new(&handle) else { return };
        sink.append(SamplesBuffer::new(1, RATE, chime()));
        sink.sleep_until_end();
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn chime_stays_in_range() {
        let samples = super::chime();
        assert!(samples.iter().all(|s| s.abs() <= 1.0));
        assert!(samples.iter().any(|s| s.abs() > 0.1));
    }
}
