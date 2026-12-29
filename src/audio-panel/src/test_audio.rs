use std::sync::Arc;

use hikari_audio_core::{DisplayAudio, ram_audio_store};

pub(crate) fn partly_decoded_audio(
    rate: i32,
    seconds: i64,
    decoded_seconds: i64,
    mut sample_at: impl FnMut(i64) -> i16,
) -> Arc<DisplayAudio> {
    let count = i64::from(rate) * seconds;
    let decoded = i64::from(rate) * decoded_seconds;
    let audio = Arc::new(DisplayAudio::new(rate, count, Some(ram_audio_store(1))));
    let mut chunk = vec![0i16; 4096];
    let mut written = 0i64;
    while written < decoded {
        let n = (decoded - written).min(chunk.len() as i64) as usize;
        for (i, sample) in chunk.iter_mut().take(n).enumerate() {
            *sample = sample_at(written + i as i64);
        }
        audio.append_frames(&chunk[..n], n as i64, 1);
        written += n as i64;
    }
    audio
}

pub(crate) fn decoded_audio(
    rate: i32,
    seconds: i64,
    sample_at: impl FnMut(i64) -> i16,
) -> Arc<DisplayAudio> {
    let audio = partly_decoded_audio(rate, seconds, seconds, sample_at);
    audio.finish();
    audio
}

pub(crate) fn sine(rate: i32, freq: f64, amplitude: f64) -> impl Fn(i64) -> i16 {
    move |frame| {
        let t = frame as f64 / f64::from(rate);
        ((2.0 * std::f64::consts::PI * freq * t).sin() * amplitude) as i16
    }
}
