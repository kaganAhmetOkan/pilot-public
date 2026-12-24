//! Local TTS via sherpa-onnx Kokoro int8 + cpal playback.
//!
//! Swap models by changing [`super::models`]; swap engines by implementing [`TextToSpeech`].

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig,
    OfflineTtsModelConfig,
};

use super::audio::{self, default_output_available};
use super::error::SpeechError;
use super::models::{self, KOKORO_DEFAULT_SID, TtsModelPaths};
use super::synthesizer::TextToSpeech;

pub struct SherpaTextToSpeech {
    models_root: PathBuf,
    /// Cached Kokoro engine; loaded on first warm/speak and reused for the process lifetime.
    engine: Mutex<Option<OfflineTts>>,
}

impl SherpaTextToSpeech {
    pub fn new(models_root: PathBuf) -> Self {
        Self {
            models_root,
            engine: Mutex::new(None),
        }
    }

    /// Ensure the ONNX engine is loaded. Holds the mutex for the caller's speak duration.
    fn ensure_engine(&self) -> Result<std::sync::MutexGuard<'_, Option<OfflineTts>>, SpeechError> {
        let mut guard = self.engine.lock().map_err(|_| {
            SpeechError::Engine("Text-to-speech engine lock was poisoned.".into())
        })?;

        if guard.is_none() {
            let paths = models::ensure_tts_models(&self.models_root)?;
            match create_tts(&paths) {
                Ok(tts) => {
                    *guard = Some(tts);
                }
                Err(error) => {
                    *guard = None;
                    return Err(error);
                }
            }
        }

        Ok(guard)
    }
}

impl TextToSpeech for SherpaTextToSpeech {
    fn available(&self) -> bool {
        default_output_available()
    }

    fn warm(&self) -> Result<(), SpeechError> {
        if !self.available() {
            return Err(SpeechError::Unavailable);
        }
        let _guard = self.ensure_engine()?;
        Ok(())
    }

    fn speak(&self, text: &str, cancel: &Arc<AtomicBool>) -> Result<(), SpeechError> {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }

        let guard = self.ensure_engine()?;
        let tts = guard
            .as_ref()
            .expect("ensure_engine leaves the engine loaded");

        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }

        let sample_rate = tts.sample_rate();
        if sample_rate <= 0 {
            return Err(SpeechError::Engine(
                "Text-to-speech model reported an invalid sample rate.".into(),
            ));
        }

        let player = audio::StreamingMonoPlayer::start(sample_rate as u32)?;
        let feeder = player.feeder();
        let cancel_for_cb = Arc::clone(cancel);

        let gen_config = GenerationConfig {
            sid: KOKORO_DEFAULT_SID,
            speed: 1.0,
            ..Default::default()
        };

        // Progressive playback: callback pushes incremental chunks while cpal drains them.
        let generated = tts.generate_with_config(
            text,
            &gen_config,
            Some(move |samples: &[f32], _progress: f32| {
                if cancel_for_cb.load(Ordering::SeqCst) {
                    return false;
                }
                feeder.push(samples);
                true
            }),
        );

        if cancel.load(Ordering::SeqCst) {
            player.abort();
            return Ok(());
        }

        if generated.is_none() {
            player.abort();
            return Err(SpeechError::Engine(
                "Text-to-speech generation failed.".into(),
            ));
        }

        player.finish(cancel)?;
        Ok(())
    }
}

fn create_tts(paths: &TtsModelPaths) -> Result<OfflineTts, SpeechError> {
    let config = OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            kokoro: OfflineTtsKokoroModelConfig {
                model: Some(path_string(&paths.model)),
                voices: Some(path_string(&paths.voices)),
                tokens: Some(path_string(&paths.tokens)),
                data_dir: Some(path_string(&paths.data_dir)),
                dict_dir: Some(path_string(&paths.dict_dir)),
                lexicon: Some(paths.lexicon_arg()),
                length_scale: 1.0,
                ..Default::default()
            },
            num_threads: 2,
            debug: false,
            ..Default::default()
        },
        ..Default::default()
    };

    OfflineTts::create(&config)
        .ok_or_else(|| SpeechError::Engine("Failed to load text-to-speech model.".into()))
}

fn path_string(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}
