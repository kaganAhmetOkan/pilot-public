//! Shared microphone capture and speaker playback via cpal (WASAPI on Windows).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use sherpa_onnx::LinearResampler;

use super::error::SpeechError;

/// ~80 ms of output audio before the stream starts consuming (reduces underrun crackle).
const STREAM_PREBUFFER_MS: u32 = 80;

/// Blocking mic session that delivers mono f32 frames at the device sample rate.
pub struct MicCapture {
    _stream: Stream,
    rx: mpsc::Receiver<Vec<f32>>,
    pub sample_rate: u32,
}

impl MicCapture {
    /// Open the default input device and start capturing.
    pub fn start() -> Result<Self, SpeechError> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or(SpeechError::MicDenied)?;

        let supported = device
            .default_input_config()
            .map_err(|error| map_cpal_error(error.to_string()))?;

        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.clone().into();
        let sample_rate = config.sample_rate.0;
        let channels = config.channels as usize;

        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        let err_tx = tx.clone();
        let err_fn = move |error: cpal::StreamError| {
            let _ = err_tx.send(Vec::new());
            eprintln!("speech mic stream error: {error}");
        };

        let stream = match sample_format {
            SampleFormat::F32 => build_input_stream::<f32, _>(
                &device,
                &config,
                channels,
                tx,
                err_fn,
                |s| *s,
            )?,
            SampleFormat::I16 => build_input_stream::<i16, _>(
                &device,
                &config,
                channels,
                tx,
                err_fn,
                |s| f32::from(*s) / f32::from(i16::MAX),
            )?,
            SampleFormat::U16 => build_input_stream::<u16, _>(
                &device,
                &config,
                channels,
                tx,
                err_fn,
                |s| (f32::from(*s) - 32768.0) / 32768.0,
            )?,
            other => {
                return Err(SpeechError::Engine(format!(
                    "Unsupported microphone sample format: {other:?}"
                )));
            }
        };

        stream
            .play()
            .map_err(|error| map_cpal_error(error.to_string()))?;

        Ok(Self {
            _stream: stream,
            rx,
            sample_rate,
        })
    }

    /// Receive the next mono chunk, or `None` if the stream closed / timed out briefly.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Vec<f32>> {
        match self.rx.recv_timeout(timeout) {
            Ok(samples) if !samples.is_empty() => Some(samples),
            Ok(_) => Some(Vec::new()),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
        }
    }

    /// True when a default input device appears enumerable (not a permission proof).
    pub fn default_input_available() -> bool {
        cpal::default_host().default_input_device().is_some()
    }
}

/// Feeder half of progressive mono playback: push TTS chunks (optionally resampled).
#[derive(Clone)]
pub struct StreamFeeder {
    queue: Arc<Mutex<VecDeque<f32>>>,
    resampler: Arc<Mutex<Option<LinearResampler>>>,
}

impl StreamFeeder {
    /// Append an incremental mono chunk at the TTS sample rate.
    pub fn push(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }

        let resampled = {
            let mut guard = match self.resampler.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            if let Some(resampler) = guard.as_mut() {
                resampler.resample(samples, false)
            } else {
                samples.to_vec()
            }
        };

        if resampled.is_empty() {
            return;
        }

        if let Ok(mut queue) = self.queue.lock() {
            queue.extend(resampled);
        }
    }

    /// Flush any resampler tail after synthesis ends.
    pub fn flush(&self) {
        let flushed = {
            let mut guard = match self.resampler.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            if let Some(resampler) = guard.as_mut() {
                resampler.resample(&[], true)
            } else {
                Vec::new()
            }
        };
        if flushed.is_empty() {
            return;
        }
        if let Ok(mut queue) = self.queue.lock() {
            queue.extend(flushed);
        }
    }
}

/// Progressive mono playback: consume a shared queue while synthesis is still running.
pub struct StreamingMonoPlayer {
    feeder: StreamFeeder,
    synth_done: Arc<AtomicBool>,
    drain_done: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    _stream: Stream,
}

impl StreamingMonoPlayer {
    /// Open the default output device and start a stream that waits for fed samples.
    pub fn start(input_sample_rate: u32) -> Result<Self, SpeechError> {
        if input_sample_rate == 0 {
            return Err(SpeechError::Engine(
                "Invalid text-to-speech sample rate.".into(),
            ));
        }

        let host = cpal::default_host();
        let device = host.default_output_device().ok_or_else(|| {
            SpeechError::Engine("No default audio output device was found.".to_string())
        })?;

        let supported = device
            .default_output_config()
            .map_err(|error| map_cpal_error(error.to_string()))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.clone().into();
        let out_rate = config.sample_rate.0;
        let channels = config.channels as usize;
        let prebuffer = ((out_rate as u64 * u64::from(STREAM_PREBUFFER_MS)) / 1000) as usize;

        let resampler = if out_rate == input_sample_rate {
            None
        } else {
            Some(
                LinearResampler::create(input_sample_rate as i32, out_rate as i32).ok_or_else(
                    || SpeechError::Engine("Failed to create playback resampler.".to_string()),
                )?,
            )
        };

        let queue = Arc::new(Mutex::new(VecDeque::<f32>::new()));
        let synth_done = Arc::new(AtomicBool::new(false));
        let drain_done = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicBool::new(false));

