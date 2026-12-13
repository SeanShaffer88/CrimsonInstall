//! CrimsonInstall library: pure, host-testable logic.
//! Config parsing, payload archive pack/unpack (v1 store + v2 with
//! optional hand-rolled DEFLATE), scope path resolution, install plans,
//! install-option argument round-trip and `install.json` generation.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

pub mod bundle;
pub mod cli;
pub mod config;
pub mod deflate;
pub mod i18n;
pub mod install;
pub mod install_scope;
pub mod paf;
pub mod peres;
pub mod update;
pub mod verify;
#[cfg(windows)]
pub mod win;

// ---------------------------------------------------------------- config

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Store,
    Deflate,
}

impl Compression {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "store" | "none" => Some(Compression::Store),
            "deflate" => Some(Compression::Deflate),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Compression::Store => "store",
            Compression::Deflate => "deflate",
        }
    }
}

/// One `[[extra_shortcut]]` entry: an additional shortcut target beyond
/// the primary `exe_name` (helpers / companion tools). Shortcuts only —
/// the primary exe remains the Launch target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraShortcut {
    pub exe: String,
    pub name: String,
    pub desktop: bool,
    pub start_menu: bool,
}

/// One `[[file_association]]` entry, fully resolved (defaults applied,
/// extension normalized). Registration writes the classic
/// `Software\Classes` entries under HKCU (per-user installs) or HKLM
/// (system installs).
///
/// HONEST WINDOWS LIMIT: on Windows 10/11 the *default* handler for an
/// extension is governed by the user's `UserChoice` key, which is
/// hash-protected and cannot be set programmatically (we do not attempt
/// UserChoice hash hacks). Writing the Classes registration makes this
/// program the default where Windows still honours legacy defaults and
/// lists it in **Open With** everywhere; an existing `UserChoice` wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileAssociation {
    /// Normalized: lowercase, leading dot (e.g. ".sax").
    pub extension: String,
    pub prog_id: String,
    pub description: String,
    /// Payload-relative file that opens the document.
    pub target: String,
    /// Icon spec, `"<payload-relative file>,<index>"` before resolution.
    pub icon: String,
    /// Arguments appended after the quoted target path in the open
    /// command (default `"%1"`).
    pub command_args: String,
}

/// Raw `[[file_association]]` fields as written in `installer.toml`
/// (empty string = unset). Resolved by [`FileAssociation::resolve`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileAssociationRaw {
    pub extension: String,
    pub prog_id: String,
    pub description: String,
    pub target: String,
    pub icon: String,
    pub command_args: String,
}

/// Normalize an extension: trim, lowercase, ensure the leading dot.
/// The body after the dot must be non-empty ASCII alphanumeric —
/// anything else (separators, spaces, inner dots) is rejected.
pub fn normalize_extension(raw: &str) -> Result<String, ConfigError> {
    let body = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    if body.is_empty() || !body.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(ConfigError(format!(
            "bad file_association extension: {raw:?} (expected e.g. \".sax\")"
        )));
    }
    Ok(format!(".{body}"))
}

/// Keep only ProgId-safe characters: `[A-Za-z0-9._-]`.
pub fn sanitize_prog_id(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect()
}

impl FileAssociation {
    /// Apply defaults + validation to raw section fields. `prog_id`
    /// defaults to `<SanitizedProgramName>.<CapitalizedExtStem>`
    /// (e.g. program "SecondApp" + ".sax" → "SecondApp.Sax"),
    /// `description` to "<ProgramName> File", `target` to the program's
    /// `exe_name`, `icon` to "<target>,0", `command_args` to `"%1"`.
    pub fn resolve(
        program_name: &str,
        exe_name: &str,
        raw: &FileAssociationRaw,
    ) -> Result<Self, ConfigError> {
        let extension = normalize_extension(&raw.extension)?;
        let prog_id = if raw.prog_id.trim().is_empty() {
            let prog = sanitize_prog_id(program_name);
            let prog = if prog.is_empty() {
                "App".to_string()
            } else {
                prog
            };
            let stem = &extension[1..];
            let mut stem_chars = stem.chars();
            let cap = match stem_chars.next() {
                Some(c) => c.to_ascii_uppercase().to_string() + stem_chars.as_str(),
                None => stem.to_string(),
            };
            format!("{prog}.{cap}")
        } else {
            let p = sanitize_prog_id(raw.prog_id.trim());
            if p.is_empty() {
                return Err(ConfigError(format!(
                    "bad file_association prog_id: {:?}",
                    raw.prog_id
                )));
            }
            p
        };
        let description = if raw.description.trim().is_empty() {
            format!("{program_name} File")
        } else {
            raw.description.trim().to_string()
        };
        let target = if raw.target.trim().is_empty() {
            exe_name.to_string()
        } else {
            raw.target.trim().replace('\\', "/")
        };
        if target.is_empty() || target.contains("..") {
            return Err(ConfigError(format!(
                "bad file_association target: {:?}",
                raw.target
            )));
        }
        let icon = if raw.icon.trim().is_empty() {
            format!("{target},0")
        } else {
            raw.icon.trim().to_string()
        };
        let command_args = if raw.command_args.trim().is_empty() {
            "\"%1\"".to_string()
        } else {
            raw.command_args.trim().to_string()
        };
        Ok(Self {
            extension,
            prog_id,
            description,
            target,
            icon,
            command_args,
        })
    }
}

/// One `[[context_verb]]` entry, fully resolved (defaults applied,
/// extension + name normalized). A verb adds a right-click menu entry
/// to the ProgId of an already-declared `[[file_association]]`:
/// `ProgId\shell\<name>` (default value = label, `Icon` value) plus
/// `ProgId\shell\<name>\command`. The verb id `open` is reserved — it
/// is the association's own verb. A verb marked `default` becomes the
/// ProgId's default verb (double-click runs it instead of `open`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextVerb {
    /// Normalized extension of the association this verb attaches to.
    pub extension: String,
    /// Verb id: `[A-Za-z0-9_-]`, never `open` (case-insensitive).
    pub name: String,
    /// Menu text, stored verbatim (a `&` marks the accelerator key).
    pub label: String,
    /// Payload-relative file the verb's command runs.
    pub target: String,
    /// Icon spec, `"<payload-relative file>,<index>"` before resolution.
    pub icon: String,
    /// Arguments appended after the quoted target path (default `"%1"`).
    pub command_args: String,
    /// True when this verb is the ProgId's default (double-click) verb.
    pub is_default: bool,
}

/// Raw `[[context_verb]]` fields as written in `installer.toml`
/// (empty string = unset). Resolved by [`ContextVerb::resolve`]
/// against the association it attaches to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextVerbRaw {
    pub extension: String,
    pub name: String,
    pub label: String,
    pub target: String,
    pub icon: String,
    pub command_args: String,
    pub is_default: bool,
}

/// Keep only verb-id-safe characters: `[A-Za-z0-9_-]`.
pub fn sanitize_verb_name(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect()
}

impl ContextVerb {
    /// Apply defaults + validation to raw section fields, resolved
    /// against the association for the verb's extension. `label`
    /// defaults to "Open with <ProgramName>", `target` to the
    /// association's target, `icon` to "<target>,0", `command_args`
    /// to `"%1"`.
    pub fn resolve(
        program_name: &str,
        assoc: &FileAssociation,
        raw: &ContextVerbRaw,
    ) -> Result<Self, ConfigError> {
        let extension = normalize_extension(&raw.extension)?;
        if extension != assoc.extension {
            return Err(ConfigError(format!(
                "context_verb extension {extension} does not match association {}",
                assoc.extension
            )));
        }
        let name = sanitize_verb_name(raw.name.trim());
        if name.is_empty() {
            return Err(ConfigError(format!(
                "bad context_verb name: {:?} (expected [A-Za-z0-9_-]+)",
                raw.name
            )));
        }
        if name.eq_ignore_ascii_case("open") {
            return Err(ConfigError(
                "context_verb name \"open\" is reserved: it is the association's own verb"
                    .to_string(),
            ));
        }
        let label = if raw.label.trim().is_empty() {
            format!("Open with {program_name}")
        } else {
            // Stored verbatim: a "&" is the standard accelerator marker.
            raw.label.trim().to_string()
        };
        let target = if raw.target.trim().is_empty() {
            assoc.target.clone()
        } else {
            raw.target.trim().replace('\\', "/")
        };
        if target.is_empty() || target.contains("..") {
            return Err(ConfigError(format!(
                "bad context_verb target: {:?}",
                raw.target
            )));
        }
        let icon = if raw.icon.trim().is_empty() {
            format!("{target},0")
        } else {
            raw.icon.trim().to_string()
        };
        let command_args = if raw.command_args.trim().is_empty() {
            "\"%1\"".to_string()
        } else {
            raw.command_args.trim().to_string()
        };
        Ok(Self {
            extension,
            name,
            label,
            target,
            icon,
            command_args,
            is_default: raw.is_default,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallerConfig {
    pub program_name: String,
    pub version: String,
    pub tagline: String,
    pub exe_name: String,
    pub publisher: String,
    pub license_file: String,
    pub default_scope: Scope,
    pub show_autostart: bool,
    pub show_tray: bool,
    pub show_minimized: bool,
    // v0.3.0 additions. Defaults preserve pre-0.3 behaviour.
    /// Header line on the welcome view; default "Built by Sean Shaffer",
    /// empty string hides the header entirely.
    pub built_by: String,
    /// Window title; empty = "<Program> Setup".
    pub window_title: String,
    /// Optional .ico path (template/build mode); empty = assets/icon.ico.
    pub icon_file: String,
    /// Install folder name when it differs from `program_name`.
    pub install_dir_name: String,
    pub default_desktop: bool,
    pub default_start_menu: bool,
    /// Initial state of the file-association checkbox; associations
    /// stay config-declared, this only seeds the default.
    pub default_associate: bool,
    pub default_autostart: bool,
    pub default_tray: bool,
    pub default_minimized: bool,
    /// Minimum Windows build number (0 = no check), e.g. 22000 = Win 11.
    pub min_windows_build: u32,
    pub success_message: String,
    pub failure_message: String,
    pub compression: Compression,
    pub extra_shortcuts: Vec<ExtraShortcut>,
    // v0.4.0 addition.
    pub file_associations: Vec<FileAssociation>,
    // v0.5.0 addition.
    pub context_verbs: Vec<ContextVerb>,
    // v0.9.0 additions.
    /// Languages the installer window offers (`languages = "en,es,..."`,
    /// codes from [`i18n::LANGUAGES`]). Empty or one entry = no picker.
    pub languages: Vec<String>,
    /// Per-language overrides of text keys, from `key.<lang> = "..."`
    /// lines (e.g. `tagline.de`). Keyed by (key, language code).
    pub localized: BTreeMap<(String, String), String>,
    /// Commands run after a successful install (`[[post_install]]`).
    pub post_install: Vec<PostInstall>,
    /// Optional payload subsets the user can pick (`[[component]]`).
    pub components: Vec<Component>,
    // v0.10.0 additions.
    /// Close copies of the program running from the install folder
    /// before installing over it or uninstalling it.
    pub close_running: bool,
    /// `;`-separated folders (`%VAR%` expanded) holding the program's own
    /// data (settings, caches, downloads). `--clean` removes them; the
    /// interactive uninstall offers to.
    pub data_dirs: String,
    /// `;`-separated files (`%VAR%` expanded) the program creates outside
    /// its folder, e.g. its own shortcuts; removed on every uninstall.
    pub uninstall_remove: String,
    /// `;`-separated Uninstall key names written by an older installer
    /// of this app. Setup refuses a new copy while one is registered.
    pub legacy_uninstall_keys: String,
}

/// When a task runs. `[[post_install]]` entries are always PostInstall;
/// `[[task]]` entries set `phase` explicitly (default post_install).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskPhase {
    PreInstall,
    #[default]
    PostInstall,
    PreUninstall,
    PostUninstall,
}

impl TaskPhase {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "pre_install" => Ok(Self::PreInstall),
            "post_install" => Ok(Self::PostInstall),
            "pre_uninstall" => Ok(Self::PreUninstall),
            "post_uninstall" => Ok(Self::PostUninstall),
            other => Err(format!("bad task phase: {other}")),
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PreInstall => "pre_install",
            Self::PostInstall => "post_install",
            Self::PreUninstall => "pre_uninstall",
            Self::PostUninstall => "post_uninstall",
        }
    }
}

/// Whitelisted task verbs. File verbs are confined to the install folder;
/// registry verbs may only target HKCU or HKLM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskVerb {
    Mkdir,
    Copy,
    Delete,
    RegistrySet,
    RegistryDelete,
    Shortcut,
    Run,
}

