//! Speech model paths and first-use download.
//!
//! Swap STT/TTS artifacts by changing the constants in this module only.

use std::fs::{self, File};
use std::io::{copy, Write};
use std::path::{Path, PathBuf};

use super::error::SpeechError;

/// Join onto the app data dir to get the speech models root (`…/speech/models`).
pub fn models_root_from_app_data(app_data: &Path) -> PathBuf {
    app_data.join("speech").join("models")
}

const SILERO_VAD_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx";
const SILERO_VAD_NAME: &str = "silero_vad.onnx";
/// Observed release size ~644 KiB; reject truncations / HTML error pages.
const SILERO_VAD_MIN_BYTES: u64 = 500_000;

const MOONSHINE_ARCHIVE_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2";
const MOONSHINE_DIR_NAME: &str = "sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27";
const MOONSHINE_ENCODER: &str = "encoder_model.ort";
const MOONSHINE_DECODER: &str = "decoder_model_merged.ort";
const MOONSHINE_TOKENS: &str = "tokens.txt";
/// Observed archive ~28.5 MiB.
const MOONSHINE_ARCHIVE_MIN_BYTES: u64 = 20_000_000;
const MOONSHINE_ENCODER_MIN_BYTES: u64 = 1_000_000;

const KOKORO_ARCHIVE_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-int8-multi-lang-v1_1.tar.bz2";
const KOKORO_DIR_NAME: &str = "kokoro-int8-multi-lang-v1_1";
const KOKORO_MODEL: &str = "model.int8.onnx";
const KOKORO_VOICES: &str = "voices.bin";
const KOKORO_TOKENS: &str = "tokens.txt";
const KOKORO_DATA_DIR: &str = "espeak-ng-data";
const KOKORO_DICT_DIR: &str = "dict";
const KOKORO_LEXICON_US: &str = "lexicon-us-en.txt";
const KOKORO_LEXICON_ZH: &str = "lexicon-zh.txt";
/// Observed archive ~140 MiB.
const KOKORO_ARCHIVE_MIN_BYTES: u64 = 100_000_000;
const KOKORO_MODEL_MIN_BYTES: u64 = 50_000_000;

/// Default Kokoro speaker id (first voice in the multi-lang pack).
pub const KOKORO_DEFAULT_SID: i32 = 0;

/// Resolved paths for the default local STT stack (Silero VAD + Moonshine tiny EN).
#[derive(Debug, Clone)]
pub struct SttModelPaths {
    pub silero_vad: PathBuf,
    pub moonshine_encoder: PathBuf,
    pub moonshine_decoder: PathBuf,
    pub moonshine_tokens: PathBuf,
}

impl SttModelPaths {
    pub fn from_root(models_root: &Path) -> Self {
        let moonshine_dir = models_root.join(MOONSHINE_DIR_NAME);
        Self {
            silero_vad: models_root.join(SILERO_VAD_NAME),
            moonshine_encoder: moonshine_dir.join(MOONSHINE_ENCODER),
            moonshine_decoder: moonshine_dir.join(MOONSHINE_DECODER),
            moonshine_tokens: moonshine_dir.join(MOONSHINE_TOKENS),
        }
    }

    pub fn ready(&self) -> bool {
        file_at_least(&self.silero_vad, SILERO_VAD_MIN_BYTES)
            && file_at_least(&self.moonshine_encoder, MOONSHINE_ENCODER_MIN_BYTES)
            && self.moonshine_decoder.is_file()
            && self.moonshine_tokens.is_file()
    }
}

/// Resolved paths for the default local TTS stack (Kokoro int8 multi-lang).
#[derive(Debug, Clone)]
pub struct TtsModelPaths {
    pub model: PathBuf,
    pub voices: PathBuf,
    pub tokens: PathBuf,
    pub data_dir: PathBuf,
    pub dict_dir: PathBuf,
    pub lexicon_us: PathBuf,
    pub lexicon_zh: PathBuf,
}

impl TtsModelPaths {
    pub fn from_root(models_root: &Path) -> Self {
        let kokoro_dir = models_root.join(KOKORO_DIR_NAME);
        Self {
            model: kokoro_dir.join(KOKORO_MODEL),
            voices: kokoro_dir.join(KOKORO_VOICES),
            tokens: kokoro_dir.join(KOKORO_TOKENS),
            data_dir: kokoro_dir.join(KOKORO_DATA_DIR),
            dict_dir: kokoro_dir.join(KOKORO_DICT_DIR),
            lexicon_us: kokoro_dir.join(KOKORO_LEXICON_US),
            lexicon_zh: kokoro_dir.join(KOKORO_LEXICON_ZH),
        }
    }

