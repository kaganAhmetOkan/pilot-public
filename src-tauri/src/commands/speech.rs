use serde::Deserialize;
use tauri::{AppHandle, Manager, State};
use ts_rs::TS;

use crate::speech::{
    self, ListenCallbacks, SpeechError, SpeechListenStopRequest, SpeechPlaybackState, SpeechState,
    MAX_SPEAK_CHARS,
};

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "speech/")]
pub struct SpeechSpeakRequest {
    pub text: String,
}

#[tauri::command]
pub fn speech_available(speech: State<'_, SpeechState>) -> bool {
    speech.tts_available()
}

#[tauri::command]
pub fn speech_listen_available(speech: State<'_, SpeechState>) -> bool {
    speech.stt_available()
}

#[tauri::command]
pub fn speech_stop(app: AppHandle, speech: State<'_, SpeechState>) -> Result<(), String> {
    speech.stop_speak();
    speech::emit_state(&app, SpeechPlaybackState::Idle);
    Ok(())
}

/// Load and cache the TTS engine without playing. Does not change speech UI state.
#[tauri::command]
pub fn speech_warm(app: AppHandle, speech: State<'_, SpeechState>) -> Result<(), String> {
    if !speech.tts_available() {
        speech::emit_error(&app, &SpeechError::Unavailable);
        return Ok(());
    }

    let app_for_task = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(speech_state) = app_for_task.try_state::<SpeechState>() else {
            return;
        };

        if let Err(error) = speech_state.warm_blocking() {
            speech::emit_error(&app_for_task, &error);
        }
    });

    Ok(())
}

#[tauri::command]
pub fn speech_speak(
    app: AppHandle,
    speech: State<'_, SpeechState>,
    request: SpeechSpeakRequest,
) -> Result<(), String> {
    let trimmed = request.text.trim();
    if trimmed.is_empty() {
        return Err("text is required".to_string());
    }

    let text = if trimmed.chars().count() > MAX_SPEAK_CHARS {
        trimmed.chars().take(MAX_SPEAK_CHARS).collect::<String>()
    } else {
        trimmed.to_string()
    };

    let (generation, cancel) = match speech.begin_speak() {
        Ok(pair) => pair,
        Err(SpeechError::Unavailable) => {
            speech::emit_state(&app, SpeechPlaybackState::Unavailable);
            speech::emit_error(&app, &SpeechError::Unavailable);
            return Ok(());
        }
        Err(SpeechError::ModelMissing) => {
            speech::emit_state(&app, SpeechPlaybackState::Idle);
            speech::emit_error(&app, &SpeechError::ModelMissing);
            return Ok(());
        }
        Err(error) => {
            speech::emit_error(&app, &error);
            return Err(error.user_message());
        }
    };

    speech::emit_state(&app, SpeechPlaybackState::Speaking);

    let app_for_task = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(speech_state) = app_for_task.try_state::<SpeechState>() else {
            return;
        };

        let result = speech_state.speak_blocking(&text, &cancel);
        speech_state.clear_speak_if_current(generation);

        if !speech_state.is_speak_current(generation) {
            return;
        }

        match result {
            Ok(()) => {
                speech::emit_state(&app_for_task, SpeechPlaybackState::Idle);
            }
            Err(error) => {
                speech::emit_error(&app_for_task, &error);
                let state = if matches!(error, SpeechError::Unavailable) {
                    SpeechPlaybackState::Unavailable
                } else {
                    SpeechPlaybackState::Idle
                };
                speech::emit_state(&app_for_task, state);
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub fn speech_listen_start(app: AppHandle, speech: State<'_, SpeechState>) -> Result<(), String> {
    let (generation, cancel, commit) = match speech.begin_listen() {
        Ok(triple) => triple,
        Err(SpeechError::Unavailable) => {
            speech::emit_state(&app, SpeechPlaybackState::Unavailable);
            speech::emit_error(&app, &SpeechError::Unavailable);
            return Ok(());
        }
        Err(SpeechError::ModelMissing) => {
            speech::emit_state(&app, SpeechPlaybackState::Idle);
            speech::emit_error(&app, &SpeechError::ModelMissing);
            return Ok(());
        }
        Err(error) => {
            speech::emit_error(&app, &error);
            return Err(error.user_message());
        }
    };

    speech::emit_state(&app, SpeechPlaybackState::Listening);

    let app_for_task = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(speech_state) = app_for_task.try_state::<SpeechState>() else {
            return;
        };

        let app_for_partial = app_for_task.clone();
        let result = speech_state.listen_blocking(
            &cancel,
            &commit,
            ListenCallbacks {
                on_partial: &move |text| {
                    speech::emit_partial(&app_for_partial, text);
                },
            },
        );

        speech_state.clear_listen_if_current(generation);

        if !speech_state.is_listen_current(generation) {
            return;
        }

        match result {
            Ok(text) => {
                speech::emit_state(&app_for_task, SpeechPlaybackState::Processing);
                if commit.load(std::sync::atomic::Ordering::SeqCst) {
                    speech::emit_final(&app_for_task, text);
                }
                speech::emit_state(&app_for_task, SpeechPlaybackState::Idle);
            }
            Err(error) => {
                speech::emit_error(&app_for_task, &error);
                let state = if matches!(error, SpeechError::Unavailable) {
                    SpeechPlaybackState::Unavailable
                } else {
                    SpeechPlaybackState::Idle
                };
                speech::emit_state(&app_for_task, state);
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub fn speech_listen_stop(
    app: AppHandle,
    speech: State<'_, SpeechState>,
    request: SpeechListenStopRequest,
) -> Result<(), String> {
    speech.stop_listen(request.commit);
    // Worker emits final/idle; if nothing was listening, return to idle.
    if !request.commit {
        speech::emit_state(&app, SpeechPlaybackState::Idle);
    }
    Ok(())
}