impl TaskVerb {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "mkdir" => Ok(Self::Mkdir),
            "copy" => Ok(Self::Copy),
            "delete" => Ok(Self::Delete),
            "registry_set" => Ok(Self::RegistrySet),
            "registry_delete" => Ok(Self::RegistryDelete),
            "shortcut" => Ok(Self::Shortcut),
            "run" => Ok(Self::Run),
            other => Err(format!("unknown task verb: {other}")),
        }
    }
}

/// One `[[post_install]]` step: a program from the payload run after the
/// files are in place. A step with a `label` is optional (a checkbox in
/// the window); one without always runs. When a `detect_*` key finds the
/// thing the step would provide, the step is skipped and the window says
/// so instead of offering it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PostInstall {
    /// Payload-relative program to run (no `..`, not absolute).
    pub run: String,
    /// Raw command-line arguments; `{lang}` and `{install_dir}` expand.
    pub args: String,
    /// Checkbox text; empty = a required step with no checkbox.
    pub label: String,
    /// Text shown instead of the checkbox when detection finds it.
    pub found_label: String,
    /// `;`-separated paths (`%VAR%` expanded); any existing one = found.
    pub detect_paths: String,
    /// A file name looked up on PATH (e.g. `ffmpeg.exe`); found = skip.
    pub detect_on_path: String,
    /// Initial checkbox state.
    pub default: bool,
    /// Wait for the program to exit before the install finishes.
    pub wait: bool,
    /// When this task runs (`[[task]]` phase; post_install sections are
    /// always PostInstall).
    pub phase: TaskPhase,
    /// Sandboxed verb (see docs/EXTENSIBILITY.md §3): when set, the task
    /// performs this operation instead of running `run`. One of
    /// `mkdir`, `copy`, `delete`, `registry_set`, `registry_delete`,
    /// `shortcut`, `run`.
    pub verb: Option<String>,
    /// Verb parameters (verb-specific keys, e.g. `path`, `src`, `dest`,
    /// `root`, `key`, `name`, `value`, `target`, `location`).
    pub params: BTreeMap<String, String>,
    /// Per-language `label.<lang>` / `found_label.<lang>` overrides.
    pub localized: BTreeMap<(String, String), String>,
}

impl PostInstall {
    pub fn is_optional(&self) -> bool {
        !self.label.is_empty()
    }
    /// `label` (or `found_label`) in `lang`, falling back to the base text.
    pub fn text(&self, key: &str, lang: &str) -> String {
        if let Some(v) = self.localized.get(&(key.to_string(), lang.to_string())) {
            return v.clone();
        }
        match key {
            "found_label" => self.found_label.clone(),
            _ => self.label.clone(),
        }
    }
    /// The arguments with `{lang}` and `{install_dir}` filled in.
    pub fn expanded_args(&self, lang: &str, install_dir: &Path) -> String {
        self.args
            .replace("{lang}", lang)
            .replace("{install_dir}", &install_dir.to_string_lossy())
    }
    /// Where the thing this step provides already is, if anywhere.
    /// `env` and `exists` are injected so this is host-testable.
    pub fn detect(
        &self,
        env: &dyn Fn(&str) -> Option<String>,
        exists: &dyn Fn(&Path) -> bool,
    ) -> Option<PathBuf> {
        for raw in self.detect_paths.split(';') {
            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }
            let p = PathBuf::from(expand_env_vars(raw, env));
            if exists(&p) {
                return Some(p);
            }
        }
        let name = self.detect_on_path.trim();
        if !name.is_empty() {
            for dir in env("PATH").unwrap_or_default().split(';') {
                let dir = dir.trim().trim_matches('"');
                if dir.is_empty() {
                    continue;
                }
                let p = Path::new(&expand_env_vars(dir, env)).join(name);
                if exists(&p) {
                    return Some(p);
                }
            }
        }
        None
    }
}

impl InstallerConfig {
    /// `data_dirs` expanded to absolute paths. Entries that do not expand
    /// to an absolute path (an unknown `%VAR%`, a relative path) are
    /// dropped, so a typo can never point a delete at the working folder.
    pub fn data_dir_paths(&self, env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
        safe_paths(&self.data_dirs, env)
    }

    /// `uninstall_remove` expanded, with the same safety filter.
    pub fn uninstall_remove_paths(&self, env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
        safe_paths(&self.uninstall_remove, env)
    }
}

/// `;`-separated, `%VAR%`-expanded absolute paths below a drive root;
/// anything else is dropped so a typo can never target the wrong place.
fn safe_paths(list: &str, env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    list.split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| expand_env_vars(d, env))
        .filter(|s| {
            // Text checks, so the rule is the same on every host: an
            // absolute Windows path at least two folders below the root.
            let depth = s.split(['/', '\\']).filter(|c| !c.is_empty()).count();
            !s.contains('%') && is_absolute_windows_path(s) && depth >= 3
        })
        .map(PathBuf::from)
        .collect()
}

/// `C:\...` or `\\server\...` (checked as text so it holds on any host).
fn is_absolute_windows_path(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || s.starts_with("\\\\")
}

/// True when `path` is `dir` or inside it (case-insensitive, `/` and
/// `\` treated alike) — used to find copies of the program running
/// from the install folder.
pub fn path_is_inside(dir: &Path, path: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let d = norm(dir);
    let p = norm(path);
    !d.is_empty() && (p == d || p.starts_with(&format!("{d}\\")))
}

/// Expand `%NAME%` references; unknown names are left as written.
pub fn expand_env_vars(s: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match env(name) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

impl InstallerConfig {
    /// A text key (`tagline`, `success_message`, `failure_message`,
    /// `window_title`) in `lang`, from a `key.<lang>` override or the base.
    pub fn text(&self, key: &str, lang: &str) -> String {
        if let Some(v) = self.localized.get(&(key.to_string(), lang.to_string())) {
            return v.clone();
        }
        match key {
            "tagline" => self.tagline.clone(),
            "success_message" => self.success_message.clone(),
            "failure_message" => self.failure_message.clone(),
            "window_title" => self.window_title.clone(),
            _ => String::new(),
        }
    }
    pub fn dir_name(&self) -> &str {
        if self.install_dir_name.is_empty() {
            &self.program_name
        } else {
            &self.install_dir_name
        }
    }
    pub fn title(&self) -> String {
        if self.window_title.is_empty() {
            format!("{} Setup", self.program_name)
        } else {
            self.window_title.clone()
        }
    }
}

impl Default for InstallerConfig {
    fn default() -> Self {
        Self {
            program_name: "SampleApp".to_string(),
            version: "1.0.0".to_string(),
            tagline: String::new(),
            exe_name: "SampleApp.bat".to_string(),
            publisher: "Sean Shaffer".to_string(),
            license_file: "license.txt".to_string(),
            default_scope: Scope::User,
            show_autostart: false,
            show_tray: false,
            show_minimized: false,
            built_by: "Built by Sean Shaffer".to_string(),
            window_title: String::new(),
            icon_file: String::new(),
            install_dir_name: String::new(),
            default_desktop: true,
            default_start_menu: true,
            default_associate: true,
            default_autostart: false,
            default_tray: false,
            default_minimized: false,
            min_windows_build: 0,
            success_message: String::new(),
            failure_message: String::new(),
            compression: Compression::Store,
            extra_shortcuts: Vec::new(),
            file_associations: Vec::new(),
            context_verbs: Vec::new(),
            languages: Vec::new(),
            localized: BTreeMap::new(),
            post_install: Vec::new(),
            components: Vec::new(),
            close_running: false,
            data_dirs: String::new(),
            uninstall_remove: String::new(),
            legacy_uninstall_keys: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);
impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "installer config error: {}", self.0)
    }
}
impl std::error::Error for ConfigError {}

pub(crate) fn strip_value(raw: &str) -> String {
    let v = raw.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        // Unescape the small set the serializer emits.
        let inner = &v[1..v.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        v.to_string()
    }
}

/// One `[[component]]`: an optional, named subset of payload files the
/// user can pick in the Options view or via `--components`. Files no
/// component claims belong to the implicit "core" and always install.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Component {
    /// Unique id, `[a-z0-9_-]`.
    pub id: String,
    /// Checkbox text in the Options view; default "<Id>".
    pub label: String,
    /// Pre-checked in the Options view when no explicit selection is given.
    pub default: bool,
    /// Payload-relative glob patterns this component owns ("docs/**").
    pub files: Vec<String>,
    /// Other component ids that must be selected with this one.
    pub depends: Vec<String>,
    /// Per-language `label.<lang>` overrides.
    pub localized: BTreeMap<(String, String), String>,
}

impl Component {
    pub fn label_in(&self, lang: &str) -> String {
        if let Some(v) = self.localized.get(&("label".to_string(), lang.to_string())) {
            return v.clone();
        }
        if self.label.is_empty() {
            self.id.clone()
        } else {
            self.label.clone()
        }
    }
}

/// Glob match against a `/`-separated relative path: `*` matches within a
/// segment, `**` across segments, `?` a single character.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    glob_rec(&p, &s)
}

fn glob_rec(p: &[&str], s: &[&str]) -> bool {
    if p.is_empty() {
        return s.is_empty();
    }
    if p[0] == "**" {
        for skip in 0..=s.len() {
            if glob_rec(&p[1..], &s[skip..]) {
                return true;
            }
        }
        return false;
    }
    if s.is_empty() {
        return false;
    }
    seg_match(p[0], s[0]) && glob_rec(&p[1..], &s[1..])
}

fn seg_match(p: &str, s: &str) -> bool {
    let pc: Vec<char> = p.chars().collect();
    let sc: Vec<char> = s.chars().collect();
    seg_rec(&pc, &sc)
}

fn seg_rec(p: &[char], s: &[char]) -> bool {
    if p.is_empty() {
        return s.is_empty();
    }
    match p[0] {
        '*' => {
            for skip in 0..=s.len() {
                if seg_rec(&p[1..], &s[skip..]) {
                    return true;
                }
            }
            false
        }
        '?' => !s.is_empty() && seg_rec(&p[1..], &s[1..]),
        c => !s.is_empty() && s[0] == c && seg_rec(&p[1..], &s[1..]),
    }
}

/// The id of the component claiming a payload-relative path, if any.
/// Callers must run [`validate_components`] first so ownership is unambiguous.
pub fn component_owner<'a>(cfg: &'a InstallerConfig, rel: &str) -> Option<&'a str> {
    let rel = rel.replace('\\', "/");
    cfg.components
        .iter()
        .find(|c| {
            c.files
                .iter()
                .any(|g| glob_match(&g.replace('\\', "/"), &rel))
        })
        .map(|c| c.id.as_str())
}

/// Validate component declarations against the payload: unique/valid ids,
/// known depends, no cycles, and no payload file claimed twice.
pub fn validate_components(cfg: &InstallerConfig, payload_files: &[String]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for c in &cfg.components {
        if c.id.is_empty()
            || !c
                .id
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
        {
            return Err(format!("bad component id: {:?}", c.id));
        }
        if !seen.insert(c.id.clone()) {
            return Err(format!("duplicate component id: {}", c.id));
        }
        if c.files.is_empty() {
            return Err(format!("component {} owns no files", c.id));
        }
        for d in &c.depends {
            if d == &c.id {
                return Err(format!("component {} depends on itself", c.id));
            }
            if !cfg.components.iter().any(|o| &o.id == d) {
                return Err(format!("component {} depends on unknown {}", c.id, d));
            }
        }
    }
    for f in payload_files {
        let mut owners = cfg
            .components
            .iter()
            .filter(|c| {
                c.files
                    .iter()
                    .any(|g| glob_match(&g.replace('\\', "/"), &f.replace('\\', "/")))
            })
            .map(|c| c.id.as_str());
        if let (Some(a), Some(b)) = (owners.next(), owners.next()) {
            return Err(format!("payload file {f} claimed by both {a} and {b}"));
        }
    }
    Ok(())
}

/// Resolve the selected component ids. `None` = config defaults.
/// Dependencies are pulled in transitively; unknown ids are an error.
pub fn resolve_components(
    cfg: &InstallerConfig,
    selected: Option<&[String]>,
) -> Result<Vec<String>, String> {
    let mut set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    match selected {
        Some(list) => {
            for id in list {
                if !cfg.components.iter().any(|c| &c.id == id) {
                    return Err(format!("unknown component: {id}"));
                }
                set.insert(id.clone());
            }
        }
        None => {
            for c in &cfg.components {
                if c.default {
                    set.insert(c.id.clone());
                }
            }
        }
    }
    let mut stack: Vec<String> = set.iter().cloned().collect();
    while let Some(id) = stack.pop() {
        if let Some(c) = cfg.components.iter().find(|c| c.id == id) {
            for d in &c.depends {
                if set.insert(d.clone()) {
                    stack.push(d.clone());
                }
            }
        }
    }
    Ok(set.into_iter().collect())
}

