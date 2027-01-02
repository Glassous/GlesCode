#![cfg(windows)]

pub mod bcj;
pub mod engine;
pub mod manifest;
pub mod ownership;
pub mod path_env;
pub mod payload;
pub mod process;
pub mod registry;
pub mod shortcut;
pub mod types;

pub use engine::{
    disk_free_bytes, has_running_processes, install, install_from_source,
    payload_uncompressed_size, uninstall, validate_install_dir,
};
pub use manifest::schedule_self_delete;
pub use path_env::{add_path_entry, remove_path_entry};
pub use payload::{
    ArchiveEntry, ArchiveHeader, PackStats, PayloadSource, open_embedded_overlay,
    pack_directory_to_file, pack_entries_to_vec, payload_uncompressed_size_from_source,
    read_archive_header, write_overlay_trailer,
};
pub use types::{
    APP_NAME, CODE_EXTENSIONS, Manifest, Options, PROG_ID, Progress, System, UninstallOptions,
    default_install_dir,
};
