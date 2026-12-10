//! Notification sounds, the same ones as LiquidCat and AeTint: small bells
//! synthesized on the fly (a sine with two harmonics and an exponential
//! decay) and played in the background with the Windows API, without blocking.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub enum Sound {
    /// A download finished: two rising notes (C6 -> G6).
    Done,
    /// A download failed: two falling notes, lower and softer.
    Error,
    /// A download started: one short, quiet tap.
    Ready,
    /// An archive was extracted: three quick rising notes (E6, G#6, B6).
    Extracted,
    /// An archive couldn't be extracted: two low notes a half step apart.
    ExtractFailed,
}

/// Settings → General → Sounds.
static ON: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

const RATE: u32 = 44_100;

/// (frequency Hz, start s, length s, relative volume)
fn notes(s: Sound) -> &'static [(f32, f32, f32, f32)] {
    match s {
        Sound::Done => &[(1046.5, 0.0, 0.55, 0.9), (1568.0, 0.11, 0.75, 0.8)],
        Sound::Error => &[(587.3, 0.0, 0.45, 0.8), (440.0, 0.16, 0.65, 0.8)],
        Sound::Ready => &[(1318.5, 0.0, 0.35, 0.7)],
        Sound::Extracted => &[(1318.5, 0.0, 0.3, 0.6), (1661.2, 0.07, 0.35, 0.6), (1975.5, 0.14, 0.7, 0.75)],
        Sound::ExtractFailed => &[(493.9, 0.0, 0.35, 0.7), (466.2, 0.13, 0.6, 0.7)],
    }
}

/// 16-bit mono PCM WAV with the sound already mixed.
fn wav(s: Sound) -> Vec<u8> {
    let ns = notes(s);
    let len = ns.iter().map(|n| n.1 + n.2).fold(0.0f32, f32::max);
    let total = (len * RATE as f32) as usize;
    let mut buf = vec![0f32; total];
    for &(freq, start, dur, vol) in ns {
        let s0 = (start * RATE as f32) as usize;
        let count = (dur * RATE as f32) as usize;
        for i in 0..count {
            let t = i as f32 / RATE as f32;
            // 6 ms attack (no click) and a bell-like exponential decay
            let env = (t / 0.006).min(1.0) * (-t * 6.5 / dur).exp();
            let w = std::f32::consts::TAU * freq * t;
            let v = (w.sin() + 0.25 * (2.0 * w).sin() + 0.08 * (3.0 * w).sin()) * env * vol;
            if let Some(x) = buf.get_mut(s0 + i) {
                *x += v;
            }
        }
    }
    // Moderate volume (peak at 30%) and a 15 ms fade at the end.
    let peak = buf.iter().fold(0.0f32, |m, x| m.max(x.abs())).max(1e-6);
    let fade = (0.015 * RATE as f32) as usize;
    let n = buf.len();
    let samples: Vec<i16> = buf
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let tail = if i + fade > n { (n - i) as f32 / fade as f32 } else { 1.0 };
            (x / peak * 0.30 * tail * i16::MAX as f32) as i16
        })
        .collect();

    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // size of the fmt chunk
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes()); // bytes per second
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for v in samples {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Plays the sound without waiting for it, unless sounds are off.
pub fn play(s: Sound) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    // PlaySound with SND_ASYNC reads the WAV from memory while it plays: the
    // data has to live as long as the program, so it's kept here.
    static CACHE: [OnceLock<Vec<u8>>; 5] = [const { OnceLock::new() }; 5];
    let data = CACHE[s as usize].get_or_init(|| wav(s));
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        PlaySoundW(data.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
    #[cfg(not(windows))]
    let _ = data;
}