/// Hand-written parser for the `installer.toml` subset: flat
/// `key = value` lines plus repeated `[[extra_shortcut]]`,
/// `[[file_association]]` and `[[context_verb]]` sections. No external
/// TOML crate, by design. Sections are collected first and resolved
/// afterwards (associations, then verbs), so a `[[context_verb]]` may
/// appear before the `[[file_association]]` it attaches to.
pub fn parse_config(text: &str) -> Result<InstallerConfig, ConfigError> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    let mut extras: Vec<BTreeMap<String, String>> = Vec::new();
    let mut assocs: Vec<BTreeMap<String, String>> = Vec::new();
    let mut verbs: Vec<BTreeMap<String, String>> = Vec::new();
    let mut posts: Vec<BTreeMap<String, String>> = Vec::new();
    let mut comps: Vec<BTreeMap<String, String>> = Vec::new();
    let mut in_comp = false;
    let mut in_post = false;
    let mut in_extra = false;
    let mut in_assoc = false;
    let mut in_verb = false;
    for (lineno, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[post_install]]" {
            posts.push(BTreeMap::new());
            in_post = true;
            in_comp = false;
            in_extra = false;
            in_assoc = false;
            in_verb = false;
            continue;
        }
        if line == "[[task]]" {
            posts.push(BTreeMap::new());
            in_post = true;
            in_comp = false;
            in_extra = false;
            in_assoc = false;
            in_verb = false;
            continue;
        }
        if line == "[[component]]" {
            comps.push(BTreeMap::new());
            in_comp = true;
            in_post = false;
            in_extra = false;
            in_assoc = false;
            in_verb = false;
            continue;
        }
        if line == "[[extra_shortcut]]" {
            extras.push(BTreeMap::new());
            in_post = false;
            in_comp = false;
            in_extra = true;
            in_assoc = false;
            in_verb = false;
            continue;
        }
        if line == "[[file_association]]" {
            assocs.push(BTreeMap::new());
            in_post = false;
            in_comp = false;
            in_assoc = true;
            in_extra = false;
            in_verb = false;
            continue;
        }
        if line == "[[context_verb]]" {
            verbs.push(BTreeMap::new());
            in_post = false;
            in_comp = false;
            in_verb = true;
            in_extra = false;
            in_assoc = false;
            continue;
        }
        if line.starts_with('[') {
            in_post = false;
            in_comp = false;
            in_extra = false;
            in_assoc = false;
            in_verb = false;
            continue;
        }
        let Some(eq) = line.find('=') else {
            return Err(ConfigError(format!(
                "line {}: expected key = value",
                lineno + 1
            )));
        };
        let key = line[..eq].trim().to_string();
        let raw = line[eq + 1..].trim();
        let value = if raw.starts_with('"') {
            strip_value(raw)
        } else {
            strip_value(raw.split('#').next().unwrap_or(""))
        };
        if in_post {
            if let Some(m) = posts.last_mut() {
                m.insert(key, value);
            }
        } else if in_comp {
            if let Some(m) = comps.last_mut() {
                m.insert(key, value);
            }
        } else if in_extra {
            if let Some(m) = extras.last_mut() {
                m.insert(key, value);
            }
        } else if in_assoc {
            if let Some(m) = assocs.last_mut() {
                m.insert(key, value);
            }
        } else if in_verb {
            if let Some(m) = verbs.last_mut() {
                m.insert(key, value);
            }
        } else {
            map.insert(key, value);
        }
    }
    let mut cfg = InstallerConfig::default();
    let get = |k: &str| map.get(k);
    if let Some(v) = get("program_name") {
        cfg.program_name = v.clone();
    }
    if let Some(v) = get("version") {
        cfg.version = v.clone();
    }
    if let Some(v) = get("tagline") {
        cfg.tagline = v.clone();
    }
    if let Some(v) = get("exe_name") {
        cfg.exe_name = v.clone();
    }
    if let Some(v) = get("publisher") {
        cfg.publisher = v.clone();
    }
    if let Some(v) = get("license_file") {
        cfg.license_file = v.clone();
    }
    if let Some(v) = get("default_scope") {
        cfg.default_scope =
            Scope::parse(v).ok_or_else(|| ConfigError(format!("bad default_scope: {v}")))?;
    }
    let parse_bool = |k: &str| -> Result<Option<bool>, ConfigError> {
        match map.get(k) {
            None => Ok(None),
            Some(v) if v == "true" => Ok(Some(true)),
            Some(v) if v == "false" => Ok(Some(false)),
            Some(v) => Err(ConfigError(format!("bad boolean for {k}: {v}"))),
        }
    };
    if let Some(b) = parse_bool("show_autostart")? {
        cfg.show_autostart = b;
    }
    if let Some(b) = parse_bool("show_tray")? {
        cfg.show_tray = b;
    }
    if let Some(b) = parse_bool("show_minimized")? {
        cfg.show_minimized = b;
    }
    if let Some(v) = get("built_by") {
        cfg.built_by = v.clone();
    }
    if let Some(v) = get("window_title") {
        cfg.window_title = v.clone();
    }
    if let Some(v) = get("icon_file") {
        cfg.icon_file = v.clone();
    }
    if let Some(v) = get("install_dir_name") {
        cfg.install_dir_name = v.clone();
    }
    if let Some(b) = parse_bool("default_desktop")? {
        cfg.default_desktop = b;
    }
    if let Some(b) = parse_bool("default_start_menu")? {
        cfg.default_start_menu = b;
    }
    if let Some(b) = parse_bool("default_associate")? {
        cfg.default_associate = b;
    }
    if let Some(b) = parse_bool("default_autostart")? {
        cfg.default_autostart = b;
    }
    if let Some(b) = parse_bool("default_tray")? {
        cfg.default_tray = b;
    }
    if let Some(b) = parse_bool("default_minimized")? {
        cfg.default_minimized = b;
    }
    if let Some(v) = get("min_windows_build") {
        cfg.min_windows_build = v
            .parse::<u32>()
            .map_err(|_| ConfigError(format!("bad min_windows_build: {v}")))?;
    }
    if let Some(v) = get("success_message") {
        cfg.success_message = v.clone();
    }
    if let Some(v) = get("failure_message") {
        cfg.failure_message = v.clone();
    }
    if let Some(v) = get("compression") {
        cfg.compression =
            Compression::parse(v).ok_or_else(|| ConfigError(format!("bad compression: {v}")))?;
    }
    for m in &extras {
        let exe = m.get("exe").cloned().unwrap_or_default();
        if exe.is_empty() {
            return Err(ConfigError(
                "[[extra_shortcut]] entry is missing exe".to_string(),
            ));
        }
        let name = m
            .get("name")
            .cloned()
            .unwrap_or_else(|| exe.rsplit(['/', '\\']).next().unwrap_or(&exe).to_string());
        let ebool = |k: &str, d: bool| -> Result<bool, ConfigError> {
            match m.get(k) {
                None => Ok(d),
                Some(v) if v == "true" => Ok(true),
                Some(v) if v == "false" => Ok(false),
                Some(v) => Err(ConfigError(format!(
                    "bad boolean for extra_shortcut.{k}: {v}"
                ))),
            }
        };
        cfg.extra_shortcuts.push(ExtraShortcut {
            exe,
            name,
            desktop: ebool("desktop", false)?,
            start_menu: ebool("start_menu", true)?,
        });
    }
    for m in &assocs {
        let raw = FileAssociationRaw {
            extension: m.get("extension").cloned().unwrap_or_default(),
            prog_id: m.get("prog_id").cloned().unwrap_or_default(),
            description: m.get("description").cloned().unwrap_or_default(),
            target: m.get("target").cloned().unwrap_or_default(),
            icon: m.get("icon").cloned().unwrap_or_default(),
            command_args: m.get("command_args").cloned().unwrap_or_default(),
        };
        if raw.extension.trim().is_empty() {
            return Err(ConfigError(
                "[[file_association]] entry is missing extension".to_string(),
            ));
        }
        let assoc = FileAssociation::resolve(&cfg.program_name, &cfg.exe_name, &raw)?;
        if cfg
            .file_associations
            .iter()
            .any(|a| a.extension == assoc.extension)
        {
            return Err(ConfigError(format!(
                "duplicate file_association extension: {}",
                assoc.extension
            )));
        }
        cfg.file_associations.push(assoc);
    }
    // Verbs resolve AFTER all associations are known, regardless of
    // section order in the file. A verb naming an undeclared extension
    // is a config error.
    for m in &verbs {
        let ext_raw = m.get("extension").cloned().unwrap_or_default();
        if ext_raw.trim().is_empty() {
            return Err(ConfigError(
                "[[context_verb]] entry is missing extension".to_string(),
            ));
        }
        let extension = normalize_extension(&ext_raw)?;
        let Some(assoc) = cfg
            .file_associations
            .iter()
            .find(|a| a.extension == extension)
        else {
            return Err(ConfigError(format!(
                "context_verb extension {extension} has no matching [[file_association]]"
            )));
        };
        let is_default = match m.get("default") {
            None => false,
            Some(v) if v == "true" => true,
            Some(v) if v == "false" => false,
            Some(v) => {
                return Err(ConfigError(format!(
                    "bad boolean for context_verb.default: {v}"
                )))
            }
        };
        let raw = ContextVerbRaw {
            extension: ext_raw,
            name: m.get("name").cloned().unwrap_or_default(),
            label: m.get("label").cloned().unwrap_or_default(),
            target: m.get("target").cloned().unwrap_or_default(),
            icon: m.get("icon").cloned().unwrap_or_default(),
            command_args: m.get("command_args").cloned().unwrap_or_default(),
            is_default,
        };
        if raw.name.trim().is_empty() {
            return Err(ConfigError(
                "[[context_verb]] entry is missing name".to_string(),
            ));
        }
        let verb = ContextVerb::resolve(&cfg.program_name, assoc, &raw)?;
        // Verb ids are unique per ProgId (case-insensitive), and at
        // most one verb per ProgId may be the default.
        let siblings: Vec<&ContextVerb> = cfg
            .context_verbs
            .iter()
            .filter(|v| {
                cfg.file_associations
                    .iter()
                    .find(|a| a.extension == v.extension)
                    .map(|a| a.prog_id.as_str())
                    == Some(assoc.prog_id.as_str())
            })
            .collect();
        if siblings
            .iter()
            .any(|v| v.name.eq_ignore_ascii_case(&verb.name))
        {
            return Err(ConfigError(format!(
                "duplicate context_verb name {:?} for ProgId {}",
                verb.name, assoc.prog_id
            )));
        }
        if verb.is_default && siblings.iter().any(|v| v.is_default) {
            return Err(ConfigError(format!(
                "more than one default context_verb for ProgId {}",
                assoc.prog_id
            )));
        }
        cfg.context_verbs.push(verb);
    }
    if let Some(b) = parse_bool("close_running")? {
        cfg.close_running = b;
    }
    if let Some(v) = get("data_dirs") {
        cfg.data_dirs = v.clone();
    }
    if let Some(v) = get("uninstall_remove") {
        cfg.uninstall_remove = v.clone();
    }
    if let Some(v) = get("legacy_uninstall_keys") {
        if v.contains('\\') {
            return Err(ConfigError(
                "legacy_uninstall_keys takes Uninstall key names, not paths".to_string(),
            ));
        }
        cfg.legacy_uninstall_keys = v.clone();
    }
    if let Some(v) = get("languages") {
        for code in v.split(',').map(str::trim).filter(|c| !c.is_empty()) {
            let Some(norm) = i18n::normalize(code) else {
                return Err(ConfigError(format!(
                    "unsupported language {code:?} (supported: {})",
                    i18n::codes().join(", ")
                )));
            };
            if !cfg.languages.iter().any(|l| l == norm) {
                cfg.languages.push(norm.to_string());
            }
        }
    }
    for (k, v) in &map {
        if let Some((base, lang)) = localized_key(
            k,
            &[
                "tagline",
                "success_message",
                "failure_message",
                "window_title",
            ],
        )? {
            cfg.localized.insert((base, lang), v.clone());
        }
    }
    for m in &posts {
        let run = m.get("run").cloned().unwrap_or_default();
        let verb = m.get("verb").cloned().filter(|v| !v.is_empty());
        if run.trim().is_empty() && verb.is_none() {
            return Err(ConfigError(
                "[[post_install]]/[[task]] entry needs run or verb".to_string(),
            ));
        }
        if run.trim().is_empty() {
            // verb task: no program to run
        }
        let rel = run.replace('\\', "/");
        if !rel.is_empty()
            && (rel.starts_with('/') || rel.contains(':') || rel.split('/').any(|c| c == ".."))
        {
            return Err(ConfigError(format!(
                "post_install run must be a path inside the payload: {run}"
            )));
        }
        let pbool = |k: &str, d: bool| -> Result<bool, ConfigError> {
            match m.get(k) {
                None => Ok(d),
                Some(v) if v == "true" => Ok(true),
                Some(v) if v == "false" => Ok(false),
                Some(v) => Err(ConfigError(format!(
                    "bad boolean for post_install.{k}: {v}"
                ))),
            }
        };
        let mut step = PostInstall {
            run,
            args: m.get("args").cloned().unwrap_or_default(),
            label: m.get("label").cloned().unwrap_or_default(),
            found_label: m.get("found_label").cloned().unwrap_or_default(),
            detect_paths: m.get("detect_paths").cloned().unwrap_or_default(),
            detect_on_path: m.get("detect_on_path").cloned().unwrap_or_default(),
            default: pbool("default", true)?,
            wait: pbool("wait", true)?,
            params: BTreeMap::new(),
            phase: TaskPhase::parse(m.get("phase").map(|x| x.as_str()).unwrap_or("post_install"))
                .map_err(ConfigError)?,
            verb,
            localized: BTreeMap::new(),
        };
        for (k, v) in m {
            if let Some(key) = localized_key(k, &["label", "found_label"])? {
                step.localized.insert(key, v.clone());
            }
        }
        const KNOWN: &[&str] = &[
            "run",
            "args",
            "label",
            "found_label",
            "detect_paths",
            "detect_on_path",
            "default",
            "wait",
            "phase",
            "verb",
        ];
        for (k, v) in m {
            if !KNOWN.contains(&k.as_str()) && !k.contains('.') {
                step.params.insert(k.clone(), v.clone());
            }
        }
        cfg.post_install.push(step);
    }
    for m in &comps {
        let id = m.get("id").cloned().unwrap_or_default();
        if id.is_empty() {
            return Err(ConfigError("[[component]] entry is missing id".to_string()));
        }
        let cbool = |k: &str, d: bool| -> Result<bool, ConfigError> {
            match m.get(k) {
                None => Ok(d),
                Some(v) if v == "true" => Ok(true),
                Some(v) if v == "false" => Ok(false),
                Some(v) => Err(ConfigError(format!("bad boolean for component.{k}: {v}"))),
            }
        };
        let list = |k: &str| -> Vec<String> {
            m.get(k)
                .map(|v| {
                    v.split(';')
                        .map(|x| x.trim().to_string())
                        .filter(|x| !x.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut comp = Component {
            id,
            label: m.get("label").cloned().unwrap_or_default(),
            default: cbool("default", true)?,
            files: list("files"),
            depends: list("depends"),
            localized: BTreeMap::new(),
        };
        for (k, v) in m {
            if let Some(key) = localized_key(k, &["label"])? {
                comp.localized.insert(key, v.clone());
            }
        }
        cfg.components.push(comp);
    }
    if cfg.program_name.is_empty() {
        return Err(ConfigError("program_name must not be empty".to_string()));
    }
    if cfg.exe_name.is_empty() {
        return Err(ConfigError("exe_name must not be empty".to_string()));
    }
    Ok(cfg)
}

/// `base.<lang>` for one of `bases` -> `(base, normalized lang)`; other
/// keys -> `None`. An unknown language on a known base is an error.
fn localized_key(k: &str, bases: &[&str]) -> Result<Option<(String, String)>, ConfigError> {
    let Some((base, lang)) = k.split_once('.') else {
        return Ok(None);
    };
    if !bases.contains(&base) {
        return Ok(None);
    }
    match i18n::normalize(lang) {
        Some(l) => Ok(Some((base.to_string(), l.to_string()))),
        None => Err(ConfigError(format!("unsupported language in key {k}"))),
    }
}

// ---------------------------------------------------------------- scope

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    User,
    System,
}

impl Scope {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "user" | "per-user" | "peruser" => Some(Scope::User),
            "system" | "system-wide" | "machine" | "all-users" => Some(Scope::System),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Scope::User => "user",
            Scope::System => "system",
        }
    }
    pub fn needs_elevation(&self) -> bool {
        matches!(self, Scope::System)
    }
}

