use std::io::Read;
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::bus::{self, GroqErr, Msg};
use crate::config::Settings;
use crate::logger;

const ENDPOINT: &str = "https://api.groq.com/openai/v1/audio/transcriptions";
const MODELS_ENDPOINT: &str = "https://api.groq.com/openai/v1/models";

#[derive(Deserialize)]
struct TranscriptResponse {
    #[serde(default)]
    text: String,
    #[serde(default)]
    segments: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
    #[serde(default)]
    no_speech_prob: f32,
    #[serde(default)]
    text: String,
}

pub fn spawn(gen: u64, wav: Vec<u8>, settings: Settings) {
    thread::spawn(move || {
        let key = settings.api_key();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if key.trim().is_empty() {
                Err(GroqErr::NoKey)
            } else {
                transcribe(&key, &wav, &settings)
            }
        }))
        .unwrap_or_else(|_| {
            logger::error("groq transcription thread panicked");
            Err(GroqErr::Unknown("internal error".into()))
        });
        logger::info(&format!(
            "groq result gen={gen}: {}",
            match &result {
                Ok(t) => format!("ok {} chars", t.len()),
                Err(e) => format!("{e:?}"),
            }
        ));
        bus::send(Msg::Transcribed { gen, result, wav });
    });
}

fn agent() -> Result<ureq::Agent, GroqErr> {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(35)))
        .tls_config(tls)
        .build();
    Ok(config.new_agent())
}

fn transcribe(key: &str, wav: &[u8], settings: &Settings) -> Result<String, GroqErr> {
    let boundary = format!("----ttsboundary{}", crate::util::now_unix());
    let content_type = format!("multipart/form-data; boundary={boundary}");
    let auth = format!("Bearer {key}");
    let mut model = settings.model.clone();
    let mut fallback_done = false;
    let mut skip_wait = false;

    let mut last_err = GroqErr::Unknown("не выполнен запрос".into());
    for attempt in 0..2 {
        if attempt > 0 && !skip_wait {
            let wait = match &last_err {
                GroqErr::RateLimited => 2,
                _ => 1,
            };
            thread::sleep(Duration::from_secs(wait));
        }
        skip_wait = false;
        let body = build_multipart(&boundary, wav, settings, &model);
        let agent = agent()?;
        let resp = agent
            .post(ENDPOINT)
            .header("Authorization", &auth)
            .header("Content-Type", &content_type)
            .send(body.as_slice());

        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                last_err = GroqErr::Network(e.to_string());
                continue;
            }
        };

        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let mut body_reader = resp.into_body().into_reader();
        let mut text = String::new();
        let _ = body_reader.read_to_string(&mut text);

        if status == 200 {
            return parse_transcript(&text);
        }

        if status == 403 && text.contains("blocked") {
            if !fallback_done && model != "whisper-large-v3-turbo" {
                logger::warn(&format!("model {model} blocked, falling back to turbo"));
                model = "whisper-large-v3-turbo".into();
                fallback_done = true;
                skip_wait = true;
                last_err = GroqErr::Unknown("model fallback".into());
                continue;
            }
            last_err = GroqErr::Blocked;
            break;
        }

        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| text.chars().take(200).collect());

        last_err = match status {
            401 | 403 => GroqErr::Key,
            429 => {
                if let Some(secs) = retry_after {
                    thread::sleep(Duration::from_secs(secs.min(4)));
                }
                GroqErr::RateLimited
            }
            500..=599 => GroqErr::Server(status, message),
            _ => GroqErr::Unknown(format!("HTTP {status}: {message}")),
        };
        if !matches!(last_err, GroqErr::Server(..) | GroqErr::RateLimited) {
            break;
        }
    }
    Err(last_err)
}

fn parse_transcript(text: &str) -> Result<String, GroqErr> {
    let parsed: TranscriptResponse = serde_json::from_str(text)
        .map_err(|e| GroqErr::Unknown(format!("JSON: {e}")))?;
    let clean = parsed.text.trim().to_string();
    if clean.is_empty() {
        return Err(GroqErr::Empty);
    }
    if !parsed.segments.is_empty() {
        let all_noise = parsed
            .segments
            .iter()
            .all(|s| s.no_speech_prob > 0.6 && s.text.trim().len() < 40);
        if all_noise && clean.len() < 80 {
            return Err(GroqErr::Empty);
        }
    }
    Ok(clean)
}

