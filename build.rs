//! Build script: parses installer.toml (hand-written, no toml crate),
//! embeds the license text, packs payload/ into a length-prefixed archive
//! blob, generates config constants, and (on Windows targets) embeds the
//! application icon + Per-Monitor DPI v2 manifest via windres.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Flat keys plus `[[extra_shortcut]]` sections (returned as a list of
/// exe/name/desktop/start_menu tuples).
type ExtraShortcut = (String, String, bool, bool);

/// Raw `[[file_association]]` fields:
/// (extension, prog_id, description, target, icon, command_args);
/// empty string = unset (defaults are resolved in src/config.rs via
/// the library's `FileAssociation::resolve`).
type FileAssociation = (String, String, String, String, String, String);

/// Raw `[[context_verb]]` fields:
/// (extension, name, label, target, icon, command_args, default);
/// empty string = unset (defaults are resolved in src/config.rs via
/// the library's `ContextVerb::resolve`).
type ContextVerb = (String, String, String, String, String, String, bool);

fn parse_toml_full(
    text: &str,
) -> (
    BTreeMap<String, String>,
    Vec<ExtraShortcut>,
    Vec<FileAssociation>,
    Vec<ContextVerb>,
) {
    let mut map = BTreeMap::new();
    let mut extras: Vec<BTreeMap<String, String>> = Vec::new();
    let mut assocs: Vec<BTreeMap<String, String>> = Vec::new();
    let mut verbs: Vec<BTreeMap<String, String>> = Vec::new();
    let mut in_extra = false;
    let mut in_assoc = false;
    let mut in_verb = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[extra_shortcut]]" {
            extras.push(BTreeMap::new());
            in_extra = true;
            in_assoc = false;
            in_verb = false;
            continue;
        }
        if line == "[[file_association]]" {
            assocs.push(BTreeMap::new());
            in_assoc = true;
            in_extra = false;
            in_verb = false;
            continue;
        }
        if line == "[[context_verb]]" {
            verbs.push(BTreeMap::new());
            in_verb = true;
            in_extra = false;
            in_assoc = false;
            continue;
        }
        if line.starts_with('[') {
            in_extra = false;
            in_assoc = false;
            in_verb = false;
            continue;
        }
        if let Some(eq) = line.find('=') {
            let key = line[..eq].trim().to_string();
            let raw = line[eq + 1..].trim();
            let value = if raw.starts_with('"') {
                raw.trim_matches('"').to_string()
            } else {
                raw.split('#').next().unwrap_or("").trim().to_string()
            };
            if in_extra {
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
    }
    let tuples = extras
        .iter()
        .filter_map(|m| {
            let exe = m.get("exe")?.clone();
            let name = m
                .get("name")
                .cloned()
                .unwrap_or_else(|| exe.rsplit(['/', '\\']).next().unwrap_or(&exe).to_string());
            Some((
                exe,
                name,
                m.get("desktop").map(|v| v == "true").unwrap_or(false),
                m.get("start_menu").map(|v| v == "true").unwrap_or(true),
            ))
        })
        .collect();
    // Validate extensions the same way the library parser does
    // (normalize + reject bad/duplicate), failing the build loudly —
    // template mode never runs parse_config for its own config.
    let mut seen_exts: Vec<String> = Vec::new();
    let assoc_tuples = assocs
        .iter()
        .map(|m| {
            let get = |k: &str| m.get(k).cloned().unwrap_or_default();
            let ext_raw = get("extension");
            let body = ext_raw.trim().trim_start_matches('.').to_ascii_lowercase();
            assert!(
                !body.is_empty() && body.chars().all(|c| c.is_ascii_alphanumeric()),
                "installer.toml: bad file_association extension: {ext_raw:?}"
            );
            let ext = format!(".{body}");
            assert!(
                !seen_exts.contains(&ext),
                "installer.toml: duplicate file_association extension: {ext}"
            );
            seen_exts.push(ext);
            (
                ext_raw,
                get("prog_id"),
                get("description"),
                get("target"),
                get("icon"),
                get("command_args"),
            )
        })
        .collect();
    // Validate verbs the same way the library parser does (extension
    // must name a declared association, name sanitized + never the
    // reserved "open", no duplicate verb ids or two defaults for one
    // extension), failing the build loudly.
    let mut seen_verbs: Vec<(String, String)> = Vec::new();
    let mut seen_defaults: Vec<String> = Vec::new();
    let verb_tuples = verbs
        .iter()
        .map(|m| {
            let get = |k: &str| m.get(k).cloned().unwrap_or_default();
            let ext_raw = get("extension");
            let body = ext_raw.trim().trim_start_matches('.').to_ascii_lowercase();
            assert!(
                !body.is_empty() && body.chars().all(|c| c.is_ascii_alphanumeric()),
                "installer.toml: bad context_verb extension: {ext_raw:?}"
            );
            let ext = format!(".{body}");
            assert!(
                seen_exts.contains(&ext),
                "installer.toml: context_verb extension {ext} has no matching [[file_association]]"
            );
            let name_raw = get("name");
            let name: String = name_raw
                .trim()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .collect();
            assert!(
                !name.is_empty(),
                "installer.toml: bad context_verb name: {name_raw:?}"
            );
            assert!(
                !name.eq_ignore_ascii_case("open"),
                "installer.toml: context_verb name \"open\" is reserved"
            );
            assert!(
                !seen_verbs
                    .iter()
                    .any(|(e, n)| e == &ext && n.eq_ignore_ascii_case(&name)),
                "installer.toml: duplicate context_verb name {name:?} for extension {ext}"
            );
            seen_verbs.push((ext.clone(), name));
            let is_default = get("default") == "true";
            if is_default {
                assert!(
                    !seen_defaults.contains(&ext),
                    "installer.toml: more than one default context_verb for extension {ext}"
                );
                seen_defaults.push(ext);
            }
            (
                ext_raw,
                name_raw,
                get("label"),
                get("target"),
                get("icon"),
                get("command_args"),
                is_default,
            )
        })
        .collect();
    (map, tuples, assoc_tuples, verb_tuples)
}