    pub fn ready(&self) -> bool {
        file_at_least(&self.model, KOKORO_MODEL_MIN_BYTES)
            && self.voices.is_file()
            && self.tokens.is_file()
            && self.data_dir.is_dir()
            && self.dict_dir.is_dir()
            && self.lexicon_us.is_file()
            && self.lexicon_zh.is_file()
    }

    /// Comma-separated lexicon paths for sherpa Kokoro config.
    pub fn lexicon_arg(&self) -> String {
        format!(
            "{},{}",
            self.lexicon_us.to_string_lossy(),
            self.lexicon_zh.to_string_lossy()
        )
    }
}

/// Ensure STT model files exist under `models_root`, downloading archives on first use.
pub fn ensure_stt_models(models_root: &Path) -> Result<SttModelPaths, SpeechError> {
    fs::create_dir_all(models_root).map_err(|error| {
        SpeechError::Engine(format!("Failed to create speech models directory: {error}"))
    })?;

    let paths = SttModelPaths::from_root(models_root);
    if paths.ready() {
        return Ok(paths);
    }

    ensure_downloaded_file(SILERO_VAD_URL, &paths.silero_vad, SILERO_VAD_MIN_BYTES, "STT VAD")?;

    if !(file_at_least(&paths.moonshine_encoder, MOONSHINE_ENCODER_MIN_BYTES)
        && paths.moonshine_decoder.is_file()
        && paths.moonshine_tokens.is_file())
    {
        let archive_path = models_root.join(format!("{MOONSHINE_DIR_NAME}.tar.bz2"));
        let moonshine_dir = models_root.join(MOONSHINE_DIR_NAME);
        ensure_archive(
            MOONSHINE_ARCHIVE_URL,
            &archive_path,
            models_root,
            Some(&moonshine_dir),
            MOONSHINE_ARCHIVE_MIN_BYTES,
            "STT (Moonshine)",
        )?;
    }

    if !paths.ready() {
        return Err(SpeechError::ModelMissing);
    }
    Ok(paths)
}

/// Ensure TTS model files exist under `models_root`, downloading archives on first use.
pub fn ensure_tts_models(models_root: &Path) -> Result<TtsModelPaths, SpeechError> {
    fs::create_dir_all(models_root).map_err(|error| {
        SpeechError::Engine(format!("Failed to create speech models directory: {error}"))
    })?;

    let paths = TtsModelPaths::from_root(models_root);
    if paths.ready() {
        return Ok(paths);
    }

    let archive_path = models_root.join(format!("{KOKORO_DIR_NAME}.tar.bz2"));
    let kokoro_dir = models_root.join(KOKORO_DIR_NAME);
    ensure_archive(
        KOKORO_ARCHIVE_URL,
        &archive_path,
        models_root,
        Some(&kokoro_dir),
        KOKORO_ARCHIVE_MIN_BYTES,
        "TTS (Kokoro)",
    )?;

    if !paths.ready() {
        return Err(SpeechError::ModelMissing);
    }
    Ok(paths)
}

fn ensure_downloaded_file(
    url: &str,
    dest: &Path,
    min_bytes: u64,
    label: &str,
) -> Result<(), SpeechError> {
    if file_at_least(dest, min_bytes) {
        return Ok(());
    }
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    download_file(url, dest, min_bytes, label)
}

fn ensure_archive(
    url: &str,
    archive_path: &Path,
    extract_root: &Path,
    extract_dir: Option<&Path>,
    min_bytes: u64,
    label: &str,
) -> Result<(), SpeechError> {
    if !file_at_least(archive_path, min_bytes) {
        if archive_path.exists() {
            let _ = fs::remove_file(archive_path);
        }
        download_file(url, archive_path, min_bytes, label)?;
    }

    if let Some(dir) = extract_dir
        && dir.exists()
    {
        // Incomplete prior extract — clear and unpack again.
        let _ = fs::remove_dir_all(dir);
    }

    extract_tar_bz2(archive_path, extract_root, label)?;
    let _ = fs::remove_file(archive_path);
    Ok(())
}

