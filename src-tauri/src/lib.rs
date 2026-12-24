mod assistant;
pub(crate) mod commands;
pub mod contracts;
mod filesystem;
mod inference;
mod permissions;
mod speech;
mod storage;
mod tools;

use assistant::AssistantState;
use commands::{
    chat_cancel, chat_get_model, chat_send, conversation_clear, conversation_get,
    conversation_replace, memory_create, memory_delete, memory_list, memory_search, memory_update,
    permissions_evaluate, permissions_grant_directory, permissions_list_grants,
    permissions_respond, permissions_revoke_grant, speech_available, speech_listen_available,
    speech_listen_start, speech_listen_stop, speech_speak, speech_stop, speech_warm, tasks_cancel,
    tasks_clear_finished, tasks_delete, tasks_delete_all, tasks_get, tasks_list, tasks_pause,
    tasks_respond, tasks_resume, tools_invoke, tools_list_definitions,
};
use permissions::{PermissionManager, PermissionState};
use speech::SpeechState;
use storage::{StorageState, Store};
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Load repo-root `.env` when present (dev convenience). Existing process
    // env vars win; a missing file is ignored.
    let _ = dotenvy::dotenv();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AssistantState::default())
        .setup(|app| {
            let app_data = app
                .path()
                .app_data_dir()
                .map_err(|error| error.to_string())?;
            let models_root = speech::models_root_from_app_data(&app_data);
            app.manage(SpeechState::with_models_root(models_root));

            let mut store =
                Store::open_in_app_data(app.handle()).map_err(|error| error.user_message())?;
            let grants = store
                .list_directory_grants()
                .map_err(|error| error.user_message())?;
            store
                .interrupt_running_tasks()
                .map_err(|error| error.user_message())?;
            let mut manager = PermissionManager::new();
            manager.restore_grants(&grants);
            app.manage(PermissionState::new(manager));
            app.manage(StorageState::new(store));
            assistant::scheduler::start(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            chat_send,
            chat_cancel,
            chat_get_model,
            conversation_get,
            conversation_replace,
            conversation_clear,
            memory_list,
            memory_create,
            memory_update,
            memory_delete,
            memory_search,
            permissions_list_grants,
            permissions_grant_directory,
            permissions_revoke_grant,
            permissions_evaluate,
            permissions_respond,
            tasks_list,
            tasks_get,
            tasks_cancel,
            tasks_delete,
            tasks_clear_finished,
            tasks_delete_all,
            tasks_pause,
            tasks_respond,
            tasks_resume,
            tools_invoke,
            tools_list_definitions,
            speech_available,
            speech_listen_available,
            speech_listen_start,
            speech_listen_stop,
            speech_speak,
            speech_stop,
            speech_warm,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