        let feeder = StreamFeeder {
            queue: Arc::clone(&queue),
            resampler: Arc::new(Mutex::new(resampler)),
        };

        let err_fn = |error: cpal::StreamError| {
            eprintln!("speech streaming playback error: {error}");
        };

        let stream = match sample_format {
            SampleFormat::F32 => build_streaming_output_stream::<f32, _>(
                &device,
                &config,
                channels,
                Arc::clone(&queue),
                Arc::clone(&synth_done),
                Arc::clone(&drain_done),
                Arc::clone(&stop),
                Arc::clone(&started),
                prebuffer,
                err_fn,
                |s| s,
            )?,
            SampleFormat::I16 => build_streaming_output_stream::<i16, _>(
                &device,
                &config,
                channels,
                Arc::clone(&queue),
                Arc::clone(&synth_done),
                Arc::clone(&drain_done),
                Arc::clone(&stop),
                Arc::clone(&started),
                prebuffer,
                err_fn,
                |s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16,
            )?,
            SampleFormat::U16 => build_streaming_output_stream::<u16, _>(
                &device,
                &config,
                channels,
                Arc::clone(&queue),
                Arc::clone(&synth_done),
                Arc::clone(&drain_done),
                Arc::clone(&stop),
                Arc::clone(&started),
                prebuffer,
                err_fn,
                |s| ((s.clamp(-1.0, 1.0) * 32767.0) + 32768.0) as u16,
            )?,
            other => {
                return Err(SpeechError::Engine(format!(
                    "Unsupported speaker sample format: {other:?}"
                )));
            }
        };

        stream
            .play()
            .map_err(|error| map_cpal_error(error.to_string()))?;

        Ok(Self {
            feeder,
            synth_done,
            drain_done,
            stop,
            _stream: stream,
        })
    }

    pub fn feeder(&self) -> StreamFeeder {
        self.feeder.clone()
    }

    /// Mark synthesis finished, flush resampler tail, and wait until the queue drains (or cancel).
    pub fn finish(self, cancel: &AtomicBool) -> Result<(), SpeechError> {
        self.feeder.flush();
        self.synth_done.store(true, Ordering::SeqCst);

        while !self.drain_done.load(Ordering::SeqCst) {
            if cancel.load(Ordering::SeqCst) {
                self.stop.store(true, Ordering::SeqCst);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        Ok(())
    }

    /// Abort playback immediately (e.g. cancel during synthesis).
    pub fn abort(self) {
        self.stop.store(true, Ordering::SeqCst);
        self.synth_done.store(true, Ordering::SeqCst);
    }
}

/// Play a complete mono f32 buffer (non-streaming). Kept as a simple fallback helper.
/// Returns early (Ok) when `cancel` is set.
#[allow(dead_code)]
pub fn play_mono_f32(
    samples: &[f32],
    sample_rate: u32,
    cancel: &AtomicBool,
) -> Result<(), SpeechError> {
    if samples.is_empty() || cancel.load(Ordering::SeqCst) {
        return Ok(());
    }

    let host = cpal::default_host();
    let device = host.default_output_device().ok_or_else(|| {
        SpeechError::Engine("No default audio output device was found.".to_string())
    })?;

    let supported = device
        .default_output_config()
        .map_err(|error| map_cpal_error(error.to_string()))?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.clone().into();
    let out_rate = config.sample_rate.0;
    let channels = config.channels as usize;

    let playback_samples: Vec<f32> = if out_rate == sample_rate {
        samples.to_vec()
    } else {
        let resampler = LinearResampler::create(sample_rate as i32, out_rate as i32).ok_or_else(
            || SpeechError::Engine("Failed to create playback resampler.".to_string()),
        )?;
        let mut resampled = resampler.resample(samples, false);
        let flushed = resampler.resample(&[], true);
        resampled.extend_from_slice(&flushed);
        resampled
    };

    if playback_samples.is_empty() || cancel.load(Ordering::SeqCst) {
        return Ok(());
    }

    let cursor = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let samples_arc = Arc::new(playback_samples);
    let cancel_flag = Arc::new(AtomicBool::new(false));

    let err_fn = |error: cpal::StreamError| {
        eprintln!("speech playback stream error: {error}");
    };

    let stream = match sample_format {
        SampleFormat::F32 => build_output_stream::<f32, _>(
            &device,
            &config,
            channels,
            Arc::clone(&samples_arc),
            Arc::clone(&cursor),
            Arc::clone(&done),
            Arc::clone(&cancel_flag),
            err_fn,
            |s| s,
        )?,
        SampleFormat::I16 => build_output_stream::<i16, _>(
            &device,
            &config,
            channels,
            Arc::clone(&samples_arc),
            Arc::clone(&cursor),
            Arc::clone(&done),
            Arc::clone(&cancel_flag),
            err_fn,
            |s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16,
        )?,
        SampleFormat::U16 => build_output_stream::<u16, _>(
            &device,
            &config,
            channels,
            Arc::clone(&samples_arc),
            Arc::clone(&cursor),
            Arc::clone(&done),
            Arc::clone(&cancel_flag),
            err_fn,
            |s| ((s.clamp(-1.0, 1.0) * 32767.0) + 32768.0) as u16,
        )?,
        other => {
            return Err(SpeechError::Engine(format!(
                "Unsupported speaker sample format: {other:?}"
            )));
        }
    };

    stream
        .play()
        .map_err(|error| map_cpal_error(error.to_string()))?;

    while !done.load(Ordering::SeqCst) {
        if cancel.load(Ordering::SeqCst) {
            cancel_flag.store(true, Ordering::SeqCst);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    // Keep stream alive until loop exits.
    drop(stream);
    Ok(())
}

/// True when a default output device appears enumerable.
pub fn default_output_available() -> bool {
    cpal::default_host().default_output_device().is_some()
}

fn build_input_stream<T, F>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    tx: mpsc::Sender<Vec<f32>>,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
    sample_to_f32: F,
) -> Result<Stream, SpeechError>
where
    T: cpal::SizedSample + Send + 'static,
    F: Fn(&T) -> f32 + Send + 'static,
{
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                if data.is_empty() {
                    return;
                }
                let mono: Vec<f32> = data
                    .chunks(channels)
                    .map(|frame| {
                        let sum: f32 = frame.iter().map(&sample_to_f32).sum();
                        sum / channels.max(1) as f32
                    })
                    .collect();
                let _ = tx.send(mono);
            },
            err_fn,
            None,
        )
        .map_err(|error| map_cpal_error(error.to_string()))
}