fn download_file(
    url: &str,
    dest: &Path,
    min_bytes: u64,
    label: &str,
) -> Result<(), SpeechError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            SpeechError::Engine(format!("Failed to create model directory ({label}): {error}"))
        })?;
    }

    let partial = partial_path(dest);
    let _ = fs::remove_file(&partial);

    let result = (|| -> Result<(), SpeechError> {
        let response = reqwest::blocking::get(url).map_err(|error| {
            SpeechError::Engine(format!(
                "Failed to download {label} speech model (network): {error}"
            ))
        })?;
        if !response.status().is_success() {
            return Err(SpeechError::Engine(format!(
                "Failed to download {label} speech model (HTTP {}).",
                response.status()
            )));
        }

        if let Some(length) = response.content_length()
            && length < min_bytes
        {
            return Err(SpeechError::Engine(format!(
                "Downloaded {label} speech model is too small ({length} bytes; expected at least {min_bytes})."
            )));
        }

        let mut file = File::create(&partial).map_err(|error| {
            SpeechError::Engine(format!("Failed to write {label} speech model: {error}"))
        })?;
        let mut response = response;
        let written = copy(&mut response, &mut file).map_err(|error| {
            SpeechError::Engine(format!("Failed to write {label} speech model: {error}"))
        })?;
        file.flush().map_err(|error| {
            SpeechError::Engine(format!("Failed to flush {label} speech model: {error}"))
        })?;

        if written < min_bytes {
            return Err(SpeechError::Engine(format!(
                "Downloaded {label} speech model is too small ({written} bytes; expected at least {min_bytes})."
            )));
        }

        fs::rename(&partial, dest).map_err(|error| {
            SpeechError::Engine(format!(
                "Failed to finalize {label} speech model download: {error}"
            ))
        })?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&partial);
        let _ = fs::remove_file(dest);
    }
    result
}

fn extract_tar_bz2(archive: &Path, dest_dir: &Path, label: &str) -> Result<(), SpeechError> {
    let file = File::open(archive).map_err(|error| {
        SpeechError::Engine(format!("Failed to open {label} speech model archive: {error}"))
    })?;
    let decoder = bzip2::read::BzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    archive.unpack(dest_dir).map_err(|error| {
        SpeechError::Engine(format!(
            "Failed to extract {label} speech model archive: {error}"
        ))
    })?;
    Ok(())
}

fn partial_path(dest: &Path) -> PathBuf {
    let mut name = dest
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "model".into());
    name.push(".partial");
    dest.with_file_name(name)
}

fn file_at_least(path: &Path, min_bytes: u64) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.len() >= min_bytes)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stt_paths_ready_requires_sized_files() {
        let dir = tempfile_dir("stt");
        let paths = SttModelPaths::from_root(&dir);
        assert!(!paths.ready());

        write_bytes(&paths.silero_vad, SILERO_VAD_MIN_BYTES);
        write_bytes(&paths.moonshine_encoder, MOONSHINE_ENCODER_MIN_BYTES);
        touch(&paths.moonshine_decoder);
        assert!(!paths.ready());
        touch(&paths.moonshine_tokens);
        assert!(paths.ready());
    }

    #[test]
    fn stt_paths_reject_undersized_vad() {
        let dir = tempfile_dir("stt-small");
        let paths = SttModelPaths::from_root(&dir);
        write_bytes(&paths.silero_vad, 100);
        write_bytes(&paths.moonshine_encoder, MOONSHINE_ENCODER_MIN_BYTES);
        touch(&paths.moonshine_decoder);
        touch(&paths.moonshine_tokens);
        assert!(!paths.ready());
    }

    #[test]
    fn tts_paths_ready_requires_files_and_dirs() {
        let dir = tempfile_dir("tts");
        let paths = TtsModelPaths::from_root(&dir);
        assert!(!paths.ready());

        write_bytes(&paths.model, KOKORO_MODEL_MIN_BYTES);
        touch(&paths.voices);
        touch(&paths.tokens);
        touch(&paths.lexicon_us);
        touch(&paths.lexicon_zh);
        assert!(!paths.ready());
        fs::create_dir_all(&paths.data_dir).expect("data_dir");
        fs::create_dir_all(&paths.dict_dir).expect("dict_dir");
        assert!(paths.ready());
    }

    #[test]
    fn partial_path_appends_suffix() {
        let path = PathBuf::from("models").join("silero_vad.onnx");
        assert_eq!(
            partial_path(&path).file_name().and_then(|n| n.to_str()),
            Some("silero_vad.onnx.partial")
        );
    }

    #[test]
    fn download_rejects_content_shorter_than_minimum() {
        // Local tiny file simulating a truncated download destination check.
        let dir = tempfile_dir("dl");
        let dest = dir.join("tiny.bin");
        write_bytes(&dest, 10);
        assert!(!file_at_least(&dest, 100));
        assert!(file_at_least(&dest, 10));
    }

    fn tempfile_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pilot-speech-models-test-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn touch(path: &Path) {
        write_bytes(path, 1);
    }

    fn write_bytes(path: &Path, len: u64) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        let mut file = File::create(path).expect("create");
        let chunk = vec![b'x'; len.min(4096) as usize];
        let mut remaining = len;
        while remaining > 0 {
            let n = remaining.min(chunk.len() as u64) as usize;
            file.write_all(&chunk[..n]).expect("write");
            remaining -= n as u64;
        }
    }
}