fn rust_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn collect_payload(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    let mut entries: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            entries.push(e.path());
        }
    }
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_payload(&path, base, out);
        } else if let Ok(rel) = path.strip_prefix(base) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if let Ok(data) = fs::read(&path) {
                out.push((rel_str, data));
            }
        }
    }
}

fn pack(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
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

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string()));
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_else(|_| ".".to_string()));
    println!("cargo:rerun-if-changed=installer.toml");
    println!("cargo:rerun-if-changed=payload");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RC");

    let toml_text = fs::read_to_string(root.join("installer.toml")).unwrap_or_default();
    let (cfg, extra_shortcuts, file_associations, context_verbs) = parse_toml_full(&toml_text);
    let get = |k: &str, d: &str| cfg.get(k).cloned().unwrap_or_else(|| d.to_string());
    let get_bool = |k: &str| cfg.get(k).map(|v| v == "true").unwrap_or(false);
    let get_bool_d = |k: &str, d: bool| cfg.get(k).map(|v| v == "true").unwrap_or(d);

    let license_path = root.join(get("license_file", "license.txt"));
    let license = fs::read_to_string(&license_path).unwrap_or_default();
    println!("cargo:rerun-if-changed={}", license_path.display());

    let mut generated = String::new();
    generated.push_str("// @generated by build.rs from installer.toml - do not edit.\n");
    generated.push_str(&format!(
        "pub const PROGRAM_NAME: &str = {};\n",
        rust_str(&get("program_name", "SampleApp"))
    ));
    generated.push_str(&format!(
        "pub const VERSION: &str = {};\n",
        rust_str(&get("version", "1.0.0"))
    ));
    generated.push_str(&format!(
        "pub const TAGLINE: &str = {};\n",
        rust_str(&get("tagline", ""))
    ));
    generated.push_str(&format!(
        "pub const EXE_NAME: &str = {};\n",
        rust_str(&get("exe_name", "SampleApp.bat"))
    ));
    generated.push_str(&format!(
        "pub const PUBLISHER: &str = {};\n",
        rust_str(&get("publisher", "Sean Shaffer"))
    ));
    generated.push_str(&format!(
        "pub const DEFAULT_SCOPE: &str = {};\n",
        rust_str(&get("default_scope", "user"))
    ));
    generated.push_str(&format!(
        "pub const SHOW_AUTOSTART: bool = {};\n",
        get_bool("show_autostart")
    ));
    generated.push_str(&format!(
        "pub const SHOW_TRAY: bool = {};\n",
        get_bool("show_tray")
    ));
    generated.push_str(&format!(
        "pub const SHOW_MINIMIZED: bool = {};\n",
        get_bool("show_minimized")
    ));
    generated.push_str(&format!(
        "pub const LICENSE_TEXT: &str = {};\n",
        rust_str(&license)
    ));
    // v0.3.0 keys.
    generated.push_str(&format!(
        "pub const BUILT_BY: &str = {};\n",
        rust_str(&get("built_by", "Built by Sean Shaffer"))
    ));
    generated.push_str(&format!(
        "pub const WINDOW_TITLE: &str = {};\n",
        rust_str(&get("window_title", ""))
    ));
    generated.push_str(&format!(
        "pub const ICON_FILE: &str = {};\n",
        rust_str(&get("icon_file", ""))
    ));
    generated.push_str(&format!(
        "pub const INSTALL_DIR_NAME: &str = {};\n",
        rust_str(&get("install_dir_name", ""))
    ));
    generated.push_str(&format!(
        "pub const DEFAULT_DESKTOP: bool = {};\n",
        get_bool_d("default_desktop", true)
    ));
    generated.push_str(&format!(
        "pub const DEFAULT_START_MENU: bool = {};\n",
        get_bool_d("default_start_menu", true)
    ));
    generated.push_str(&format!(
        "pub const DEFAULT_ASSOCIATE: bool = {};\n",
        get_bool_d("default_associate", true)
    ));
    generated.push_str(&format!(
        "pub const DEFAULT_AUTOSTART: bool = {};\n",
        get_bool("default_autostart")
    ));
    generated.push_str(&format!(
        "pub const DEFAULT_TRAY: bool = {};\n",
        get_bool("default_tray")
    ));
    generated.push_str(&format!(
        "pub const DEFAULT_MINIMIZED: bool = {};\n",
        get_bool("default_minimized")
    ));
    generated.push_str(&format!(
        "pub const MIN_WINDOWS_BUILD: u32 = {};\n",
        get("min_windows_build", "0").parse::<u32>().unwrap_or(0)
    ));
    generated.push_str(&format!(
        "pub const SUCCESS_MESSAGE: &str = {};\n",
        rust_str(&get("success_message", ""))
    ));
    generated.push_str(&format!(
        "pub const FAILURE_MESSAGE: &str = {};\n",
        rust_str(&get("failure_message", ""))
    ));
    generated.push_str(&format!(
        "pub const COMPRESSION: &str = {};\n",
        rust_str(&get("compression", "store"))
    ));
    let extras_lit: Vec<String> = extra_shortcuts
        .iter()
        .map(|(exe, name, d, s)| format!("({}, {}, {}, {})", rust_str(exe), rust_str(name), d, s))
        .collect();
    generated.push_str(&format!(
        "pub const EXTRA_SHORTCUTS: &[(&str, &str, bool, bool)] = &[{}];\n",
        extras_lit.join(", ")
    ));
    let assocs_lit: Vec<String> = file_associations
        .iter()
        .map(|(e, p, d, t, i, a)| {
            format!(
                "({}, {}, {}, {}, {}, {})",
                rust_str(e),
                rust_str(p),
                rust_str(d),
                rust_str(t),
                rust_str(i),
                rust_str(a)
            )
        })
        .collect();
    generated.push_str(&format!(
        "pub const FILE_ASSOCIATIONS: &[(&str, &str, &str, &str, &str, &str)] = &[{}];\n",
        assocs_lit.join(", ")
    ));
    let verbs_lit: Vec<String> = context_verbs
        .iter()
        .map(|(e, n, l, t, i, a, d)| {
            format!(
                "({}, {}, {}, {}, {}, {}, {})",
                rust_str(e),
                rust_str(n),
                rust_str(l),
                rust_str(t),
                rust_str(i),
                rust_str(a),
                d
            )
        })
        .collect();
    generated.push_str(&format!(
        "pub const CONTEXT_VERBS: &[(&str, &str, &str, &str, &str, &str, bool)] = &[{}];\n",
        verbs_lit.join(", ")
    ));
    if !get("icon_file", "").is_empty() {
        println!("cargo:rerun-if-changed={}", get("icon_file", ""));
    }
    fs::write(out_dir.join("config.rs"), generated).expect("write config.rs");

    // Pack payload/
    let payload_dir = root.join("payload");
    let mut entries = Vec::new();
    if payload_dir.exists() {
        collect_payload(&payload_dir, &payload_dir, &mut entries);
    }
    fs::write(out_dir.join("payload.bin"), pack(&entries)).expect("write payload.bin");

    // Windows resources: icon + manifest (DPI v2, dark-mode friendly).
    let target = env::var("TARGET").unwrap_or_default();
    if target.contains("windows") {
        embed_windows_resources(
            &root,
            &out_dir,
            &get("program_name", "SampleApp"),
            &get("version", "1.0.0"),
            &get("publisher", "Sean Shaffer"),
            &get("icon_file", ""),
        );
    }
}