/// Resolve the install directory. Pure: bases are passed in so it is
/// host-testable. Per-user default appends `Programs\<dir_name>`;
/// system default is `<ProgramFiles>\<dir_name>`. `dir_name` is the
/// config's `install_dir_name` (or program name when unset).
pub fn resolve_install_dir(
    scope: Scope,
    dir_name: &str,
    local_app_data: &Path,
    program_files: &Path,
    custom: Option<&Path>,
) -> PathBuf {
    if let Some(c) = custom {
        if !c.as_os_str().is_empty() {
            return c.to_path_buf();
        }
    }
    match scope {
        Scope::User => local_app_data.join("Programs").join(dir_name),
        Scope::System => program_files.join(dir_name),
    }
}

// ---------------------------------------------------------------- archive

/// Archive v1 (store-only, pre-0.3): u32 count; per file: u16 path-len,
/// path bytes (UTF-8, '/' separators), u64 data-len, data bytes.
pub fn pack_archive(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (path, data) in entries {
        let p = path.as_bytes();
        out.extend_from_slice(&(p.len() as u16).to_le_bytes());
        out.extend_from_slice(p);
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

pub const ARCHIVE_V2_MAGIC: &[u8; 4] = b"CRA2";

/// Archive v2 (0.3+): magic "CRA2", u32 count; per file: u16 path-len,
/// path bytes, u8 flag (0 = stored, 1 = deflated), u64 original-len,
/// u64 stored-len, stored bytes. An entry is deflated only when
/// `compression` asks for it AND the deflated form is smaller.
pub fn pack_archive_v2(entries: &[(String, Vec<u8>)], compression: Compression) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(ARCHIVE_V2_MAGIC);
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (path, data) in entries {
        let p = path.as_bytes();
        out.extend_from_slice(&(p.len() as u16).to_le_bytes());
        out.extend_from_slice(p);
        let (flag, stored): (u8, Vec<u8>) = if compression == Compression::Deflate {
            let d = deflate::deflate(data);
            if d.len() < data.len() {
                (1, d)
            } else {
                (0, data.clone())
            }
        } else {
            (0, data.clone())
        };
        out.push(flag);
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(&(stored.len() as u64).to_le_bytes());
        out.extend_from_slice(&stored);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveError(pub String);
impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "payload archive error: {}", self.0)
    }
}
impl std::error::Error for ArchiveError {}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ArchiveError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| ArchiveError("overflow".into()))?;
        if end > self.buf.len() {
            return Err(ArchiveError("truncated archive".into()));
        }
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, ArchiveError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, ArchiveError> {
        Ok(u32::from_le_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| ArchiveError("bad u32".into()))?,
        ))
    }
    fn u16(&mut self) -> Result<u16, ArchiveError> {
        Ok(u16::from_le_bytes(
            self.take(2)?
                .try_into()
                .map_err(|_| ArchiveError("bad u16".into()))?,
        ))
    }
    fn u64(&mut self) -> Result<u64, ArchiveError> {
        Ok(u64::from_le_bytes(
            self.take(8)?
                .try_into()
                .map_err(|_| ArchiveError("bad u64".into()))?,
        ))
    }
}

fn check_path(path: &str) -> Result<(), ArchiveError> {
    if path.contains("..") || path.starts_with('/') || path.starts_with('\\') {
        return Err(ArchiveError(format!("unsafe payload path: {path}")));
    }
    Ok(())
}

/// Unpack either archive version; v1 blobs (no magic) still unpack.
pub fn unpack_archive(blob: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ArchiveError> {
    if blob.starts_with(ARCHIVE_V2_MAGIC) {
        return unpack_archive_v2(blob);
    }
    let mut r = Reader { buf: blob, pos: 0 };
    let count = r.u32()?;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let plen = r.u16()? as usize;
        let pbytes = r.take(plen)?;
        let path = String::from_utf8(pbytes.to_vec())
            .map_err(|_| ArchiveError("path not UTF-8".into()))?;
        check_path(&path)?;
        let dlen = r.u64()? as usize;
        let data = r.take(dlen)?.to_vec();
        out.push((path, data));
    }
    Ok(out)
}

fn unpack_archive_v2(blob: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ArchiveError> {
    let mut r = Reader { buf: blob, pos: 4 };
    let count = r.u32()?;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let plen = r.u16()? as usize;
        let pbytes = r.take(plen)?;
        let path = String::from_utf8(pbytes.to_vec())
            .map_err(|_| ArchiveError("path not UTF-8".into()))?;
        check_path(&path)?;
        let flag = r.u8()?;
        let orig_len = r.u64()? as usize;
        let stored_len = r.u64()? as usize;
        let stored = r.take(stored_len)?.to_vec();
        let data = match flag {
            0 => {
                if stored.len() != orig_len {
                    return Err(ArchiveError("stored entry length mismatch".into()));
                }
                stored
            }
            1 => {
                let d = deflate::inflate_limited(&stored, orig_len)
                    .map_err(|e| ArchiveError(format!("inflate {path}: {e}")))?;
                if d.len() != orig_len {
                    return Err(ArchiveError("inflated entry length mismatch".into()));
                }
                d
            }
            _ => return Err(ArchiveError(format!("bad entry flag {flag}"))),
        };
        out.push((path, data));
    }
    Ok(out)
}

// ---------------------------------------------------------------- json

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn json_bool(b: bool) -> &'static str {
    if b {
        "true"
    } else {
        "false"
    }
}

/// One association record as a JSON object (shared by `install.json`
/// and the uninstall plan JSON).
pub fn association_record_json(r: &AssociationRecord) -> String {
    let nullable = |o: &Option<String>| match o {
        Some(p) => format!("\"{}\"", json_escape(p)),
        None => "null".to_string(),
    };
    let verbs: Vec<String> = r
        .verbs
        .iter()
        .map(|v| {
            format!(
                "{{\"name\": \"{}\", \"created\": {}, \"was_default\": {}}}",
                json_escape(&v.name),
                json_bool(v.created),
                json_bool(v.was_default)
            )
        })
        .collect();
    format!(
        "{{\"extension\": \"{}\", \"prog_id\": \"{}\", \"previous_default\": {}, \"created_progid\": {}, \"previous_shell_default\": {}, \"verbs\": [{}]}}",
        json_escape(&r.extension),
        json_escape(&r.prog_id),
        nullable(&r.previous_default),
        json_bool(r.created_progid),
        nullable(&r.previous_shell_default),
        verbs.join(", ")
    )
}

/// The `install.json` written into the target directory. The installed
/// app reads the tray / minimized / autostart choices here at startup;
/// the uninstaller reads the file list and shortcut names here.
pub fn install_json(
    cfg: &InstallerConfig,
    opts: &install::InstallOptions,
    dir: &Path,
    files: &[String],
    associations: &[AssociationRecord],
) -> String {
    install_json_lang(cfg, opts, dir, files, associations, None)
}

/// [`install_json`] plus the installer language (v0.10.0), which the
/// uninstaller uses for its prompts.
pub fn install_json_lang(
    cfg: &InstallerConfig,
    opts: &install::InstallOptions,
    dir: &Path,
    files: &[String],
    associations: &[AssociationRecord],
    language: Option<&str>,
) -> String {
    let files_json: Vec<String> = files
        .iter()
        .map(|f| format!("\"{}\"", json_escape(f)))
        .collect();
    let extras_json: Vec<String> = cfg
        .extra_shortcuts
        .iter()
        .map(|e| {
            format!(
                "{{\"exe\": \"{}\", \"name\": \"{}\", \"desktop\": {}, \"start_menu\": {}}}",
                json_escape(&e.exe),
                json_escape(&e.name),
                json_bool(e.desktop),
                json_bool(e.start_menu)
            )
        })
        .collect();
    let assocs_json: Vec<String> = associations.iter().map(association_record_json).collect();
    let comps_json: Vec<String> = resolve_components(cfg, opts.components.as_deref())
        .unwrap_or_default()
        .iter()
        .map(|c| format!("\"{}\"", json_escape(c)))
        .collect();
    format!(
        "{{\n  \"program_name\": \"{}\",\n  \"language\": \"{}\",\n  \"version\": \"{}\",\n  \"installer_version\": \"{}\",\n  \"publisher\": \"{}\",\n  \"exe_name\": \"{}\",\n  \"scope\": \"{}\",\n  \"install_dir\": \"{}\",\n  \"desktop_shortcut\": {},\n  \"start_menu_shortcut\": {},\n  \"autostart\": {},\n  \"run_in_tray\": {},\n  \"start_minimized_to_tray\": {},\n  \"files\": [{}],\n  \"components\": [{}],\n  \"extra_shortcuts\": [{}],\n  \"associations\": [{}]\n}}\n",
        json_escape(&cfg.program_name),
        json_escape(language.unwrap_or("")),
        json_escape(&cfg.version),
        json_escape(env!("CARGO_PKG_VERSION")),
        json_escape(&cfg.publisher),
        json_escape(&cfg.exe_name),
        opts.scope.as_str(),
        json_escape(&dir.to_string_lossy()),
        json_bool(opts.desktop_shortcut),
        json_bool(opts.start_menu_shortcut),
        json_bool(opts.autostart),
        json_bool(opts.run_in_tray),
        json_bool(opts.start_minimized),
        files_json.join(", "),
        comps_json.join(", "),
        extras_json.join(", "),
        assocs_json.join(", "),
    )
}