fn build_multipart(boundary: &str, wav: &[u8], settings: &Settings, model: &str) -> Vec<u8> {
    let mut b: Vec<u8> = Vec::with_capacity(wav.len() + 1024);
    let mut field = |name: &str, value: &str| {
        b.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        b.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        b.extend_from_slice(value.as_bytes());
        b.extend_from_slice(b"\r\n");
    };
    field("model", model);
    field("response_format", "verbose_json");
    field("temperature", "0");
    if let Some(code) = settings.speech_lang.code() {
        field("language", code);
    }
    if !settings.prompt.trim().is_empty() {
        field("prompt", settings.prompt.trim());
    }

    b.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    b.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"clip.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
    );
    b.extend_from_slice(wav);
    b.extend_from_slice(b"\r\n");
    b.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    b
}

pub fn check_key_async(key: String, model: String) {
    thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check_key(&key, &model)
        }))
        .unwrap_or_else(|_| {
            logger::error("key check thread panicked");
            Err(GroqErr::Unknown("internal error".into()))
        });
        let (ok, message) = match result {
            Ok(_) => (true, String::new()),
            Err(GroqErr::Blocked) => (false, "model_blocked".to_string()),
            Err(e) => (false, format!("{e:?}")),
        };
        bus::send(Msg::KeyCheck { ok, message });
    });
}

fn check_key(key: &str, model: &str) -> Result<(), GroqErr> {
    let agent = agent()?;
    let resp = agent
        .get(MODELS_ENDPOINT)
        .header("Authorization", format!("Bearer {key}"))
        .call()
        .map_err(|e| GroqErr::Network(e.to_string()))?;
    match resp.status().as_u16() {
        200 => {}
        401 | 403 => return Err(GroqErr::Key),
        s => return Err(GroqErr::Unknown(format!("HTTP {s}"))),
    }

    // A key can be valid while the project blocks audio models; the models
    // endpoint does not reveal that, so probe the real transcription route.
    let first = probe_model(&agent, key, model);
    match first {
        Err(GroqErr::Blocked) if model != "whisper-large-v3-turbo" => {
            probe_model(&agent, key, "whisper-large-v3-turbo")
        }
        other => other,
    }
}

fn probe_model(agent: &ureq::Agent, key: &str, model: &str) -> Result<(), GroqErr> {
    let boundary = format!("----ttscheck{}", crate::util::now_unix());
    let mut probe = Settings::default();
    probe.model = model.to_string();
    let body = build_multipart(&boundary, &silent_wav(), &probe, model);
    let auth = format!("Bearer {key}");
    let ct = format!("multipart/form-data; boundary={boundary}");
    let resp = agent
        .post(ENDPOINT)
        .header("Authorization", &auth)
        .header("Content-Type", &ct)
        .send(body.as_slice())
        .map_err(|e| GroqErr::Network(e.to_string()))?;
    let status = resp.status().as_u16();
    let mut reader = resp.into_body().into_reader();
    let mut text = String::new();
    let _ = reader.read_to_string(&mut text);
    match status {
        200 | 400 | 422 => Ok(()),
        401 => Err(GroqErr::Key),
        403 => {
            if text.contains("blocked") {
                Err(GroqErr::Blocked)
            } else {
                Err(GroqErr::Key)
            }
        }
        _ => Ok(()),
    }
}

fn silent_wav() -> Vec<u8> {
    let pcm = vec![0u8; 16000 * 2 / 5];
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&(16000u32 * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_probe() {
        let settings = Settings::load();
        let key = settings.api_key();
        if key.is_empty() {
            return;
        }
        println!("KEY CHECK: {:?}", check_key(&key, &settings.model));
    }

    #[test]
    fn transcribe_wav_file() {
        let Ok(path) = std::env::var("TTS_TEST_WAV") else {
            return;
        };
        let wav = std::fs::read(&path).expect("read wav");
        let settings = Settings::load();
        let key = settings.api_key();
        assert!(!key.is_empty(), "no api key saved");
        match transcribe(&key, &wav, &settings) {
            Ok(text) => println!("TRANSCRIPT: {text}"),
            Err(e) => println!("GROQ ERROR: {e:?}"),
        }
    }
}
