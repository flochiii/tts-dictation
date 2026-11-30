use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, IAudioCaptureClient, IAudioClient, IMMDeviceCollection, IMMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, MMDeviceEnumerator, WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
    STGM_READ,
};
use windows::Win32::System::Variant::VT_LPWSTR;

use crate::bus::{self, AudioErr, Msg};
use crate::config::Settings;
use crate::{logger, util};

pub const SAMPLE_RATE: u32 = 16000;
const BYTES_PER_SEC: usize = 32000;

static LEVEL: AtomicU32 = AtomicU32::new(0);

pub fn level() -> f32 {
    f32::from_bits(LEVEL.load(Ordering::Relaxed))
}

pub fn start(gen: u64, settings: Settings, stop: Arc<AtomicBool>) {
    thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_capture(&settings, &stop)
        }))
        .unwrap_or_else(|_| {
            logger::error("audio thread panicked");
            Err(AudioErr::Device("internal error".into()))
        });
        LEVEL.store(0.0f32.to_bits(), Ordering::Relaxed);
        match &result {
            Ok(wav) => logger::info(&format!("audio captured: {} bytes", wav.len())),
            Err(e) => logger::warn(&format!("audio error: {e:?}")),
        }
        bus::send(Msg::AudioDone { gen, result });
    });
}

fn run_capture(settings: &Settings, stop: &Arc<AtomicBool>) -> Result<Vec<u8>, AudioErr> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = capture_inner(settings, stop);
        CoUninitialize();
        result
    }
}

unsafe fn open_device(settings: &Settings) -> Result<(windows::Win32::Media::Audio::IMMDevice, IMMDeviceEnumerator), AudioErr> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| AudioErr::Device(format!("enumerator: {e}")))?;
    let mut device = None;
    if !settings.mic_device_id.is_empty() {
        let wid = util::wide(&settings.mic_device_id);
        if let Ok(d) = enumerator.GetDevice(PCWSTR(wid.as_ptr())) {
            device = Some(d);
        }
    }
    let device = match device {
        Some(d) => d,
        None => enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .map_err(|e| AudioErr::Device(format!("default device: {e}")))?,
    };
    Ok((device, enumerator))
}

unsafe fn capture_inner(settings: &Settings, stop: &Arc<AtomicBool>) -> Result<Vec<u8>, AudioErr> {
    let (device, _enumerator) = open_device(settings)?;
    let client: IAudioClient = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| AudioErr::Device(format!("activate: {e}")))?;

    let fmt = WAVEFORMATEX {
        wFormatTag: 1, // WAVE_FORMAT_PCM
        nChannels: 1,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };

    client
        .Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            10_000_000,
            0,
            &fmt,
            None,
        )
        .map_err(|e| AudioErr::Device(format!("initialize: {e}")))?;

    let capture: IAudioCaptureClient = client
        .GetService()
        .map_err(|e| AudioErr::Device(format!("capture service: {e}")))?;

    client
        .Start()
        .map_err(|e| AudioErr::Device(format!("start: {e}")))?;

    let max_bytes = settings.max_seconds as usize * BYTES_PER_SEC;
    let mut pcm: Vec<u8> = Vec::with_capacity(max_bytes.min(BYTES_PER_SEC * 30) + BYTES_PER_SEC);
    let mut max_level = 0.0f32;

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        loop {
            match capture.GetNextPacketSize() {
                Ok(0) => break,
                Ok(_) => {
                    let mut pdata: *mut u8 = std::ptr::null_mut();
                    let mut frames: u32 = 0;
                    let mut flags: u32 = 0;
                    if capture
                        .GetBuffer(&mut pdata, &mut frames, &mut flags, None, None)
                        .is_err()
                    {
                        break;
                    }
                    let bytes = frames as usize * 2;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || pdata.is_null() {
                        pcm.extend_from_slice(&vec![0u8; bytes]);
                    } else {
                        let slice = std::slice::from_raw_parts(pdata, bytes);
                        pcm.extend_from_slice(slice);
                    }
                    let _ = capture.ReleaseBuffer(frames);

                    if let Some(level) = rms_of(&pcm) {
                        if level > max_level {
                            max_level = level;
                        }
                        LEVEL.store(level.to_bits(), Ordering::Relaxed);
                    }
                }
                Err(e) => {
                    let _ = client.Stop();
                    return Err(AudioErr::Device(format!("get buffer: {e}")));
                }
            }
        }
        if pcm.len() >= max_bytes {
            break;
        }
        thread::sleep(Duration::from_millis(12));
    }

    let _ = client.Stop();

    if max_level < 0.001 {
        return Err(AudioErr::Silent);
    }
    logger::info(&format!("audio peak level {:.4}", max_level));
    let trimmed = trim_silence(&pcm)?;
    if trimmed.len() < (0.35 * BYTES_PER_SEC as f64) as usize {
        return Err(AudioErr::TooShort);
    }
    Ok(wav_bytes(&trimmed))
}

