//! Generated per-project configuration (from `installer.toml`, via build.rs).

use crate::{InstallerConfig, Scope};

include!(concat!(env!("OUT_DIR"), "/config.rs"));

pub static PAYLOAD_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));

pub fn installer_config() -> InstallerConfig {
    InstallerConfig {
        program_name: PROGRAM_NAME.to_string(),
        version: VERSION.to_string(),
        tagline: TAGLINE.to_string(),
        exe_name: EXE_NAME.to_string(),
        publisher: PUBLISHER.to_string(),
        license_file: "license.txt".to_string(),
        default_scope: Scope::parse(DEFAULT_SCOPE).unwrap_or(Scope::User),
        show_autostart: SHOW_AUTOSTART,
        show_tray: SHOW_TRAY,
        show_minimized: SHOW_MINIMIZED,
    }
}
