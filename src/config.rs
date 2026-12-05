//! Generated per-project configuration (from `installer.toml`, via build.rs).

use crate::{InstallerConfig, Scope};

include!(concat!(env!("OUT_DIR"), "/config.rs"));

pub static PAYLOAD_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));

/// The active source resolved once at startup: an appended packager
/// bundle (v0.2.0) when the running exe carries a valid one, otherwise
/// the build-time embedded config/payload (template mode).
pub struct ActiveSource {
    pub cfg: InstallerConfig,
    pub payload: Vec<u8>,
    pub license: String,
    pub appended: bool,
}

pub fn active() -> &'static ActiveSource {
    static ACTIVE: std::sync::OnceLock<ActiveSource> = std::sync::OnceLock::new();
    ACTIVE.get_or_init(|| {
        if let Ok(exe) = std::env::current_exe() {
            if let Ok(bytes) = std::fs::read(&exe) {
                if let Some((cfg, payload, license)) = crate::bundle::source_from_bytes(&bytes) {
                    return ActiveSource {
                        cfg,
                        payload,
                        license: license.unwrap_or_else(|| LICENSE_TEXT.to_string()),
                        appended: true,
                    };
                }
            }
        }
        ActiveSource {
            cfg: installer_config(),
            payload: PAYLOAD_BLOB.to_vec(),
            license: LICENSE_TEXT.to_string(),
            appended: false,
        }
    })
}

pub fn installer_config() -> InstallerConfig {
    let file_associations: Vec<crate::FileAssociation> = FILE_ASSOCIATIONS
        .iter()
        .filter_map(|(ext, prog_id, desc, target, icon, args)| {
            crate::FileAssociation::resolve(
                PROGRAM_NAME,
                EXE_NAME,
                &crate::FileAssociationRaw {
                    extension: ext.to_string(),
                    prog_id: prog_id.to_string(),
                    description: desc.to_string(),
                    target: target.to_string(),
                    icon: icon.to_string(),
                    command_args: args.to_string(),
                },
            )
            .ok()
        })
        .collect();
    let context_verbs: Vec<crate::ContextVerb> = CONTEXT_VERBS
        .iter()
        .filter_map(|(ext, name, label, target, icon, args, is_default)| {
            let extension = crate::normalize_extension(ext).ok()?;
            let assoc = file_associations
                .iter()
                .find(|a| a.extension == extension)?;
            crate::ContextVerb::resolve(
                PROGRAM_NAME,
                assoc,
                &crate::ContextVerbRaw {
                    extension: ext.to_string(),
                    name: name.to_string(),
                    label: label.to_string(),
                    target: target.to_string(),
                    icon: icon.to_string(),
                    command_args: args.to_string(),
                    is_default: *is_default,
                },
            )
            .ok()
        })
        .collect();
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
        built_by: BUILT_BY.to_string(),
        window_title: WINDOW_TITLE.to_string(),
        icon_file: ICON_FILE.to_string(),
        install_dir_name: INSTALL_DIR_NAME.to_string(),
        default_desktop: DEFAULT_DESKTOP,
        default_start_menu: DEFAULT_START_MENU,
        default_associate: DEFAULT_ASSOCIATE,
        default_autostart: DEFAULT_AUTOSTART,
        default_tray: DEFAULT_TRAY,
        default_minimized: DEFAULT_MINIMIZED,
        min_windows_build: MIN_WINDOWS_BUILD,
        success_message: SUCCESS_MESSAGE.to_string(),
        failure_message: FAILURE_MESSAGE.to_string(),
        compression: crate::Compression::parse(COMPRESSION).unwrap_or(crate::Compression::Store),
        extra_shortcuts: EXTRA_SHORTCUTS
            .iter()
            .map(|(exe, name, desktop, start_menu)| crate::ExtraShortcut {
                exe: exe.to_string(),
                name: name.to_string(),
                desktop: *desktop,
                start_menu: *start_menu,
            })
            .collect(),
        file_associations,
        context_verbs,
        // v0.9.0 keys (languages, `key.<lang>`, [[post_install]]) are
        // pack-mode only; template builds keep the defaults.
        ..InstallerConfig::default()
    }
}