fn rms_of(data: &[u8]) -> Option<f32> {
    if data.len() < 4 {
        return None;
    }
    let take = data.len().min(960 * 2);
    let start = data.len() - take;
    let mut sum = 0.0f64;
    let mut count = 0u32;
    let mut i = start;
    while i + 1 < data.len() {
        let s = i16::from_le_bytes([data[i], data[i + 1]]) as f64;
        sum += s * s;
        count += 1;
        i += 2;
    }
    if count == 0 {
        return None;
    }
    let rms = (sum / count as f64).sqrt() / 32768.0;
    Some(rms as f32)
}

fn trim_silence(pcm: &[u8]) -> Result<Vec<u8>, AudioErr> {
    const FRAME_BYTES: usize = 480 * 2; // 30 ms
    if pcm.len() < FRAME_BYTES {
        return Err(AudioErr::TooShort);
    }
    let frames = pcm.len() / FRAME_BYTES;
    let mut levels = Vec::with_capacity(frames);
    for i in 0..frames {
        let frame = &pcm[i * FRAME_BYTES..(i + 1) * FRAME_BYTES];
        let mut sum = 0.0f64;
        let mut j = 0;
        while j + 1 < frame.len() {
            let s = i16::from_le_bytes([frame[j], frame[j + 1]]) as f64;
            sum += s * s;
            j += 2;
        }
        levels.push(((sum / 480.0).sqrt() / 32768.0) as f32);
    }
    // Adaptive threshold: quiet mics should still keep their speech.
    let mut sorted = levels.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let noise = sorted[sorted.len() / 6].max(0.0);
    let threshold = (noise * 2.0).clamp(0.0030, 0.030);
    let first = levels.iter().position(|&r| r > threshold);
    let last = levels.iter().rposition(|&r| r > threshold);
    match (first, last) {
        (Some(f), Some(l)) => {
            let pad = 8usize;
            let start_frame = f.saturating_sub(pad);
            let end_frame = ((l + pad + 1) * FRAME_BYTES).min(pcm.len());
            let out = pcm[start_frame * FRAME_BYTES..end_frame].to_vec();
            if out.len() >= (0.35 * BYTES_PER_SEC as f64) as usize {
                Ok(out)
            } else {
                Ok(pcm.to_vec())
            }
        }
        _ => Ok(pcm.to_vec()),
    }
}

fn wav_bytes(pcm: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

pub fn list_devices() -> Vec<(String, String)> {
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let result = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let r = enumerate_devices();
            CoUninitialize();
            r
        };
        let _ = tx.send(result);
    });
    rx.recv_timeout(Duration::from_secs(3)).unwrap_or_default()
}

unsafe fn enumerate_devices() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let enumerator: IMMDeviceEnumerator = match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
        Ok(e) => e,
        Err(e) => {
            logger::warn(&format!("devices enumerator: {e}"));
            return out;
        }
    };
    let collection: IMMDeviceCollection = match enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
        Ok(c) => c,
        Err(e) => {
            logger::warn(&format!("devices enumerate: {e}"));
            return out;
        }
    };
    let count = collection.GetCount().unwrap_or(0);
    for i in 0..count {
        let Ok(device) = collection.Item(i) else {
            continue;
        };
        let id = match device.GetId() {
            Ok(pw) => {
                let s = if pw.0.is_null() {
                    String::new()
                } else {
                    pw.to_string().unwrap_or_default()
                };
                if !pw.0.is_null() {
                    CoTaskMemFree(Some(pw.0 as *const core::ffi::c_void));
                }
                s
            }
            Err(_) => continue,
        };
        let mut name = String::new();
        if let Ok(store) = device.OpenPropertyStore(STGM_READ) {
            let key: *const PROPERTYKEY = &PKEY_Device_FriendlyName;
            if let Ok(mut pv) = store.GetValue(key) {
                let inner = &pv.Anonymous.Anonymous;
                if inner.vt == VT_LPWSTR {
                    let pw = inner.Anonymous.pwszVal;
                    if !pw.0.is_null() {
                        name = pw.to_string().unwrap_or_default();
                    }
                }
                let _ = PropVariantClear(&mut pv);
            }
        }
        if name.is_empty() {
            name = "Microphone".to_string();
        }
        out.push((id, name));
    }
    out
}