// ------------------------------------------------------- install plans

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutLocation {
    Desktop,
    StartMenu,
}

/// A shortcut as data — the platform layer turns these into `.lnk`
/// files on Windows; tests assert the plan without Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutSpec {
    /// Display name (the `.lnk` file is `<name>.lnk`).
    pub name: String,
    /// Target path relative to the install dir (an exe name).
    pub target_rel: String,
    pub location: ShortcutLocation,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    Sz(String),
    Dword(u32),
}

/// A registry write as data (root is "HKCU" or "HKLM").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryWrite {
    pub root: &'static str,
    pub key: String,
    pub name: String,
    pub value: RegValue,
}

// ------------------------------------------------------- registry model

/// A registry as operations: the install/uninstall logic reads and
/// writes through this trait so it is fully host-testable. The Windows
/// platform layer implements it over the real registry (`src/win.rs`);
/// tests use [`MemoryRegistry`].
pub trait RegistryStore {
    /// Current REG_SZ value, or `None` when the value/key is absent.
    fn get_sz(&self, root: &str, key: &str, name: &str) -> Option<String>;
    /// Current value with its type, or `None` when absent. Default reads
    /// SZ only; stores that model more types override this.
    fn get_value(&self, root: &str, key: &str, name: &str) -> Option<RegValue> {
        self.get_sz(root, key, name).map(RegValue::Sz)
    }
    fn key_exists(&self, root: &str, key: &str) -> bool;
    fn set_value(&mut self, root: &str, key: &str, name: &str, value: &RegValue);
    fn delete_value(&mut self, root: &str, key: &str, name: &str);
    /// Delete a key and everything under it.
    fn delete_tree(&mut self, root: &str, key: &str);
    /// Everything under `key` (inclusive), for journaling deletes so a
    /// failed operation can be rolled back. Default: the key-existence
    /// flag only (stores that can enumerate override this).
    fn snapshot_tree(&self, root: &str, key: &str) -> TreeSnapshot {
        TreeSnapshot {
            existed: self.key_exists(root, key),
            keys: Vec::new(),
            values: Vec::new(),
        }
    }
}

/// A point-in-time copy of a registry key's subtree, used to journal
/// `delete_tree` calls. `keys` lists existing subkey paths relative to the
/// snapshotted key ("" is the key itself); empty subkeys are informational
/// and are not recreated on restore. `values` lists every value as
/// (relative subkey, value name, value).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeSnapshot {
    pub existed: bool,
    pub keys: Vec<String>,
    pub values: Vec<(String, String, RegValue)>,
}

/// A [`RegistryStore`] wrapper that records the inverse of every mutation,
/// so a failed operation can be rolled back with
/// [`RegistryJournal::restore`]. Used by the transactional uninstall: if
/// anything fails after registry changes began, `restore()` puts the
/// registry back exactly as it was.
pub struct RegistryJournal<'a> {
    inner: &'a mut dyn RegistryStore,
    log: Vec<JournalEntry>,
}

enum JournalEntry {
    Write {
        root: String,
        key: String,
        name: String,
        old: Option<RegValue>,
    },
    Tree {
        root: String,
        key: String,
        snap: TreeSnapshot,
    },
}

impl<'a> RegistryJournal<'a> {
    pub fn new(inner: &'a mut dyn RegistryStore) -> Self {
        Self {
            inner,
            log: Vec::new(),
        }
    }
    /// Replay the inverse of every recorded mutation, newest first.
    pub fn restore(&mut self) {
        for e in self.log.drain(..).rev() {
            match e {
                JournalEntry::Write {
                    root,
                    key,
                    name,
                    old,
                } => match old {
                    Some(v) => self.inner.set_value(&root, &key, &name, &v),
                    None => self.inner.delete_value(&root, &key, &name),
                },
                JournalEntry::Tree { root, key, snap } => {
                    self.inner.delete_tree(&root, &key);
                    for (sub, name, val) in &snap.values {
                        let k = if sub.is_empty() {
                            key.clone()
                        } else {
                            format!("{key}\\{sub}")
                        };
                        self.inner.set_value(&root, &k, name, val);
                    }
                }
            }
        }
    }
}

impl RegistryStore for RegistryJournal<'_> {
    fn get_sz(&self, root: &str, key: &str, name: &str) -> Option<String> {
        self.inner.get_sz(root, key, name)
    }
    fn get_value(&self, root: &str, key: &str, name: &str) -> Option<RegValue> {
        self.inner.get_value(root, key, name)
    }
    fn key_exists(&self, root: &str, key: &str) -> bool {
        self.inner.key_exists(root, key)
    }
    fn snapshot_tree(&self, root: &str, key: &str) -> TreeSnapshot {
        self.inner.snapshot_tree(root, key)
    }
    fn set_value(&mut self, root: &str, key: &str, name: &str, value: &RegValue) {
        let old = self.inner.get_value(root, key, name);
        self.log.push(JournalEntry::Write {
            root: root.to_string(),
            key: key.to_string(),
            name: name.to_string(),
            old,
        });
        self.inner.set_value(root, key, name, value);
    }
    fn delete_value(&mut self, root: &str, key: &str, name: &str) {
        let old = self.inner.get_value(root, key, name);
        self.log.push(JournalEntry::Write {
            root: root.to_string(),
            key: key.to_string(),
            name: name.to_string(),
            old,
        });
        self.inner.delete_value(root, key, name);
    }
    fn delete_tree(&mut self, root: &str, key: &str) {
        let snap = self.inner.snapshot_tree(root, key);
        self.log.push(JournalEntry::Tree {
            root: root.to_string(),
            key: key.to_string(),
            snap,
        });
        self.inner.delete_tree(root, key);
    }
}

/// Run `steps` against `store` inside a [`RegistryJournal`]; on error the
/// registry is restored to its prior state and the error returned. This is
/// the transactional core of uninstall (and is unit-tested directly).
pub fn run_with_registry_rollback(
    store: &mut dyn RegistryStore,
    steps: impl FnOnce(&mut dyn RegistryStore) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut journal = RegistryJournal::new(store);
    let r = steps(&mut journal);
    if r.is_err() {
        journal.restore();
    }
    r
}

/// In-memory [`RegistryStore`] — the host model the tests drive.
#[derive(Debug, Default)]
pub struct MemoryRegistry {
    values: BTreeMap<(String, String, String), RegValue>,
    keys: std::collections::BTreeSet<(String, String)>,
}

impl MemoryRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    /// Test/inspection helper: is there any value under `key`?
    pub fn has_values_under(&self, root: &str, key: &str) -> bool {
        let prefix = format!("{key}\\");
        self.values
            .keys()
            .any(|(r, k, _)| r == root && (k == key || k.starts_with(&prefix)))
    }
}

impl RegistryStore for MemoryRegistry {
    fn get_sz(&self, root: &str, key: &str, name: &str) -> Option<String> {
        match self
            .values
            .get(&(root.to_string(), key.to_string(), name.to_string()))
        {
            Some(RegValue::Sz(s)) => Some(s.clone()),
            _ => None,
        }
    }
    fn key_exists(&self, root: &str, key: &str) -> bool {
        // Like the real registry: a key also exists when it only has
        // subkeys / values below it (e.g. `shell\edit` exists because
        // `shell\edit\command` carries a value).
        if self.keys.contains(&(root.to_string(), key.to_string())) {
            return true;
        }
        let prefix = format!("{key}\\");
        self.keys
            .iter()
            .any(|(r, k)| r == root && k.starts_with(&prefix))
            || self
                .values
                .keys()
                .any(|(r, k, _)| r == root && (k == key || k.starts_with(&prefix)))
    }
    fn set_value(&mut self, root: &str, key: &str, name: &str, value: &RegValue) {
        self.keys.insert((root.to_string(), key.to_string()));
        self.values.insert(
            (root.to_string(), key.to_string(), name.to_string()),
            value.clone(),
        );
    }
    fn delete_value(&mut self, root: &str, key: &str, name: &str) {
        self.values
            .remove(&(root.to_string(), key.to_string(), name.to_string()));
    }
    fn delete_tree(&mut self, root: &str, key: &str) {
        let prefix = format!("{key}\\");
        self.keys
            .retain(|(r, k)| !(r == root && (k == key || k.starts_with(&prefix))));
        self.values
            .retain(|(r, k, _), _| !(r == root && (k == key || k.starts_with(&prefix))));
    }
    fn get_value(&self, root: &str, key: &str, name: &str) -> Option<RegValue> {
        self.values
            .get(&(root.to_string(), key.to_string(), name.to_string()))
            .cloned()
    }
    fn snapshot_tree(&self, root: &str, key: &str) -> TreeSnapshot {
        let prefix = format!("{key}\\");
        let keys = self
            .keys
            .iter()
            .filter(|(r, k)| r == root && (k == key || k.starts_with(&prefix)))
            .map(|(_, k)| {
                if k == key {
                    String::new()
                } else {
                    k.strip_prefix(&prefix).unwrap_or(k).to_string()
                }
            })
            .collect();
        let values = self
            .values
            .iter()
            .filter(|((r, k, _), _)| r == root && (k == key || k.starts_with(&prefix)))
            .map(|((_, k, n), v)| {
                let sub = if k == key {
                    String::new()
                } else {
                    k.strip_prefix(&prefix).unwrap_or(k).to_string()
                };
                (sub, n.clone(), v.clone())
            })
            .collect();
        TreeSnapshot {
            existed: self.key_exists(root, key),
            keys,
            values,
        }
    }
}

// ------------------------------------------------------- file associations

/// A context verb resolved against a concrete install dir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbPlan {
    /// Verb id (`ProgId\shell\<name>`).
    pub name: String,
    pub label: String,
    /// Icon spec with the payload file expanded to its absolute path.
    pub icon: String,
    /// `"<abs target>" <command_args>`.
    pub command: String,
    /// True when this verb is the ProgId's default (double-click) verb.
    pub is_default: bool,
}

/// An association resolved against a concrete install dir: absolute
/// target, resolved icon spec and the full open command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociationPlan {
    pub extension: String,
    pub prog_id: String,
    pub description: String,
    /// Absolute path of the file that opens the document.
    pub target: String,
    /// Icon spec with the payload file expanded to its absolute path.
    pub icon: String,
    /// `"<abs target>" <command_args>`.
    pub command: String,
    /// Right-click verbs declared for this association's ProgId.
    pub verbs: Vec<VerbPlan>,
}

pub fn classes_ext_key(extension: &str) -> String {
    format!("Software\\Classes\\{extension}")
}

pub fn classes_progid_key(prog_id: &str) -> String {
    format!("Software\\Classes\\{prog_id}")
}

/// Join a payload-relative path onto the install dir (string form, for
/// registry values). Absolute inputs pass through unchanged.
fn abs_in_dir(dir: &Path, rel: &str) -> String {
    if rel.contains(':') || rel.starts_with('\\') {
        return rel.replace('/', "\\");
    }
    let base = dir.to_string_lossy();
    format!(
        "{}\\{}",
        base.trim_end_matches(['\\', '/']),
        rel.replace('/', "\\")
    )
}

/// Expand an icon spec: the file part of `"<file>,<index>"` (or a bare
/// file) becomes absolute when it names a payload-relative file.
fn resolve_icon(icon: &str, dir: &Path) -> String {
    let (file, index) = match icon.rfind(',') {
        Some(pos) => {
            let tail = &icon[pos + 1..];
            let digits = tail.strip_prefix('-').unwrap_or(tail);
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                (&icon[..pos], Some(tail))
            } else {
                (icon, None)
            }
        }
        None => (icon, None),
    };
    let abs = abs_in_dir(dir, file);
    match index {
        Some(i) => format!("{abs},{i}"),
        None => abs,
    }
}

