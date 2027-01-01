#![cfg(windows)]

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
    disk_free_bytes, has_running_processes, install, payload_uncompressed_size, uninstall,
    validate_install_dir,
};
pub use manifest::schedule_self_delete;
pub use path_env::{add_path_entry, remove_path_entry};
pub use types::{
    APP_NAME, CODE_EXTENSIONS, Manifest, Options, PROG_ID, Progress, System, UninstallOptions,
    default_install_dir,
};