fn version_quad(version: &str) -> (u32, u32, u32, u32) {
    let mut parts = [0u32; 4];
    for (i, p) in version.split('.').take(4).enumerate() {
        parts[i] = p.parse::<u32>().unwrap_or(0);
    }
    (parts[0], parts[1], parts[2], parts[3])
}

fn rc_str(s: &str) -> String {
    // VERSIONINFO strings are quoted in the .rc; escape backslash/quote.
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn embed_windows_resources(
    root: &Path,
    out_dir: &Path,
    program_name: &str,
    version: &str,
    publisher: &str,
    icon_file: &str,
) {
    // icon_file (installer.toml) wins when set and present; the bundled
    // assets/icon.ico is the fallback.
    let custom_icon = if icon_file.is_empty() {
        None
    } else {
        let p = root.join(icon_file);
        if p.exists() {
            Some(p)
        } else {
            None
        }
    };
    let icon = custom_icon.unwrap_or_else(|| root.join("assets/icon.ico"));
    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" name="CrimsonInstall"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#;
    let manifest_path = out_dir.join("app.manifest");
    if fs::write(&manifest_path, manifest).is_err() {
        return;
    }
    // VERSIONINFO from installer.toml so Properties -> Details shows the
    // packaged program's identity (FileVersion padded to 4 parts).
    let (a, b, c, d) = version_quad(version);
    let versioninfo = format!(
        "1 VERSIONINFO\nFILEVERSION {a},{b},{c},{d}\nPRODUCTVERSION {a},{b},{c},{d}\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904b0\"\n    BEGIN\n      VALUE \"FileDescription\", \"{desc}\"\n      VALUE \"ProductName\", \"{prod}\"\n      VALUE \"FileVersion\", \"{ver}\"\n      VALUE \"ProductVersion\", \"{ver}\"\n      VALUE \"CompanyName\", \"{pubn}\"\n      VALUE \"OriginalFilename\", \"CrimsonInstall.exe\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x409, 1200\n  END\nEND\n",
        desc = rc_str(&format!("{program_name} Setup")),
        prod = rc_str(program_name),
        ver = rc_str(version),
        pubn = rc_str(publisher),
    );
    let rc = format!(
        "1 ICON \"{}\"\n1 24 \"{}\"\n{}",
        icon.to_string_lossy().replace('\\', "\\\\"),
        manifest_path.to_string_lossy().replace('\\', "\\\\"),
        versioninfo
    );
    let rc_path = out_dir.join("resources.rc");
    if fs::write(&rc_path, rc).is_err() {
        return;
    }
    // The Windows SDK writes an architecture-neutral .res. This also
    // works when x64 rc.exe builds resources for an ARM64 MSVC installer.
    if cfg!(windows) && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let res = out_dir.join("resources.res");
        let rc = env::var_os("RC").unwrap_or_else(|| "rc.exe".into());
        let status = std::process::Command::new(rc)
            .args(["/nologo", "/fo"])
            .arg(&res)
            .arg(&rc_path)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("cargo:rustc-link-arg-bin=crimsoninstall=/MANIFEST:NO");
            println!("cargo:rustc-link-arg-bin=crimsoninstall={}", res.display());
            return;
        }
    }
    let obj = out_dir.join("resources.o");
    // Pick a windres that emits COFF for the target arch. On Windows the
    // plain `windres` (x64) is wrong for aarch64; use llvm-windres from
    // rustup's llvm-tools when available, else skip resources with a
    // warning (the build still succeeds).
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let (windres, extra): (String, Vec<String>) = if cfg!(windows) {
        if arch == "aarch64" {
            let sysroot = std::process::Command::new("rustc")
                .args(["--print", "sysroot"])
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string());
            match sysroot {
                Some(root) => {
                    let exe = std::path::Path::new(&root)
                        .join("lib/rustlib/x86_64-pc-windows-msvc/bin/llvm-windres.exe");
                    if exe.exists() {
                        (
                            exe.to_string_lossy().into_owned(),
                            vec!["--target=aarch64-pc-windows-msvc".to_string()],
                        )
                    } else {
                        println!(
                            "cargo:warning=llvm-windres not found; arm64 resources not embedded"
                        );
                        return;
                    }
                }
                None => {
                    println!("cargo:warning=rustc sysroot unknown; arm64 resources not embedded");
                    return;
                }
            }
        } else {
            ("windres".to_string(), Vec::new())
        }
    } else if arch == "aarch64" {
        ("aarch64-w64-mingw32-windres".to_string(), Vec::new())
    } else {
        ("x86_64-w64-mingw32-windres".to_string(), Vec::new())
    };
    let status = std::process::Command::new(&windres)
        .args(&extra)
        .args([
            rc_path.to_string_lossy().as_ref(),
            "-O",
            "coff",
            "-o",
            obj.to_string_lossy().as_ref(),
        ])
        .status();
    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg={}", obj.display());
        }
        _ => {
            println!("cargo:warning=windres failed; icon/manifest not embedded");
        }
    }
}
