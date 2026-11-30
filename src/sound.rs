use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

static START: OnceLock<Vec<u8>> = OnceLock::new();
static STOP: OnceLock<Vec<u8>> = OnceLock::new();

pub fn init() {
    let _ = START.set(make_wav(740.0, 60));
    let _ = STOP.set(make_wav(520.0, 45));
}

fn make_wav(freq: f32, ms: u32) -> Vec<u8> {
    let rate = 22050u32;
    let samples = rate * ms / 1000;
    let mut pcm = Vec::with_capacity(samples as usize * 2);
    for i in 0..samples {
        let t = i as f32 / rate as f32;
        let dur = ms as f32 / 1000.0;
        let fade = if t < 0.01 {
            t / 0.01
        } else if t > dur - 0.015 {
            ((dur - t) / 0.015).max(0.0)
        } else {
            1.0
        };
        let v = (t * freq * std::f32::consts::TAU).sin() * fade * 0.16;
        let s = (v * 32767.0) as i16;
        pcm.extend_from_slice(&s.to_le_bytes());
    }
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}

fn play(buf: &'static Vec<u8>) {
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(buf.as_ptr() as *const u16),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

pub fn start() {
    if let Some(b) = START.get() {
        play(b);
    }
}

pub fn stop() {
    if let Some(b) = STOP.get() {
        play(b);
    }
}