/// Resolve a config's associations against an install dir.
pub fn association_plans(cfg: &InstallerConfig, dir: &Path) -> Vec<AssociationPlan> {
    cfg.file_associations
        .iter()
        .map(|a| {
            let target = abs_in_dir(dir, &a.target);
            let verbs = cfg
                .context_verbs
                .iter()
                .filter(|v| v.extension == a.extension)
                .map(|v| {
                    let vtarget = abs_in_dir(dir, &v.target);
                    VerbPlan {
                        name: v.name.clone(),
                        label: v.label.clone(),
                        command: format!("\"{vtarget}\" {}", v.command_args),
                        icon: resolve_icon(&v.icon, dir),
                        is_default: v.is_default,
                    }
                })
                .collect();
            AssociationPlan {
                extension: a.extension.clone(),
                prog_id: a.prog_id.clone(),
                description: a.description.clone(),
                command: format!("\"{target}\" {}", a.command_args),
                icon: resolve_icon(&a.icon, dir),
                target,
                verbs,
            }
        })
        .collect()
}

/// The registry writes one association produces, as plan data:
/// extension default → ProgId, OpenWithProgids listing, ProgId
/// description / DefaultIcon / shell\open\command. See the UserChoice
/// note on [`FileAssociation`] — these writes register the program;
/// they cannot override a user's protected default-handler choice.
pub fn association_registry_writes(
    root: &'static str,
    plans: &[AssociationPlan],
) -> Vec<RegistryWrite> {
    let mut out = Vec::new();
    for p in plans {
        let ext_key = classes_ext_key(&p.extension);
        let pid_key = classes_progid_key(&p.prog_id);
        let sz = |key: String, name: &str, value: &str| RegistryWrite {
            root,
            key,
            name: name.to_string(),
            value: RegValue::Sz(value.to_string()),
        };
        out.push(sz(ext_key.clone(), "", &p.prog_id));
        out.push(sz(format!("{ext_key}\\OpenWithProgids"), &p.prog_id, ""));
        out.push(sz(pid_key.clone(), "", &p.description));
        out.push(sz(format!("{pid_key}\\DefaultIcon"), "", &p.icon));
        out.push(sz(
            format!("{pid_key}\\shell\\open\\command"),
            "",
            &p.command,
        ));
        // Context verbs: ProgId\shell\<name> (label + Icon) and its
        // command; a default verb also sets ProgId\shell's default
        // value, which is what double-click dispatches to.
        for v in &p.verbs {
            let verb_key = format!("{pid_key}\\shell\\{}", v.name);
            out.push(sz(verb_key.clone(), "", &v.label));
            out.push(sz(verb_key.clone(), "Icon", &v.icon));
            out.push(sz(format!("{verb_key}\\command"), "", &v.command));
            if v.is_default {
                out.push(sz(format!("{pid_key}\\shell"), "", &v.name));
            }
        }
    }
    out
}

/// Every association target — and every context-verb target — must
/// name a payload file. Checked at plan time (install) and at pack
/// time, like other config errors.
pub fn validate_association_targets(
    cfg: &InstallerConfig,
    payload_files: &[String],
) -> Result<(), String> {
    for a in &cfg.file_associations {
        if !payload_files.iter().any(|f| f == &a.target) {
            return Err(format!(
                "file_association target {:?} (for {}) is not in the payload",
                a.target, a.extension
            ));
        }
    }
    for v in &cfg.context_verbs {
        if !payload_files.iter().any(|f| f == &v.target) {
            return Err(format!(
                "context_verb target {:?} (verb {:?} for {}) is not in the payload",
                v.target, v.name, v.extension
            ));
        }
    }
    Ok(())
}

/// What `install.json` records per context verb so uninstall can undo
/// exactly what install did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbRecord {
    pub name: String,
    /// True when the `shell\<name>` key did not exist before this
    /// install (we created it, so uninstall may delete the tree even
    /// if its content was edited afterwards).
    pub created: bool,
    /// True when this verb was installed as the ProgId's default verb.
    pub was_default: bool,
}

/// What `install.json` records per association so uninstall can undo
/// exactly what install did — and nothing anyone else did since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociationRecord {
    pub extension: String,
    pub prog_id: String,
    /// The extension key's default value before we wrote ours
    /// (`None` = there was none).
    pub previous_default: Option<String>,
    /// True when the ProgId key did not exist before this install
    /// (we created it, so uninstall may delete the whole tree).
    pub created_progid: bool,
    /// The ProgId `shell` key's default value before a default verb
    /// of ours overwrote it (`None` = there was none, i.e. the
    /// implicit `open`). Only meaningful when `verbs` contains a
    /// `was_default` verb.
    pub previous_shell_default: Option<String>,
    /// Context verbs installed with this association.
    pub verbs: Vec<VerbRecord>,
}

/// Capture the pre-install registry state for the config's
/// associations. Upgrade rule: when the extension's current default is
/// already OUR ProgId (a previous install of ours), the recorded
/// `previous_default` carries forward the ORIGINAL pre-first-install
/// value from the prior record — never our own ProgId.
pub fn capture_association_records(
    cfg: &InstallerConfig,
    root: &str,
    store: &dyn RegistryStore,
    prior: &[AssociationRecord],
) -> Vec<AssociationRecord> {
    cfg.file_associations
        .iter()
        .map(|a| {
            let cur = store.get_sz(root, &classes_ext_key(&a.extension), "");
            let pid_key = classes_progid_key(&a.prog_id);
            let prior_match = prior
                .iter()
                .find(|r| r.extension == a.extension && r.prog_id == a.prog_id);
            let previous_default = match prior_match {
                Some(p) if cur.as_deref() == Some(a.prog_id.as_str()) => p.previous_default.clone(),
                _ => cur,
            };
            let created_progid = if !store.key_exists(root, &pid_key) {
                true
            } else {
                prior_match.map(|p| p.created_progid).unwrap_or(false)
            };
            // Context verbs: a verb key that already exists is ours
            // when the prior record says so (upgrade) — never record
            // our own verb as pre-existing.
            let verbs: Vec<VerbRecord> = cfg
                .context_verbs
                .iter()
                .filter(|v| v.extension == a.extension)
                .map(|v| {
                    let verb_key = format!("{pid_key}\\shell\\{}", v.name);
                    let created = if !store.key_exists(root, &verb_key) {
                        true
                    } else {
                        prior_match
                            .and_then(|p| {
                                p.verbs
                                    .iter()
                                    .find(|pv| pv.name.eq_ignore_ascii_case(&v.name))
                            })
                            .map(|pv| pv.created)
                            .unwrap_or(false)
                    };
                    VerbRecord {
                        name: v.name.clone(),
                        created,
                        was_default: v.is_default,
                    }
                })
                .collect();
            // The ProgId shell default, captured only when this
            // install installs a default verb. Upgrade rule mirrors
            // previous_default: when the current shell default is
            // already OUR default verb, carry the ORIGINAL value.
            let default_verb = cfg
                .context_verbs
                .iter()
                .find(|v| v.extension == a.extension && v.is_default);
            let previous_shell_default = match default_verb {
                Some(dv) => {
                    let cur_shell = store.get_sz(root, &format!("{pid_key}\\shell"), "");
                    match prior_match {
                        Some(p) if cur_shell.as_deref() == Some(dv.name.as_str()) => {
                            p.previous_shell_default.clone()
                        }
                        _ => cur_shell,
                    }
                }
                None => prior_match.and_then(|p| p.previous_shell_default.clone()),
            };
            AssociationRecord {
                extension: a.extension.clone(),
                prog_id: a.prog_id.clone(),
                previous_default,
                created_progid,
                previous_shell_default,
                verbs,
            }
        })
        .collect()
}

/// Records for the no-registry-access path (host model without a
/// store): prior values carry forward by extension, the rest defaults.
pub fn synth_association_records(
    cfg: &InstallerConfig,
    prior: &[AssociationRecord],
) -> Vec<AssociationRecord> {
    cfg.file_associations
        .iter()
        .map(|a| {
            let p = prior.iter().find(|r| r.extension == a.extension);
            let verbs: Vec<VerbRecord> = cfg
                .context_verbs
                .iter()
                .filter(|v| v.extension == a.extension)
                .map(|v| {
                    let pv = p.and_then(|p| {
                        p.verbs
                            .iter()
                            .find(|pv| pv.name.eq_ignore_ascii_case(&v.name))
                    });
                    VerbRecord {
                        name: v.name.clone(),
                        created: pv.map(|pv| pv.created).unwrap_or(true),
                        was_default: v.is_default,
                    }
                })
                .collect();
            AssociationRecord {
                extension: a.extension.clone(),
                prog_id: a.prog_id.clone(),
                previous_default: p.and_then(|p| p.previous_default.clone()),
                created_progid: p.map(|p| p.created_progid).unwrap_or(true),
                previous_shell_default: p.and_then(|p| p.previous_shell_default.clone()),
                verbs,
            }
        })
        .collect()
}

