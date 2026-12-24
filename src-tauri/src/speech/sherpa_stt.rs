//! Local STT via sherpa-onnx (Silero VAD + Moonshine tiny EN) and cpal mic capture.
//!
//! Swap models by changing [`super::models`]; swap engines by implementing [`SpeechToText`].

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sherpa_onnx::{
    LinearResampler, OfflineRecognizer, OfflineRecognizerConfig, VadModelConfig,
    VoiceActivityDetector,
};

use super::audio::MicCapture;
use super::error::SpeechError;
use super::models::{self, SttModelPaths};
use super::recognizer::{ListenCallbacks, SpeechToText};

const TARGET_SAMPLE_RATE: i32 = 16_000;
const VAD_WINDOW: usize = 512;
/// End listen after this much silence once speech was heard (matches prior WinRT ~1.5s).
const SILENCE_END_SECS: f32 = 1.5;
const RECV_TIMEOUT: Duration = Duration::from_millis(100);

pub struct SherpaSpeechToText {
    models_root: PathBuf,
}

impl SherpaSpeechToText {
    pub fn new(models_root: PathBuf) -> Self {
        Self { models_root }
    }
}

impl SpeechToText for SherpaSpeechToText {
    fn available(&self) -> bool {
        // Backend is compiled in; first listen downloads models if needed.
        MicCapture::default_input_available()
    }

    fn listen(
        &self,
        cancel: &AtomicBool,
        commit: &AtomicBool,
        callbacks: ListenCallbacks<'_>,
    ) -> Result<String, SpeechError> {
        let paths = models::ensure_stt_models(&self.models_root)?;
        let recognizer = create_recognizer(&paths)?;
        let vad = create_vad(&paths)?;

        let mic = MicCapture::start()?;
        let resampler = if mic.sample_rate as i32 != TARGET_SAMPLE_RATE {
            Some(
                LinearResampler::create(mic.sample_rate as i32, TARGET_SAMPLE_RATE).ok_or_else(
                    || SpeechError::Engine("Failed to create audio resampler.".to_string()),
                )?,
            )
        } else {
            None
        };

        let mut buffer: Vec<f32> = Vec::new();
        let mut offset: usize = 0;
        let mut accumulated = String::new();
        let mut last_emitted = String::new();
        let mut heard_speech = false;
        let mut last_activity = Instant::now();
        let mut speech_detected = false;

        loop {
            if cancel.load(Ordering::SeqCst) {
                break;
            }

            match mic.recv_timeout(RECV_TIMEOUT) {
                Some(samples) if !samples.is_empty() => {
                    if let Some(ref resampler) = resampler {
                        let resampled = resampler.resample(&samples, false);
                        buffer.extend_from_slice(&resampled);
                    } else {
                        buffer.extend_from_slice(&samples);
                    }
                }
                Some(_) => {}
                None => {
                    // Timeout or disconnect — still check silence / cancel below.
                }
            }

            while offset + VAD_WINDOW <= buffer.len() {
                vad.accept_waveform(&buffer[offset..offset + VAD_WINDOW]);
                offset += VAD_WINDOW;
                if vad.detected() {
                    heard_speech = true;
                    speech_detected = true;
                    last_activity = Instant::now();
                } else if speech_detected {
                    speech_detected = false;
                    last_activity = Instant::now();
                }
            }

            // Bound pre-roll before first speech.
            if !heard_speech && buffer.len() > 10 * VAD_WINDOW {
                let trim = buffer.len() - 10 * VAD_WINDOW;
                offset = offset.saturating_sub(trim);
                buffer.drain(0..trim);
            }

            while !vad.is_empty() {
                if let Some(segment) = vad.front() {
                    let text = decode_segment(&recognizer, segment.samples())?;
                    vad.pop();
                    if !text.is_empty() {
                        append_transcript(&mut accumulated, &text);
                        if accumulated != last_emitted {
                            (callbacks.on_partial)(&accumulated);
                            last_emitted = accumulated.clone();
                        }
                        last_activity = Instant::now();
                    }
                } else {
                    break;
                }
            }

            if heard_speech
                && !vad.detected()
                && last_activity.elapsed().as_secs_f32() >= SILENCE_END_SECS
            {
                break;
            }
        }

        // Flush remaining speech on stop.
        vad.flush();
        while !vad.is_empty() {
            if let Some(segment) = vad.front() {
                let text = decode_segment(&recognizer, segment.samples())?;
                vad.pop();
                if !text.is_empty() {
                    append_transcript(&mut accumulated, &text);
                }
            } else {
                break;
            }
        }

        if accumulated != last_emitted && !accumulated.is_empty() {
            (callbacks.on_partial)(&accumulated);
        }

        if !commit.load(Ordering::SeqCst) {
            return Ok(String::new());
        }

        Ok(accumulated.trim().to_string())
    }
}

fn create_vad(paths: &SttModelPaths) -> Result<VoiceActivityDetector, SpeechError> {
    let mut config = VadModelConfig::default();
    config.silero_vad.model = Some(path_string(&paths.silero_vad));
    config.silero_vad.threshold = 0.5;
    config.silero_vad.min_silence_duration = 0.5;
    config.silero_vad.min_speech_duration = 0.25;
    config.silero_vad.max_speech_duration = 30.0;
    config.silero_vad.window_size = VAD_WINDOW as i32;
    config.sample_rate = TARGET_SAMPLE_RATE;
    config.num_threads = 1;
    config.debug = false;

    VoiceActivityDetector::create(&config, 20.0)
        .ok_or_else(|| SpeechError::Engine("Failed to create voice activity detector.".into()))
}

fn create_recognizer(paths: &SttModelPaths) -> Result<OfflineRecognizer, SpeechError> {
    let mut config = OfflineRecognizerConfig::default();
    config.model_config.moonshine.encoder = Some(path_string(&paths.moonshine_encoder));
    config.model_config.moonshine.merged_decoder = Some(path_string(&paths.moonshine_decoder));
    config.model_config.tokens = Some(path_string(&paths.moonshine_tokens));
    config.model_config.provider = Some("cpu".into());
    config.model_config.num_threads = 2;
    config.model_config.debug = false;

    OfflineRecognizer::create(&config)
        .ok_or_else(|| SpeechError::Engine("Failed to load speech recognition model.".into()))
}

fn decode_segment(recognizer: &OfflineRecognizer, samples: &[f32]) -> Result<String, SpeechError> {
    if samples.is_empty() {
        return Ok(String::new());
    }
    let stream = recognizer.create_stream();
    stream.accept_waveform(TARGET_SAMPLE_RATE, samples);
    recognizer.decode(&stream);
    let text = stream
        .get_result()
        .map(|result| result.text.trim().to_string())
        .unwrap_or_default();
    Ok(text)
}

fn append_transcript(accumulated: &mut String, text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    if !accumulated.is_empty() && !accumulated.ends_with(' ') {
        accumulated.push(' ');
    }
    accumulated.push_str(trimmed);
}

fn path_string(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}