fn build_output_stream<T, F>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    samples: Arc<Vec<f32>>,
    cursor: Arc<AtomicUsize>,
    done: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
    to_sample: F,
) -> Result<Stream, SpeechError>
where
    T: cpal::SizedSample + Send + 'static,
    F: Fn(f32) -> T + Send + 'static,
{
    let silence = to_sample(0.0);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                if cancel.load(Ordering::SeqCst) {
                    for frame in data.chunks_mut(channels) {
                        for sample in frame {
                            *sample = silence;
                        }
                    }
                    done.store(true, Ordering::SeqCst);
                    return;
                }

                let mut index = cursor.load(Ordering::SeqCst);
                for frame in data.chunks_mut(channels) {
                    let value = if index < samples.len() {
                        let s = samples[index];
                        index += 1;
                        to_sample(s)
                    } else {
                        silence
                    };
                    for sample in frame.iter_mut() {
                        *sample = value;
                    }
                }
                cursor.store(index, Ordering::SeqCst);
                if index >= samples.len() {
                    done.store(true, Ordering::SeqCst);
                }
            },
            err_fn,
            None,
        )
        .map_err(|error| map_cpal_error(error.to_string()))
}

fn build_streaming_output_stream<T, F>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    queue: Arc<Mutex<VecDeque<f32>>>,
    synth_done: Arc<AtomicBool>,
    drain_done: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
    prebuffer: usize,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
    to_sample: F,
) -> Result<Stream, SpeechError>
where
    T: cpal::SizedSample + Send + 'static,
    F: Fn(f32) -> T + Send + 'static,
{
    let silence = to_sample(0.0);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                if stop.load(Ordering::SeqCst) {
                    for frame in data.chunks_mut(channels) {
                        for sample in frame {
                            *sample = silence;
                        }
                    }
                    drain_done.store(true, Ordering::SeqCst);
                    return;
                }

                let Ok(mut queue) = queue.lock() else {
                    for frame in data.chunks_mut(channels) {
                        for sample in frame {
                            *sample = silence;
                        }
                    }
                    return;
                };

                if !started.load(Ordering::SeqCst) {
                    if queue.len() >= prebuffer.max(1) || synth_done.load(Ordering::SeqCst) {
                        started.store(true, Ordering::SeqCst);
                    } else {
                        for frame in data.chunks_mut(channels) {
                            for sample in frame {
                                *sample = silence;
                            }
                        }
                        return;
                    }
                }

                for frame in data.chunks_mut(channels) {
                    let value = if let Some(s) = queue.pop_front() {
                        to_sample(s)
                    } else {
                        silence
                    };
                    for sample in frame.iter_mut() {
                        *sample = value;
                    }
                }

                if synth_done.load(Ordering::SeqCst) && queue.is_empty() {
                    drain_done.store(true, Ordering::SeqCst);
                }
            },
            err_fn,
            None,
        )
        .map_err(|error| map_cpal_error(error.to_string()))
}

fn map_cpal_error(message: String) -> SpeechError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("denied")
        || lower.contains("access")
        || lower.contains("permission")
        || lower.contains("auth")
        || lower.contains("device")
    {
        SpeechError::MicDenied
    } else {
        SpeechError::Engine(message)
    }
}
