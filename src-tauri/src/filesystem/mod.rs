//! Trusted filesystem operations scoped by the permission manager.

mod error;
mod service;
mod types;

pub use error::FilesystemError;
pub use service::{
    create_text_file, delete_path, list_directory, open_path, read_text_file, rename_path,
    search_files, write_text_file,
};
pub use types::{
    DeletePathResult, DirEntryInfo, DirectoryListing, EntryKind, FileSearchResult, OpenPathResult,
    RenamePathResult, SearchMatch, TextFileContents, TextFileWriteAction, TextFileWriteResult,
};
