pub mod chat;
pub mod conversation;
pub mod memory;
pub mod permissions;
pub mod speech;
pub mod tasks;
pub mod tools;

pub use chat::{chat_cancel, chat_get_model, chat_send};
pub use conversation::{conversation_clear, conversation_get, conversation_replace};
pub use memory::{memory_create, memory_delete, memory_list, memory_search, memory_update};
pub use permissions::{
    permissions_evaluate, permissions_grant_directory, permissions_list_grants,
    permissions_respond, permissions_revoke_grant,
};
pub use speech::{
    speech_available, speech_listen_available, speech_listen_start, speech_listen_stop,
    speech_speak, speech_stop, speech_warm,
};
pub use tasks::{
    tasks_cancel, tasks_clear_finished, tasks_delete, tasks_delete_all, tasks_get, tasks_list,
    tasks_pause, tasks_respond, tasks_resume,
};
pub use tools::{tools_invoke, tools_list_definitions};
