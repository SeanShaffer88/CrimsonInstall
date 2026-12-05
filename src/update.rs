//! Opt-in update channel. No network code runs unless the user passes
//! `update --manifest <url>` explicitly. HTTPS only; http:// is refused;
//! the downloaded payload is SHA-256 verified before it is used, and it
//! is never executed automatically — the user runs the new installer.

use std::io;
use std::path::{Path, PathBuf};

/// Release manifest fetched from the update URL: a flat JSON object
/// `{"version": "...", "url": "...", "sha256": "..."}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateManifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

fn json_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let at = text.find(&needle)?;
    let rest = text[at + needle.len()..].trim_start_matches([':', ' ', '\t', '\n', '\r']);
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

pub fn parse_update_manifest(text: &str) -> Result<UpdateManifest, String> {
    let version = json_string_field(text, "version").ok_or("manifest: missing version")?;
    let url = json_string_field(text, "url").ok_or("manifest: missing url")?;
    let sha256 = json_string_field(text, "sha256").ok_or("manifest: missing sha256")?;
    if !url.starts_with("https://") {
        return Err(format!("manifest url must be https://: {url}"));
    }
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("manifest: sha256 must be 64 hex chars".to_string());
    }
    Ok(UpdateManifest {
        version,
        url,
        sha256: sha256.to_ascii_lowercase(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateDecision {
    UpToDate,
    UpdateAvailable,
    Downgrade,
}

/// Compare the manifest version with the running installer's project
/// version. A downgrade is reported, never offered.
pub fn check_update(current_version: &str, manifest: &UpdateManifest) -> UpdateDecision {
    match crate::compare_versions(&manifest.version, current_version) {
        std::cmp::Ordering::Greater => UpdateDecision::UpdateAvailable,
        std::cmp::Ordering::Less => UpdateDecision::Downgrade,
        std::cmp::Ordering::Equal => UpdateDecision::UpToDate,
    }
}

/// Verify a downloaded payload against the manifest's SHA-256.
pub fn verify_payload(data: &[u8], manifest: &UpdateManifest) -> Result<(), String> {
    let got = crate::bundle::sha256_hex(data);
    if got == manifest.sha256 {
        Ok(())
    } else {
        Err(format!(
            "sha256 mismatch: expected {}, got {got}",
            manifest.sha256
        ))
    }
}

/// Full check-and-download flow with an injectable fetcher (host tests
/// pass a fake; the real one is HTTPS-only WinHTTP on Windows).
pub fn fetch_update(
    current_version: &str,
    manifest_url: &str,
    dest_dir: &Path,
    fetch: &dyn Fn(&str) -> io::Result<Vec<u8>>,
) -> Result<(UpdateDecision, Option<PathBuf>), String> {
    if !manifest_url.starts_with("https://") {
        return Err(format!(
            "update manifest url must be https://: {manifest_url}"
        ));
    }
    let body = fetch(manifest_url).map_err(|e| format!("fetch manifest: {e}"))?;
    let text = String::from_utf8_lossy(&body);
    let manifest = parse_update_manifest(&text)?;
    let decision = check_update(current_version, &manifest);
    if decision != UpdateDecision::UpdateAvailable {
        return Ok((decision, None));
    }
    let bytes = fetch(&manifest.url).map_err(|e| format!("fetch payload: {e}"))?;
    verify_payload(&bytes, &manifest)?;
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let dest = dest_dir.join(format!("update-v{}.exe", manifest.version));
    std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
    Ok((decision, Some(dest)))
}

/// The real HTTPS fetcher. Windows: WinHTTP. Other hosts: unsupported
/// (the installer is Windows-only; the Linux CLI is pack/inspect only).
#[cfg(windows)]
pub fn fetch_https(url: &str) -> io::Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPTION_SECURITY_FLAGS, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let url_w = wide(url);
    let mut cracked: URL_COMPONENTS = unsafe { std::mem::zeroed() };
    cracked.dwStructSize = std::mem::size_of::<URL_COMPONENTS>() as u32;
    let ok = unsafe { WinHttpCrackUrl(url_w.as_ptr(), url.len() as u32, 0, &mut cracked) };
    if ok == 0 || cracked.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not an https url",
        ));
    }
    let session = unsafe {
        WinHttpOpen(
            wide("CrimsonInstall").as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(io::Error::last_os_error());
    }
    let cleanup = |session: HANDLE, conn: HANDLE, req: HANDLE| unsafe {
        if !req.is_null() {
            WinHttpCloseHandle(req);
        }
        if !conn.is_null() {
            WinHttpCloseHandle(conn);
        }
        if !session.is_null() {
            WinHttpCloseHandle(session);
        }
    };
    let host16: Vec<u16> = unsafe {
        std::slice::from_raw_parts(cracked.lpszHostName, cracked.dwHostNameLength as usize).to_vec()
    };
    let host = wide(&String::from_utf16_lossy(&host16));
    let conn = unsafe { WinHttpConnect(session, host.as_ptr(), cracked.nPort, 0) };
    if conn.is_null() {
        let e = io::Error::last_os_error();
        cleanup(session, std::ptr::null_mut(), std::ptr::null_mut());
        return Err(e);
    }
    let path16: Vec<u16> = unsafe {
        if cracked.lpszUrlPath.is_null() {
            wide("/")
        } else {
            std::slice::from_raw_parts(cracked.lpszUrlPath, cracked.dwUrlPathLength as usize)
                .to_vec()
        }
    };
    let req = unsafe {
        WinHttpOpenRequest(
            conn,
            wide("GET").as_ptr(),
            path16.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if req.is_null() {
        let e = io::Error::last_os_error();
        cleanup(session, conn, std::ptr::null_mut());
        return Err(e);
    }
    // Cert errors are NOT ignored by default. CRIMSON_INSECURE_TLS exists
    // only for local testing against a self-signed endpoint.
    if std::env::var_os("CRIMSON_INSECURE_TLS").is_some() {
        let flags: u32 = 0x00008000 | 0x00000200 | 0x00000100 | 0x00001000; // IGNORE_ALL_CERT_ERRORS etc.
        unsafe {
            let _ = WinHttpSetOption(
                req,
                WINHTTP_OPTION_SECURITY_FLAGS,
                &flags as *const u32 as *const _,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
    if unsafe { WinHttpSendRequest(req, std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, 0) } == 0 {
        let e = io::Error::last_os_error();
        cleanup(session, conn, req);
        return Err(e);
    }
    if unsafe { WinHttpReceiveResponse(req, std::ptr::null_mut()) } == 0 {
        let e = io::Error::last_os_error();
        cleanup(session, conn, req);
        return Err(e);
    }
    let mut status: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut _,
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if status != 200 {
        cleanup(session, conn, req);
        return Err(io::Error::other(format!("http status {status}")));
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let mut read: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(req, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut read)
        };
        if ok == 0 {
            let e = io::Error::last_os_error();
            cleanup(session, conn, req);
            return Err(e);
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
    }
    cleanup(session, conn, req);
    Ok(out)
}

#[cfg(not(windows))]
pub fn fetch_https(_url: &str) -> io::Result<Vec<u8>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "update channel is Windows-only",
    ))
}