/// Undo associations at uninstall, carefully:
/// - context verbs go first: each `shell\<name>` tree is removed when
///   its current command still matches what we wrote (or is gone);
///   a verb whose command someone changed since install is left alone
///   and logged, whoever created it.
///   When the removed verb was the ProgId's default, the recorded
///   previous shell default is restored — but only while the current
///   shell default is still our verb's name;
/// - the OpenWithProgids value is always ours → removed;
/// - the ProgId tree is removed only when we created it, or its current
///   content still matches what we wrote (recomputed from the config);
///   otherwise it is left in place and logged (verb cleanup above has
///   already run, and must not error when the tree then goes);
/// - the extension default is restored to the recorded previous value
///   (or our value deleted when there was none) — but only while the
///   current value is still ours; a default another program claimed
///   since install is left alone and logged.
///
/// Returns human-readable log lines.
pub fn remove_associations(
    cfg: &InstallerConfig,
    root: &str,
    dir: &Path,
    records: &[AssociationRecord],
    store: &mut dyn RegistryStore,
) -> Vec<String> {
    let plans = association_plans(cfg, dir);
    let mut logs = Vec::new();
    for rec in records {
        let ext_key = classes_ext_key(&rec.extension);
        let pid_key = classes_progid_key(&rec.prog_id);
        let plan = plans
            .iter()
            .find(|p| p.prog_id == rec.prog_id && p.extension == rec.extension);
        // Context verbs first (the ProgId handling below may delete
        // the whole tree; verb cleanup must already have run — and a
        // missing tree afterwards is fine, deletes are no-ops).
        // Removal rule: the tree goes when its current command still
        // matches what we wrote (or is gone entirely); a verb whose
        // command a third party changed since install is left alone
        // and logged, whoever created it. When the verb is no longer
        // in the config (no expected command), `created` decides.
        let mut removed_default_verb: Option<&VerbRecord> = None;
        for vrec in &rec.verbs {
            let verb_key = format!("{pid_key}\\shell\\{}", vrec.name);
            let expected_cmd = plan
                .and_then(|p| {
                    p.verbs
                        .iter()
                        .find(|v| v.name.eq_ignore_ascii_case(&vrec.name))
                })
                .map(|v| v.command.as_str());
            let cur_cmd = store.get_sz(root, &format!("{verb_key}\\command"), "");
            let remove = match (&cur_cmd, expected_cmd) {
                (Some(cur), Some(exp)) => cur.as_str() == exp,
                (Some(_), None) => vrec.created,
                (None, _) => true,
            };
            if remove {
                store.delete_tree(root, &verb_key);
                logs.push(format!(
                    "removed context verb {} ({})",
                    vrec.name, rec.extension
                ));
                if vrec.was_default {
                    removed_default_verb = Some(vrec);
                }
            } else {
                logs.push(format!(
                    "left context verb {} ({}) in place: its command changed since install",
                    vrec.name, rec.extension
                ));
            }
        }
        // Restore the ProgId's previous default verb when ours was
        // removed and the shell default is still ours.
        if let Some(dv) = removed_default_verb {
            let shell_key = format!("{pid_key}\\shell");
            let cur_shell = store.get_sz(root, &shell_key, "");
            if cur_shell.as_deref() == Some(dv.name.as_str()) {
                match &rec.previous_shell_default {
                    Some(prev) => {
                        store.set_value(root, &shell_key, "", &RegValue::Sz(prev.clone()));
                        logs.push(format!("restored {} default verb to {prev}", rec.prog_id));
                    }
                    None => {
                        store.delete_value(root, &shell_key, "");
                        logs.push(format!("restored {} default verb to open", rec.prog_id));
                    }
                }
            } else if cur_shell.is_some() {
                logs.push(format!(
                    "left {} default verb ({}) in place: changed since install",
                    rec.prog_id,
                    cur_shell.as_deref().unwrap_or("")
                ));
            }
        }
        store.delete_value(root, &format!("{ext_key}\\OpenWithProgids"), &rec.prog_id);
        let expected = plan;
        let content_matches = match expected {
            Some(p) => {
                store.get_sz(root, &pid_key, "").as_deref() == Some(p.description.as_str())
                    && store
                        .get_sz(root, &format!("{pid_key}\\DefaultIcon"), "")
                        .as_deref()
                        == Some(p.icon.as_str())
                    && store
                        .get_sz(root, &format!("{pid_key}\\shell\\open\\command"), "")
                        .as_deref()
                        == Some(p.command.as_str())
            }
            None => false,
        };
        if rec.created_progid || content_matches {
            store.delete_tree(root, &pid_key);
            logs.push(format!(
                "removed file association {} ({})",
                rec.extension, rec.prog_id
            ));
        } else {
            logs.push(format!(
                "left ProgId {} in place: its content changed since install",
                rec.prog_id
            ));
        }
        let cur = store.get_sz(root, &ext_key, "");
        match &rec.previous_default {
            Some(prev) => {
                if cur.as_deref() == Some(rec.prog_id.as_str()) {
                    store.set_value(root, &ext_key, "", &RegValue::Sz(prev.clone()));
                    logs.push(format!(
                        "restored {} default handler to {prev}",
                        rec.extension
                    ));
                } else if cur.as_deref() != Some(prev.as_str()) && cur.is_some() {
                    logs.push(format!(
                        "left {} default handler ({}) in place: changed since install",
                        rec.extension,
                        cur.as_deref().unwrap_or("")
                    ));
                }
            }
            None => {
                if cur.as_deref() == Some(rec.prog_id.as_str()) {
                    store.delete_value(root, &ext_key, "");
                } else if cur.is_some() {
                    logs.push(format!(
                        "left {} default handler ({}) in place: changed since install",
                        rec.extension,
                        cur.as_deref().unwrap_or("")
                    ));
                }
            }
        }
    }
    logs
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFile {
    pub rel: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    pub install_dir: PathBuf,
    pub files: Vec<PlanFile>,
    /// Selected component ids (from --components or config defaults).
    pub components: Vec<String>,
    pub total_bytes: u64,
    pub shortcuts: Vec<ShortcutSpec>,
    pub registry: Vec<RegistryWrite>,
    /// File associations resolved against the install dir (their
    /// registry writes are also in `registry`).
    pub associations: Vec<AssociationPlan>,
    /// (value name, command) for HKCU\...\Run, when autostart is on.
    pub run_entry: Option<(String, String)>,
    pub uninstall_key: String,
    pub registry_root: &'static str,
}

pub fn uninstall_key_path(program_name: &str) -> String {
    format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{program_name}")
}

/// Build the full install plan from config + options + payload blob.
/// Pure: no filesystem or platform calls.
pub fn build_install_plan(
    cfg: &InstallerConfig,
    opts: &install::InstallOptions,
    payload_blob: &[u8],
    local_app_data: &Path,
    program_files: &Path,
) -> Result<InstallPlan, ArchiveError> {
    let entries = unpack_archive(payload_blob)?;
    build_install_plan_from_entries(cfg, opts, &entries, local_app_data, program_files)
}

/// Use the same decoded files for planning and copying so setup does not
/// decompress a large bundle twice before the first measured write.
pub(crate) fn build_install_plan_from_entries(
    cfg: &InstallerConfig,
    opts: &install::InstallOptions,
    entries: &[(String, Vec<u8>)],
    local_app_data: &Path,
    program_files: &Path,
) -> Result<InstallPlan, ArchiveError> {
    let dir = resolve_install_dir(
        opts.scope,
        cfg.dir_name(),
        local_app_data,
        program_files,
        opts.custom_dir.as_deref(),
    );
    let payload_names: Vec<String> = entries
        .iter()
        .filter(|(rel, _)| !rel.starts_with(".crimson/"))
        .map(|(rel, _)| rel.clone())
        .collect();
    validate_components(cfg, &payload_names).map_err(ArchiveError)?;
    let selected = resolve_components(cfg, opts.components.as_deref()).map_err(ArchiveError)?;
    let mut files = Vec::new();
    let mut total: u64 = 0;
    for (rel, data) in entries {
        if rel.starts_with(".crimson/") {
            continue;
        }
        // Component-owned files install only when their component is
        // selected; everything else is implicit "core" and always installs.
        if let Some(owner) = component_owner(cfg, rel) {
            if !selected.iter().any(|s| s == owner) {
                continue;
            }
        }
        files.push(PlanFile {
            rel: rel.clone(),
            size: data.len() as u64,
        });
        total += data.len() as u64;
    }
    let mut shortcuts = Vec::new();
    if opts.desktop_shortcut {
        shortcuts.push(ShortcutSpec {
            name: cfg.program_name.clone(),
            target_rel: cfg.exe_name.clone(),
            location: ShortcutLocation::Desktop,
            description: cfg.tagline.clone(),
        });
    }
    if opts.start_menu_shortcut {
        shortcuts.push(ShortcutSpec {
            name: cfg.program_name.clone(),
            target_rel: cfg.exe_name.clone(),
            location: ShortcutLocation::StartMenu,
            description: cfg.tagline.clone(),
        });
        shortcuts.push(ShortcutSpec {
            name: format!("Uninstall {}", cfg.program_name),
            target_rel: "Uninstall.exe".to_string(),
            location: ShortcutLocation::StartMenu,
            description: "Uninstall".to_string(),
        });
    }
    for e in &cfg.extra_shortcuts {
        if e.desktop {
            shortcuts.push(ShortcutSpec {
                name: e.name.clone(),
                target_rel: e.exe.clone(),
                location: ShortcutLocation::Desktop,
                description: String::new(),
            });
        }
        if e.start_menu {
            shortcuts.push(ShortcutSpec {
                name: e.name.clone(),
                target_rel: e.exe.clone(),
                location: ShortcutLocation::StartMenu,
                description: String::new(),
            });
        }
    }
    let root: &'static str = if opts.scope == Scope::System {
        "HKLM"
    } else {
        "HKCU"
    };
    // Association targets must exist in the payload (config error,
    // surfaced at install / dry-run time like at pack time). With the
    // associations opted out, none are planned or validated — the
    // user declined them, and a config slip must not block the install.
    let associations = if opts.associate_files {
        let file_names: Vec<String> = files.iter().map(|f| f.rel.clone()).collect();
        validate_association_targets(cfg, &file_names).map_err(ArchiveError)?;
        association_plans(cfg, &dir)
    } else {
        Vec::new()
    };
    let key = uninstall_key_path(&cfg.program_name);
    let dir_s = dir.to_string_lossy().to_string();
    let sz = |name: &str, value: String| RegistryWrite {
        root,
        key: key.clone(),
        name: name.to_string(),
        value: RegValue::Sz(value),
    };
    let mut registry = vec![
        sz("DisplayName", cfg.program_name.clone()),
        sz("DisplayVersion", cfg.version.clone()),
        sz("Publisher", cfg.publisher.clone()),
        sz("InstallLocation", dir_s.clone()),
        sz(
            "DisplayIcon",
            dir.join(&cfg.exe_name).to_string_lossy().to_string(),
        ),
        sz(
            "UninstallString",
            format!(
                "\"{}\" --uninstall",
                dir.join("Uninstall.exe").to_string_lossy()
            ),
        ),
        sz(
            "QuietUninstallString",
            format!(
                "\"{}\" --uninstall --silent",
                dir.join("Uninstall.exe").to_string_lossy()
            ),
        ),
        RegistryWrite {
            root,
            key: key.clone(),
            name: "NoModify".to_string(),
            value: RegValue::Dword(1),
        },
        RegistryWrite {
            root,
            key,
            name: "NoRepair".to_string(),
            value: RegValue::Dword(1),
        },
    ];
    registry.extend(association_registry_writes(root, &associations));
    let run_entry = if opts.autostart {
        let exe = dir.join(&cfg.exe_name).to_string_lossy().to_string();
        let cmd = if opts.start_minimized {
            format!("\"{exe}\" --minimized")
        } else {
            format!("\"{exe}\"")
        };
        Some((cfg.program_name.clone(), cmd))
    } else {
        None
    };
    Ok(InstallPlan {
        uninstall_key: uninstall_key_path(&cfg.program_name),
        registry_root: root,
        install_dir: dir,
        files,
        components: selected,
        total_bytes: total,
        shortcuts,
        registry,
        associations,
        run_entry,
    })
}

pub fn install_plan_json(plan: &InstallPlan) -> String {
    let files: Vec<String> = plan
        .files
        .iter()
        .map(|f| {
            format!(
                "{{\"path\":\"{}\",\"size\":{}}}",
                json_escape(&f.rel),
                f.size
            )
        })
        .collect();
    let shortcuts: Vec<String> = plan
        .shortcuts
        .iter()
        .map(|s| {
            format!(
                "{{\"name\":\"{}\",\"target\":\"{}\",\"location\":\"{}\"}}",
                json_escape(&s.name),
                json_escape(&s.target_rel),
                match s.location {
                    ShortcutLocation::Desktop => "desktop",
                    ShortcutLocation::StartMenu => "start_menu",
                }
            )
        })
        .collect();
    let registry: Vec<String> = plan
        .registry
        .iter()
        .map(|r| {
            let v = match &r.value {
                RegValue::Sz(s) => format!("\"{}\"", json_escape(s)),
                RegValue::Dword(d) => d.to_string(),
            };
            format!(
                "{{\"root\":\"{}\",\"key\":\"{}\",\"name\":\"{}\",\"value\":{}}}",
                r.root,
                json_escape(&r.key),
                json_escape(&r.name),
                v
            )
        })
        .collect();
    let run = match &plan.run_entry {
        Some((n, c)) => format!(
            "{{\"key\":\"Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Run\",\"name\":\"{}\",\"value\":\"{}\"}}",
            json_escape(n),
            json_escape(c)
        ),
        None => "null".to_string(),
    };
    let associations: Vec<String> = plan
        .associations
        .iter()
        .map(|a| {
            let verbs: Vec<String> = a
                .verbs
                .iter()
                .map(|v| {
                    format!(
                        "{{\"name\":\"{}\",\"label\":\"{}\",\"icon\":\"{}\",\"command\":\"{}\",\"default\":{}}}",
                        json_escape(&v.name),
                        json_escape(&v.label),
                        json_escape(&v.icon),
                        json_escape(&v.command),
                        json_bool(v.is_default)
                    )
                })
                .collect();
            format!(
                "{{\"extension\":\"{}\",\"prog_id\":\"{}\",\"description\":\"{}\",\"target\":\"{}\",\"icon\":\"{}\",\"command\":\"{}\",\"verbs\":[{}]}}",
                json_escape(&a.extension),
                json_escape(&a.prog_id),
                json_escape(&a.description),
                json_escape(&a.target),
                json_escape(&a.icon),
                json_escape(&a.command),
                verbs.join(",")
            )
        })
        .collect();
    format!(
        "{{\"install_dir\":\"{}\",\"total_bytes\":{},\"files\":[{}],\"shortcuts\":[{}],\"registry\":[{}],\"run_entry\":{},\"associations\":[{}]}}",
        json_escape(&plan.install_dir.to_string_lossy()),
        plan.total_bytes,
        files.join(","),
        shortcuts.join(","),
        registry.join(","),
        run,
        associations.join(",")
    )
}

// ------------------------------------------------------- target checks

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetState {
    /// Does not exist, or exists but is empty.
    Fresh,
    /// Contains an install.json we wrote — upgrade in place.
    Ours,
    /// Exists, non-empty, not ours — needs an explicit overwrite decision.
    Foreign,
}

pub fn classify_target(dir: &Path) -> TargetState {
    if !dir.exists() {
        return TargetState::Fresh;
    }
    if dir.join("install.json").exists() {
        return TargetState::Ours;
    }
    match std::fs::read_dir(dir) {
        Ok(mut it) => {
            if it.next().is_none() {
                TargetState::Fresh
            } else {
                TargetState::Foreign
            }
        }
        Err(_) => TargetState::Foreign,
    }
}

/// Required free space: payload bytes with 10% headroom.
pub fn required_space(total_payload_bytes: u64) -> u64 {
    total_payload_bytes.saturating_mul(11).div_ceil(10)
}

