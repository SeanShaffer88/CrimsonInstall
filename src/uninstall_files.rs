//! Checks for the installed-file inventory used by Uninstall.

use crate::{parse_install_json, InstalledRecord, InstallerConfig, Scope};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const MAX_RECORD_BYTES: u64 = 16 * 1024 * 1024;

/// The record writer emits strings, booleans, null, arrays and objects.
/// Validate their delimiters before using the existing field reader. That
/// reader is intentionally permissive for settings and version lookups.
fn take_string(s: &str) -> Option<&str> {
    let s = s.strip_prefix('"')?;
    let mut input = s.char_indices();
    while let Some((index, c)) = input.next() {
        match c {
            '"' => return Some(&s[index + 1..]),
            '\\' => match input.next()?.1 {
                '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' => {}
                'u' => {
                    for _ in 0..4 {
                        if !input.next()?.1.is_ascii_hexdigit() {
                            return None;
                        }
                    }
                }
                _ => return None,
            },
            c if c < ' ' => return None,
            _ => {}
        }
    }
    None
}

fn decode_string(token: &str) -> Option<String> {
    let mut chars = token.strip_prefix('"')?.strip_suffix('"')?.chars();
    let mut decoded = String::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            decoded.push(c);
            continue;
        }
        decoded.push(match chars.next()? {
            '\\' => '\\',
            '"' => '"',
            '/' => '/',
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            'b' => '\u{0008}',
            'f' => '\u{000c}',
            // The writer emits normal Unicode characters directly.
            // Do not guess what manually escaped paths were meant to name.
            _ => return None,
        });
    }
    Some(decoded)
}

fn take_value(s: &str, depth: u8) -> Option<&str> {
    if depth >= 12 {
        return None;
    }
    let s = s.trim_start();
    match s.as_bytes().first()? {
        b'"' => take_string(s),
        b'{' | b'[' => {
            let object = s.starts_with('{');
            let end = if object { '}' } else { ']' };
            let mut tail = s[1..].trim_start();
            if let Some(rest) = tail.strip_prefix(end) {
                return Some(rest);
            }
            loop {
                if object {
                    tail = take_string(tail)?.trim_start().strip_prefix(':')?;
                }
                tail = take_value(tail, depth + 1)?.trim_start();
                if let Some(rest) = tail.strip_prefix(end) {
                    return Some(rest);
                }
                tail = tail.strip_prefix(',')?.trim_start();
            }
        }
        _ => ["true", "false", "null"]
            .iter()
            .find_map(|value| s.strip_prefix(value)),
    }
}

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT includes junctions and mount points.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Do not follow a link in the selected install directory or its ancestors.
/// The optional return distinguishes an absent file from an unsafe path.
pub(crate) fn regular_directory(dir: &Path) -> io::Result<()> {
    for ancestor in dir.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        let meta = fs::symlink_metadata(ancestor)?;
        if is_link(&meta) || !meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a regular directory: {}", ancestor.display()),
            ));
        }
    }
    Ok(())
}

pub(crate) fn local_relative_path(name: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.contains([':', '*', '?', '"', '<', '>', '|'])
            || part.chars().any(char::is_control)
        {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

pub(crate) fn verified_record(cfg: &InstallerConfig, dir: &Path) -> Option<InstalledRecord> {
    if !dir.is_absolute() || dir.file_name().is_none() {
        return None;
    }
    regular_directory(dir).ok()?;
    let marker = dir.join("install.json");
    let meta = fs::symlink_metadata(&marker).ok()?;
    if !meta.is_file() || is_link(&meta) || meta.len() > MAX_RECORD_BYTES {
        return None;
    }
    let mut text = String::new();
    fs::File::open(marker)
        .ok()?
        .take(MAX_RECORD_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    let text = text.trim();
    if text.len() as u64 > MAX_RECORD_BYTES
        || !text.starts_with('{')
        || !take_value(text, 0)?.trim().is_empty()
    {
        return None;
    }

    // Locate the actual top-level fields, not a like-named value or a
    // nested field. Reject duplicate keys and non-string file entries.
    let mut tail = text[1..].trim_start();
    let mut fields = BTreeMap::new();
    while !tail.starts_with('}') {
        let after_key = take_string(tail)?;
        let key = &tail[..tail.len() - after_key.len()];
        if key.contains('\\') {
            return None;
        }
        let value = after_key.trim_start().strip_prefix(':')?.trim_start();
        let after_value = take_value(value, 1)?;
        if fields
            .insert(key, &value[..value.len() - after_value.len()])
            .is_some()
        {
            return None;
        }
        tail = after_value.trim_start();
        if let Some(rest) = tail.strip_prefix(',') {
            tail = rest.trim_start();
        } else {
            break;
        }
    }

    let read = |key: &str| -> Option<String> {
        let quoted = format!("\"{key}\"");
        decode_string(fields.get(quoted.as_str())?)
    };
    let raw_files = fields.get("\"files\"")?;
    let mut entry = raw_files.strip_prefix('[')?.trim_start();
    let mut recorded_files = Vec::new();
    while !entry.starts_with(']') {
        let end = take_string(entry)?;
        let raw = &entry[..entry.len() - end.len()];
        recorded_files.push(decode_string(raw)?);
        let rest = end.trim_start();
        if rest.starts_with(']') {
            break;
        }
        entry = rest.strip_prefix(',')?.trim_start();
    }
    let mut record = parse_install_json(text)?;
    // Identity and payload paths always come from the actual top-level fields.
    record.program_name = read("program_name")?;
    record.exe_name = read("exe_name")?;
    record.install_dir = read("install_dir")?;
    record.scope = read("scope")?;
    record.files = recorded_files;
    let expected = local_relative_path(&cfg.exe_name)?;
    let recorded = Path::new(&record.install_dir);
    if !record.program_name.eq_ignore_ascii_case(&cfg.program_name)
        || !record.exe_name.eq_ignore_ascii_case(&cfg.exe_name)
        || Scope::parse(&record.scope).is_none()
        || !recorded.is_absolute()
        || fs::canonicalize(recorded).ok()? != fs::canonicalize(dir).ok()?
        || !record.files.iter().any(|f| {
            local_relative_path(f).is_some_and(|rel| {
                rel.to_string_lossy()
                    .eq_ignore_ascii_case(&expected.to_string_lossy())
            })
        })
        || record
            .files
            .iter()
            .any(|f| local_relative_path(f).is_none())
    {
        return None;
    }
    Some(record)
}

/// A file may have already been removed on an interrupted uninstall.
/// Validate every existing parent, and never descend into a reparse point.
pub(crate) fn regular_file(path: &Path) -> io::Result<bool> {
    if let Some(parent) = path.parent() {
        match regular_directory(parent) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !is_link(&meta) => Ok(true),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a regular file: {}", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}