/// Numeric-aware version comparison for the upgrade/downgrade guard:
/// dot-separated parts compare numerically where both sides parse as
/// integers (missing parts count as 0), otherwise lexically. `1.9` <
/// `1.10`, `2.0` == `2.0.0`.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let pa: Vec<&str> = a.trim().split('.').collect();
    let pb: Vec<&str> = b.trim().split('.').collect();
    let n = pa.len().max(pb.len());
    for i in 0..n {
        let x = pa.get(i).copied().unwrap_or("0");
        let y = pb.get(i).copied().unwrap_or("0");
        let ord = match (x.trim().parse::<u64>(), y.trim().parse::<u64>()) {
            (Ok(nx), Ok(ny)) => nx.cmp(&ny),
            _ => x.trim().cmp(y.trim()),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    Ordering::Equal
}

/// Warnings computed from a plan before anything touches the disk:
/// currently the classic 260-char MAX_PATH risk for the payload's
/// deepest files under a deep custom install dir.
pub fn long_path_warnings(plan: &InstallPlan) -> Vec<String> {
    let mut worst: Option<(usize, &str)> = None;
    for f in &plan.files {
        let len = plan
            .install_dir
            .join(&f.rel)
            .to_string_lossy()
            .chars()
            .count();
        if worst.map(|(l, _)| len > l).unwrap_or(true) {
            worst = Some((len, &f.rel));
        }
    }
    match worst {
        Some((len, rel)) if len > 260 => vec![format!(
            "long-path warning: {} lands at {} characters, past the classic 260-char MAX_PATH limit; prefer a shallower install folder (Windows' long-path opt-in also helps)",
            rel, len
        )],
        _ => Vec::new(),
    }
}

/// Pure disk-space verdict (the platform layer supplies the free value).
pub fn space_ok(total_payload_bytes: u64, free_bytes: u64) -> bool {
    free_bytes >= required_space(total_payload_bytes)
}

// ------------------------------------------------------- uninstall plan

mod uninstall_files;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledRecord {
    pub program_name: String,
    pub exe_name: String,
    pub install_dir: String,
    pub files: Vec<String>,
    /// Selected component ids at install time (v0.12.0+; empty before).
    pub components: Vec<String>,
    pub shortcut_names: Vec<String>,
    pub autostart: bool,
    pub associations: Vec<AssociationRecord>,
    /// Shortcut choices as written to install.json (records written
    /// before these fields existed parse as `false`).
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    /// The project version recorded at install time (`None` for
    /// records written before version tracking, or when empty).
    pub version: Option<String>,
    /// `user` or `system`, as written to install.json.
    pub scope: String,
    /// Installer language at install time (v0.10.0+; `None` before).
    pub language: Option<String>,
}

/// A string-or-null field of one of our JSON objects.
fn json_nullable_string(obj: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let at = obj.find(&needle)?;
    let rest = obj[at + needle.len()..].trim_start_matches([':', ' ', '\t', '\n', '\r']);
    if rest.starts_with('"') {
        json_string_field(obj, key)
    } else {
        None
    }
}

/// Parse the `verbs` array of objects out of one association object.
fn json_verb_records(obj: &str) -> Vec<VerbRecord> {
    let Some(at) = obj.find("\"verbs\"") else {
        return Vec::new();
    };
    let region = &obj[at..];
    let Some(open) = region.find('[') else {
        return Vec::new();
    };
    let region = &region[open + 1..];
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    let mut in_str = false;
    let mut esc = false;
    for (i, c) in region.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(s) = start.take() {
                        let vobj = &region[s..=i];
                        if let Some(name) = json_string_field(vobj, "name") {
                            out.push(VerbRecord {
                                name,
                                created: json_bool_field(vobj, "created"),
                                was_default: json_bool_field(vobj, "was_default"),
                            });
                        }
                    }
                }
            }
            ']' if depth == 0 => break,
            _ => {}
        }
    }
    out
}

/// Parse the `associations` array of objects out of install.json.
fn json_association_records(text: &str) -> Vec<AssociationRecord> {
    let Some(at) = text.find("\"associations\"") else {
        return Vec::new();
    };
    let region = &text[at..];
    let Some(open) = region.find('[') else {
        return Vec::new();
    };
    let region = &region[open + 1..];
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    let mut in_str = false;
    let mut esc = false;
    for (i, c) in region.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(s) = start.take() {
                        let obj = &region[s..=i];
                        let (Some(extension), Some(prog_id)) = (
                            json_string_field(obj, "extension"),
                            json_string_field(obj, "prog_id"),
                        ) else {
                            continue;
                        };
                        out.push(AssociationRecord {
                            extension,
                            prog_id,
                            // previous_* are strings or JSON null.
                            previous_default: json_nullable_string(obj, "previous_default"),
                            created_progid: json_bool_field(obj, "created_progid"),
                            previous_shell_default: json_nullable_string(
                                obj,
                                "previous_shell_default",
                            ),
                            verbs: json_verb_records(obj),
                        });
                    }
                }
            }
            ']' if depth == 0 => break,
            _ => {}
        }
    }
    out
}

fn json_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let at = text.find(&needle)?;
    let rest = &text[at + needle.len()..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = rest[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => return None,
            },
            c => out.push(c),
        }
    }
    None
}

fn json_string_array(text: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    let Some(at) = text.find(&needle) else {
        return Vec::new();
    };
    let rest = &text[at + needle.len()..];
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    let rest = &rest[open + 1..];
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut esc = false;
    for c in rest.chars() {
        if in_str {
            if esc {
                cur.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                out.push(std::mem::take(&mut cur));
                in_str = false;
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_str = true;
        } else if c == ']' {
            break;
        }
    }
    out
}

fn json_bool_field(text: &str, key: &str) -> bool {
    let needle = format!("\"{key}\"");
    let Some(at) = text.find(&needle) else {
        return false;
    };
    let rest = &text[at + needle.len()..];
    rest.trim_start_matches([':', ' ', '\t', '\n', '\r'])
        .starts_with("true")
}

/// Parse the install.json we wrote (hand parser; only our own fields).
pub fn parse_install_json(text: &str) -> Option<InstalledRecord> {
    let program_name = json_string_field(text, "program_name")?;
    let files = json_string_array(text, "files");
    let components = json_string_array(text, "components");
    let mut shortcut_names = vec![program_name.clone(), format!("Uninstall {program_name}")];
    // Extra shortcut names live in extra_shortcuts objects' "name" fields;
    // collect them with a scan of that array's region.
    if let Some(at) = text.find("\"extra_shortcuts\"") {
        let region = &text[at..];
        let mut rest = region;
        while let Some(p) = rest.find("\"name\"") {
            rest = &rest[p + 6..];
            // Extract the quoted value right after this "name":
            if let Some(q1) = rest.find('"') {
                let after = &rest[q1 + 1..];
                if let Some(q2) = after.find('"') {
                    let name = after[..q2].to_string();
                    if !name.is_empty() && !shortcut_names.contains(&name) {
                        shortcut_names.push(name);
                    }
                }
            }
        }
    }
    Some(InstalledRecord {
        components,
        program_name,
        exe_name: json_string_field(text, "exe_name").unwrap_or_default(),
        install_dir: json_string_field(text, "install_dir").unwrap_or_default(),
        files,
        shortcut_names,
        autostart: json_bool_field(text, "autostart"),
        associations: json_association_records(text),
        desktop_shortcut: json_bool_field(text, "desktop_shortcut"),
        start_menu_shortcut: json_bool_field(text, "start_menu_shortcut"),
        version: json_string_field(text, "version").filter(|v| !v.is_empty()),
        scope: json_string_field(text, "scope").unwrap_or_default(),
        language: json_string_field(text, "language").filter(|v| !v.is_empty()),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallPlan {
    pub install_dir: PathBuf,
    pub program_name: String,
    /// Relative payload files recorded in install.json.
    pub files: Vec<String>,
    /// `.lnk` names to remove (Desktop + Start Menu folder).
    pub shortcut_names: Vec<String>,
    pub registry_key: String,
    pub registry_root: &'static str,
    pub run_entry: Option<String>,
    pub associations: Vec<AssociationRecord>,
    pub has_record: bool,
}

/// Build the uninstall plan: what WILL be removed, from install.json
/// when present (exact), else from config (best effort).
pub fn build_uninstall_plan(
    cfg: &InstallerConfig,
    scope: Scope,
    local_app_data: &Path,
    program_files: &Path,
    custom_dir: Option<&Path>,
) -> UninstallPlan {
    let dir = resolve_install_dir(
        scope,
        cfg.dir_name(),
        local_app_data,
        program_files,
        custom_dir,
    );
    let root: &'static str = if scope == Scope::System {
        "HKLM"
    } else {
        "HKCU"
    };
    let record = uninstall_files::verified_record(cfg, &dir);
    match record {
        Some(rec) => UninstallPlan {
            install_dir: dir,
            program_name: rec.program_name.clone(),
            files: rec.files,
            shortcut_names: rec.shortcut_names,
            registry_key: uninstall_key_path(&rec.program_name),
            registry_root: if Scope::parse(&rec.scope) == Some(Scope::System) {
                "HKLM"
            } else {
                "HKCU"
            },
            run_entry: if rec.autostart {
                Some(rec.program_name.clone())
            } else {
                None
            },
            associations: rec.associations,
            has_record: true,
        },
        None => UninstallPlan {
            install_dir: dir,
            program_name: cfg.program_name.clone(),
            files: Vec::new(),
            shortcut_names: vec![
                cfg.program_name.clone(),
                format!("Uninstall {}", cfg.program_name),
            ],
            registry_key: uninstall_key_path(&cfg.program_name),
            registry_root: root,
            run_entry: None,
            // No record: best effort from the config — previous
            // defaults are unknown (null) and ProgId trees are only
            // removed when their content still matches what we write.
            associations: cfg
                .file_associations
                .iter()
                .map(|a| AssociationRecord {
                    extension: a.extension.clone(),
                    prog_id: a.prog_id.clone(),
                    previous_default: None,
                    created_progid: false,
                    previous_shell_default: None,
                    verbs: cfg
                        .context_verbs
                        .iter()
                        .filter(|v| v.extension == a.extension)
                        .map(|v| VerbRecord {
                            name: v.name.clone(),
                            created: false,
                            was_default: v.is_default,
                        })
                        .collect(),
                })
                .collect(),
            has_record: false,
        },
    }
}

/// Human-readable uninstall summary: what WILL and will NOT be removed.
pub fn uninstall_plan_text(plan: &UninstallPlan) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "Remove {}?\n\nWill be removed:\n",
        plan.program_name
    ));
    if plan.has_record {
        s.push_str(&format!(
            "  - {} installed files in {}, plus the installer record and uninstaller\n",
            plan.files.len(),
            plan.install_dir.display()
        ));
    } else {
        return format!(
            "Cannot verify the installed files in {}. Uninstall will not remove files or settings. Use the app's Setup to repair its installation first.\n",
            plan.install_dir.display()
        );
    }
    for n in &plan.shortcut_names {
        s.push_str(&format!("  - Shortcut \"{n}\"\n"));
    }
    s.push_str(&format!(
        "  - Apps & Features entry ({} \\ {})\n",
        plan.registry_root, plan.registry_key
    ));
    if let Some(name) = &plan.run_entry {
        s.push_str(&format!("  - Auto-start entry \"{name}\"\n"));
    }
    for a in &plan.associations {
        match &a.previous_default {
            Some(prev) => s.push_str(&format!(
                "  - File association {} ({}); the previous handler \"{}\" will be restored\n",
                a.extension, a.prog_id, prev
            )),
            None => s.push_str(&format!(
                "  - File association {} ({})\n",
                a.extension, a.prog_id
            )),
        }
        for v in &a.verbs {
            s.push_str(&format!(
                "  - Right-click verb \"{}\" on {} ({})\n",
                v.name, a.extension, a.prog_id
            ));
            if v.was_default {
                match &a.previous_shell_default {
                    Some(prev) => s.push_str(&format!(
                        "  - The default verb for {} will be restored to \"{}\"\n",
                        a.prog_id, prev
                    )),
                    None => s.push_str(&format!(
                        "  - The default verb for {} will be restored to \"open\"\n",
                        a.prog_id
                    )),
                }
            }
        }
    }
    s.push_str("\nWill NOT be removed:\n  - Files not listed as installed\n  - Your documents, settings, or data stored elsewhere\n");
    if !plan.associations.is_empty() {
        s.push_str("  - Any file association another program has claimed since install\n");
    }
    s
}

pub fn uninstall_plan_json(plan: &UninstallPlan) -> String {
    let files: Vec<String> = plan
        .files
        .iter()
        .map(|f| format!("\"{}\"", json_escape(f)))
        .collect();
    let shortcuts: Vec<String> = plan
        .shortcut_names
        .iter()
        .map(|f| format!("\"{}\"", json_escape(f)))
        .collect();
    let associations: Vec<String> = plan
        .associations
        .iter()
        .map(association_record_json)
        .collect();
    format!(
        "{{\"program_name\":\"{}\",\"install_dir\":\"{}\",\"file_count\":{},\"files\":[{}],\"shortcuts\":[{}],\"registry_key\":\"{} \\\\{}\",\"run_entry\":{},\"has_record\":{},\"associations\":[{}]}}",
        json_escape(&plan.program_name),
        json_escape(&plan.install_dir.to_string_lossy()),
        plan.files.len(),
        files.join(","),
        shortcuts.join(","),
        plan.registry_root,
        json_escape(&plan.registry_key),
        match &plan.run_entry {
            Some(n) => format!("\"{}\"", json_escape(n)),
            None => "null".to_string(),
        },
        json_bool(plan.has_record),
        associations.join(",")
    )
}
