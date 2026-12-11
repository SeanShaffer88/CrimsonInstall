//! Windows platform helpers (windows-sys only): known folders, IShellLink
//! shortcut creation via COM vtables, registry (Run key + Apps & Features),
//! elevation check, ShellExecute helpers. No `unwrap`/`expect` in this file.

#![cfg(windows)]

use crate::{InstallerConfig, Scope};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows_sys::core::{GUID, HRESULT, PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HINSTANCE, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW,
    RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE,
    REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Programs, SHGetKnownFolderPath,
    ShellExecuteExW, ShellExecuteW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};

// windows-sys ships functions and constants but no COM interface method
// tables, so IShellLinkW / IPersistFile are hand-rolled vtables here (the
// same pattern SEAN's ChatJimmy Tray uses for Direct2D/DirectWrite).
const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const IID_ISHELL_LINK_W: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_IPERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

type ComPtr = *mut c_void;
type FnQueryInterface = unsafe extern "system" fn(ComPtr, *const GUID, *mut ComPtr) -> HRESULT;
type FnAddRef = unsafe extern "system" fn(ComPtr) -> u32;
type FnRelease = unsafe extern "system" fn(ComPtr) -> u32;
type FnSetPath = unsafe extern "system" fn(ComPtr, PCWSTR) -> HRESULT;
type FnSave = unsafe extern "system" fn(ComPtr, PCWSTR, i32) -> HRESULT;

#[repr(C)]
struct IShellLinkWVtbl {
    query_interface: FnQueryInterface,
    add_ref: FnAddRef,
    release: FnRelease,
    get_path: unsafe extern "system" fn(ComPtr, PWSTR, i32, *mut c_void, u32) -> HRESULT,
    get_id_list: unsafe extern "system" fn(ComPtr, *mut *mut c_void) -> HRESULT,
    set_id_list: unsafe extern "system" fn(ComPtr, *const c_void) -> HRESULT,
    get_description: unsafe extern "system" fn(ComPtr, PWSTR, i32) -> HRESULT,
    set_description: FnSetPath,
    get_working_directory: unsafe extern "system" fn(ComPtr, PWSTR, i32) -> HRESULT,
    set_working_directory: FnSetPath,
    get_arguments: unsafe extern "system" fn(ComPtr, PWSTR, i32) -> HRESULT,
    set_arguments: FnSetPath,
    get_hotkey: unsafe extern "system" fn(ComPtr, *mut u16) -> HRESULT,
    set_hotkey: unsafe extern "system" fn(ComPtr, u16) -> HRESULT,
    get_show_cmd: unsafe extern "system" fn(ComPtr, *mut i32) -> HRESULT,
    set_show_cmd: unsafe extern "system" fn(ComPtr, i32) -> HRESULT,
    get_icon_location: unsafe extern "system" fn(ComPtr, PWSTR, i32, *mut i32) -> HRESULT,
    set_icon_location: unsafe extern "system" fn(ComPtr, PCWSTR, i32) -> HRESULT,
    set_relative_path: unsafe extern "system" fn(ComPtr, PCWSTR, u32) -> HRESULT,
    resolve: unsafe extern "system" fn(ComPtr, HWND, u32) -> HRESULT,
    set_path: FnSetPath,
}

#[repr(C)]
struct IPersistFileVtbl {
    query_interface: FnQueryInterface,
    add_ref: FnAddRef,
    release: FnRelease,
    get_class_id: unsafe extern "system" fn(ComPtr, *mut GUID) -> HRESULT,
    is_dirty: unsafe extern "system" fn(ComPtr) -> HRESULT,
    load: unsafe extern "system" fn(ComPtr, PCWSTR, u32) -> HRESULT,
    save: FnSave,
    save_completed: unsafe extern "system" fn(ComPtr, PCWSTR) -> HRESULT,
    get_cur_file: unsafe extern "system" fn(ComPtr, *mut PWSTR) -> HRESULT,
}

#[repr(C)]
struct ComObject {
    lp_vtbl: *const c_void,
}

pub const FOLDERID_DESKTOP: u8 = 0;
pub const FOLDERID_PROGRAMS: u8 = 1;
pub const FOLDERID_COMMON_PROGRAMS: u8 = 2;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
pub fn wide_path(p: &Path) -> Vec<u16> {
    wide(&p.to_string_lossy())
}

pub fn known_folder_path(which: u8) -> Option<PathBuf> {
    let id: &GUID = match which {
        FOLDERID_DESKTOP => &FOLDERID_Desktop,
        FOLDERID_COMMON_PROGRAMS => &FOLDERID_CommonPrograms,
        _ => &FOLDERID_Programs,
    };
    unsafe {
        let mut out: PWSTR = std::ptr::null_mut();
        let hr: HRESULT = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut out);
        if hr < 0 || out.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *out.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(out, len);
        let s = String::from_utf16_lossy(slice);
        CoTaskMemFree(out as *const c_void);
        Some(PathBuf::from(s))
    }
}

/// Create a `.lnk` shortcut via IShellLinkW + IPersistFile COM vtables.
pub fn create_shortcut(
    link_path: &Path,
    target: &Path,
    workdir: &Path,
    description: &str,
) -> std::io::Result<()> {
    unsafe {
        let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut link: ComPtr = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_SHELL_LINK,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELL_LINK_W,
            &mut link as *mut ComPtr,
        );
        if hr < 0 || link.is_null() {
            return Err(std::io::Error::from_raw_os_error(hr));
        }
        let vtbl = &*((*(link as *const ComObject)).lp_vtbl as *const IShellLinkWVtbl);
        let target_w = wide_path(target);
        let work_w = wide_path(workdir);
        let desc_w = wide(description);
        (vtbl.set_path)(link, target_w.as_ptr());
        (vtbl.set_working_directory)(link, work_w.as_ptr());
        if !description.is_empty() {
            (vtbl.set_description)(link, desc_w.as_ptr());
        }
        // QueryInterface -> IPersistFile, then Save.
        let mut persist: ComPtr = std::ptr::null_mut();
        let qi = (vtbl.query_interface)(link, &IID_IPERSIST_FILE, &mut persist);
        let result = if qi >= 0 && !persist.is_null() {
            let link_w = wide_path(link_path);
            let pv = &*((*(persist as *const ComObject)).lp_vtbl as *const IPersistFileVtbl);
            let save_hr = (pv.save)(persist, link_w.as_ptr(), 1);
            (pv.release)(persist);
            save_hr
        } else {
            qi
        };
        (vtbl.release)(link);
        if result < 0 {
            return Err(std::io::Error::from_raw_os_error(result));
        }
        Ok(())
    }
}

fn set_sz(key_path: &str, root: HKEY, name: &str, value: &str) -> std::io::Result<()> {
    unsafe {
        let path_w = wide(key_path);
        let mut key: HKEY = std::ptr::null_mut();
        let st = RegCreateKeyExW(
            root,
            path_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        );
        if st != 0 {
            return Err(std::io::Error::from_raw_os_error(st as i32));
        }
        let name_w = wide(name);
        let val_w = wide(value);
        let bytes = std::slice::from_raw_parts(val_w.as_ptr() as *const u8, val_w.len() * 2);
        let st2 = RegSetValueExW(
            key,
            name_w.as_ptr(),
            0,
            REG_SZ,
            bytes.as_ptr(),
            bytes.len() as u32,
        );
        RegCloseKey(key);
        if st2 != 0 {
            return Err(std::io::Error::from_raw_os_error(st2 as i32));
        }
        Ok(())
    }
}

fn set_dword(key_path: &str, root: HKEY, name: &str, value: u32) -> std::io::Result<()> {
    unsafe {
        let path_w = wide(key_path);
        let mut key: HKEY = std::ptr::null_mut();
        let st = RegCreateKeyExW(
            root,
            path_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        );
        if st != 0 {
            return Err(std::io::Error::from_raw_os_error(st as i32));
        }
        let name_w = wide(name);
        let bytes = value.to_le_bytes();
        let st2 = RegSetValueExW(
            key,
            name_w.as_ptr(),
            0,
            REG_DWORD,
            bytes.as_ptr(),
            bytes.len() as u32,
        );
        RegCloseKey(key);
        if st2 != 0 {
            return Err(std::io::Error::from_raw_os_error(st2 as i32));
        }
        Ok(())
    }
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn set_run_value(program: &str, exe: &Path, minimized: bool) -> std::io::Result<()> {
    let val = if minimized {
        format!("\"{}\" --minimized", exe.to_string_lossy())
    } else {
        format!("\"{}\"", exe.to_string_lossy())
    };
    set_sz(RUN_KEY, HKEY_CURRENT_USER, program, &val)
}

pub fn delete_run_value(program: &str) -> std::io::Result<()> {
    unsafe {
        let path_w = wide(RUN_KEY);
        let mut key: HKEY = std::ptr::null_mut();
        let st = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        );
        if st != 0 {
            return Err(std::io::Error::from_raw_os_error(st as i32));
        }
        let name_w = wide(program);
        let st2 = RegDeleteValueW(key, name_w.as_ptr());
        RegCloseKey(key);
        if st2 != 0 {
            return Err(std::io::Error::from_raw_os_error(st2 as i32));
        }
        Ok(())
    }
}

fn uninstall_key(cfg: &InstallerConfig) -> String {
    format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
        cfg.program_name
    )
}

pub fn register_uninstall(cfg: &InstallerConfig, scope: Scope, dir: &Path) -> std::io::Result<()> {
    let root = if scope == Scope::System {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };
    let key = uninstall_key(cfg);
    set_sz(&key, root, "DisplayName", &cfg.program_name)?;
    set_sz(&key, root, "DisplayVersion", &cfg.version)?;
    set_sz(&key, root, "Publisher", &cfg.publisher)?;
    set_sz(&key, root, "InstallLocation", &dir.to_string_lossy())?;
    set_sz(
        &key,
        root,
        "DisplayIcon",
        &dir.join(&cfg.exe_name).to_string_lossy(),
    )?;
    set_sz(
        &key,
        root,
        "UninstallString",
        &format!(
            "\"{}\" --uninstall",
            dir.join("Uninstall.exe").to_string_lossy()
        ),
    )?;
    set_dword(&key, root, "NoModify", 1)?;
    set_dword(&key, root, "NoRepair", 1)?;
    Ok(())
}

pub fn unregister_uninstall(cfg: &InstallerConfig, scope: Scope) -> std::io::Result<()> {
    let root = if scope == Scope::System {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };
    let key_w = wide(&uninstall_key(cfg));
    unsafe {
        let st = RegDeleteKeyW(root, key_w.as_ptr());
        if st != 0 {
            return Err(std::io::Error::from_raw_os_error(st as i32));
        }
        Ok(())
    }
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut TOKEN_ELEVATION as *mut c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

/// ShellExecuteW wrapper. `verb` is "open" or "runas".
pub fn shell_execute(verb: &str, file: &Path, params: &str) -> bool {
    unsafe {
        let verb_w = wide(verb);
        let file_w = wide_path(file);
        let params_w = wide(params);
        let r = ShellExecuteW(
            std::ptr::null_mut::<HWND>() as HWND,
            verb_w.as_ptr(),
            file_w.as_ptr(),
            if params.is_empty() {
                std::ptr::null()
            } else {
                params_w.as_ptr()
            },
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        );
        (r as isize) > 32
    }
}

pub fn relaunch_elevated(params: &str) -> bool {
    match std::env::current_exe() {
        Ok(exe) => shell_execute("runas", &exe, params),
        Err(_) => false,
    }
}

/// Owns the elevated child's handle. Store its value as an integer so the
/// background waiter can take ownership without borrowing GUI state.
pub struct ElevatedInstaller(usize);

impl ElevatedInstaller {
    /// Shell execution success only means that the child started. The real
    /// install result is its exit status after its process is signaled.
    pub fn wait(self) -> Option<u32> {
        let handle = self.0 as HANDLE;
        let mut code = 0;
        unsafe {
            if WaitForSingleObject(handle, INFINITE) == WAIT_OBJECT_0
                && GetExitCodeProcess(handle, &mut code) != 0
            {
                Some(code)
            } else {
                None
            }
        }
    }
}

impl Drop for ElevatedInstaller {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0 as HANDLE) };
    }
}

/// Run the selected system install with UAC while keeping the wizard in the
/// original user's process. Never launch the installed app from this child.
pub fn start_elevated_installer(params: &str) -> Option<ElevatedInstaller> {
    let exe = std::env::current_exe().ok()?;
    let verb = wide("runas");
    let file = wide_path(&exe);
    let arguments = wide(params);
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = arguments.as_ptr();
        info.nShow = 1;
        if ShellExecuteExW(&mut info) != 0 && !info.hProcess.is_null() {
            Some(ElevatedInstaller(info.hProcess as usize))
        } else {
            None
        }
    }
}

pub fn open_with_default_app(file: &Path) -> bool {
    shell_execute("open", file, "")
}

/// Schedule a file for deletion at next reboot (used for Uninstall.exe,
/// which cannot delete itself while running).
pub fn schedule_self_delete(file: &Path) {
    unsafe {
        let w = wide_path(file);
        // MOVEFILE_DELAY_UNTIL_REBOOT = 0x4
        let _ = MoveFileExW(w.as_ptr(), std::ptr::null::<u16>(), 0x4);
    }
}

pub fn null_hinstance() -> HINSTANCE {
    std::ptr::null_mut()
}

// ------------------------------------------------------- v0.3.0 helpers

fn root_key(root: &str) -> HKEY {
    if root == "HKLM" {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    }
}

/// Generic registry SZ write by root name ("HKCU"/"HKLM") — the platform
/// side of the install plan's `RegistryWrite` entries.
pub fn set_registry_sz(root: &str, key: &str, name: &str, value: &str) -> std::io::Result<()> {
    set_sz(key, root_key(root), name, value)
}

pub fn set_registry_dword(root: &str, key: &str, name: &str, value: u32) -> std::io::Result<()> {
    set_dword(key, root_key(root), name, value)
}

/// Set the HKCU Run value from a fully-formed command string (plan form).
pub fn set_run_value_raw(name: &str, command: &str) -> std::io::Result<()> {
    set_sz(RUN_KEY, HKEY_CURRENT_USER, name, command)
}

// ------------------------------------------------------- v0.4.0 helpers

/// Read a REG_SZ value by root name; `None` when absent or not a
/// string. An empty `name` reads the key's default value.
pub fn get_registry_sz(root: &str, key: &str, name: &str) -> Option<String> {
    unsafe {
        let key_w = wide(key);
        let mut hkey: HKEY = std::ptr::null_mut();
        let st = RegOpenKeyExW(root_key(root), key_w.as_ptr(), 0, KEY_READ, &mut hkey);
        if st != 0 {
            return None;
        }
        let name_w = wide(name);
        let mut ty: u32 = 0;
        let mut len: u32 = 0;
        let st = RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut len,
        );
        if st != 0 || ty != REG_SZ || len == 0 {
            RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2) + 1];
        let mut len2 = (buf.len() * 2) as u32;
        let st = RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr() as *mut u8,
            &mut len2,
        );
        RegCloseKey(hkey);
        if st != 0 {
            return None;
        }
        let n = ((len2 as usize) / 2).min(buf.len());
        let s = String::from_utf16_lossy(&buf[..n]);
        Some(s.trim_end_matches('\0').to_string())
    }
}

pub fn registry_key_exists(root: &str, key: &str) -> bool {
    unsafe {
        let key_w = wide(key);
        let mut hkey: HKEY = std::ptr::null_mut();
        let st = RegOpenKeyExW(root_key(root), key_w.as_ptr(), 0, KEY_READ, &mut hkey);
        if st == 0 {
            RegCloseKey(hkey);
            true
        } else {
            false
        }
    }
}

pub fn delete_registry_value(root: &str, key: &str, name: &str) -> std::io::Result<()> {
    unsafe {
        let key_w = wide(key);
        let mut hkey: HKEY = std::ptr::null_mut();
        let st = RegOpenKeyExW(root_key(root), key_w.as_ptr(), 0, KEY_SET_VALUE, &mut hkey);
        if st != 0 {
            return Err(std::io::Error::from_raw_os_error(st as i32));
        }
        let name_w = wide(name);
        let st2 = RegDeleteValueW(hkey, name_w.as_ptr());
        RegCloseKey(hkey);
        if st2 != 0 {
            return Err(std::io::Error::from_raw_os_error(st2 as i32));
        }
        Ok(())
    }
}

/// Delete a key and all its subkeys (RegDeleteTreeW).
pub fn delete_registry_tree(root: &str, key: &str) -> std::io::Result<()> {
    let key_w = wide(key);
    unsafe {
        let st = RegDeleteTreeW(root_key(root), key_w.as_ptr());
        if st != 0 {
            return Err(std::io::Error::from_raw_os_error(st as i32));
        }
        Ok(())
    }
}

/// Read a value with its type: REG_SZ/REG_EXPAND_SZ -> Sz, REG_DWORD ->
/// Dword; absent or any other type -> None.
pub fn get_registry_value(root: &str, key: &str, name: &str) -> Option<crate::RegValue> {
    unsafe {
        let key_w = wide(key);
        let mut hkey: HKEY = std::ptr::null_mut();
        let st = RegOpenKeyExW(root_key(root), key_w.as_ptr(), 0, KEY_READ, &mut hkey);
        if st != 0 {
            return None;
        }
        let name_w = wide(name);
        let mut ty: u32 = 0;
        let mut len: u32 = 0;
        let st = RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut len,
        );
        if st != 0 {
            RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        let mut len2 = len;
        let st = RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut len2,
        );
        RegCloseKey(hkey);
        if st != 0 {
            return None;
        }
        match ty {
            REG_SZ | REG_EXPAND_SZ => {
                let n = ((len2 as usize) / 2).min(buf.len() / 2);
                let u16s: Vec<u16> = buf[..n * 2]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                Some(crate::RegValue::Sz(
                    String::from_utf16_lossy(&u16s)
                        .trim_end_matches('\0')
                        .to_string(),
                ))
            }
            REG_DWORD if buf.len() >= 4 => Some(crate::RegValue::Dword(u32::from_le_bytes([
                buf[0], buf[1], buf[2], buf[3],
            ]))),
            _ => None,
        }
    }
}

/// Recursively snapshot a key's subtree (subkey paths + values) so a
/// `delete_tree` can be journaled and rolled back. `None` when the key
/// cannot be opened.
pub fn snapshot_registry_tree(root: &str, key: &str) -> Option<crate::TreeSnapshot> {
    fn read_sz(data: &[u8]) -> crate::RegValue {
        let n = data.len() / 2;
        let u16s: Vec<u16> = data[..n * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        crate::RegValue::Sz(
            String::from_utf16_lossy(&u16s)
                .trim_end_matches('\0')
                .to_string(),
        )
    }
    fn rec(hkey: HKEY, rel: &str, out: &mut crate::TreeSnapshot) {
        unsafe {
            out.keys.push(rel.to_string());
            let mut idx: u32 = 0;
            loop {
                let mut name_buf = [0u16; 256];
                let mut name_len = name_buf.len() as u32;
                let mut ty: u32 = 0;
                let mut data_len: u32 = 0;
                let st = RegEnumValueW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null(),
                    &mut ty,
                    std::ptr::null_mut(),
                    &mut data_len,
                );
                if st != 0 {
                    break;
                }
                let name =
                    String::from_utf16_lossy(&name_buf[..(name_len as usize).min(name_buf.len())]);
                let mut data = vec![0u8; data_len as usize];
                let mut data_len2 = data_len;
                let mut ty2: u32 = 0;
                let mut name_len2 = name_buf.len() as u32;
                let st2 = RegEnumValueW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len2,
                    std::ptr::null(),
                    &mut ty2,
                    data.as_mut_ptr(),
                    &mut data_len2,
                );
                idx += 1;
                if st2 != 0 {
                    continue;
                }
                let val = match ty2 {
                    REG_SZ | REG_EXPAND_SZ => {
                        read_sz(&data[..(data_len2 as usize).min(data.len())])
                    }
                    REG_DWORD if data.len() >= 4 => crate::RegValue::Dword(u32::from_le_bytes([
                        data[0], data[1], data[2], data[3],
                    ])),
                    _ => continue,
                };
                out.values.push((rel.to_string(), name, val));
            }
            let mut kidx: u32 = 0;
            loop {
                let mut sub_buf = [0u16; 256];
                let mut sub_len = sub_buf.len() as u32;
                let st = RegEnumKeyExW(
                    hkey,
                    kidx,
                    sub_buf.as_mut_ptr(),
                    &mut sub_len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if st != 0 {
                    break;
                }
                kidx += 1;
                let sub =
                    String::from_utf16_lossy(&sub_buf[..(sub_len as usize).min(sub_buf.len())]);
                let rel_sub = if rel.is_empty() {
                    sub.clone()
                } else {
                    format!("{rel}\\{sub}")
                };
                let sub_w = wide(&sub);
                let mut sub_hkey: HKEY = std::ptr::null_mut();
                if RegOpenKeyExW(hkey, sub_w.as_ptr(), 0, KEY_READ, &mut sub_hkey) == 0 {
                    rec(sub_hkey, &rel_sub, out);
                    RegCloseKey(sub_hkey);
                }
            }
        }
    }
    unsafe {
        let key_w = wide(key);
        let mut hkey: HKEY = std::ptr::null_mut();
        let st = RegOpenKeyExW(root_key(root), key_w.as_ptr(), 0, KEY_READ, &mut hkey);
        if st != 0 {
            return None;
        }
        let mut snap = crate::TreeSnapshot {
            existed: true,
            keys: Vec::new(),
            values: Vec::new(),
        };
        rec(hkey, "", &mut snap);
        RegCloseKey(hkey);
        Some(snap)
    }
}

/// Tell Explorer the association landscape changed, so Open With /
/// icons refresh without a restart (SHCNE_ASSOCCHANGED).
pub fn assoc_changed() {
    use windows_sys::Win32::UI::Shell::SHChangeNotify;
    unsafe {
        // SHCNE_ASSOCCHANGED = 0x08000000, SHCNF_IDLIST = 0.
        SHChangeNotify(0x0800_0000, 0, std::ptr::null(), std::ptr::null());
    }
}

/// The real registry behind the [`crate::RegistryStore`] trait —
/// the platform side of the association capture/removal logic.
pub struct WinRegistry;

impl crate::RegistryStore for WinRegistry {
    fn get_sz(&self, root: &str, key: &str, name: &str) -> Option<String> {
        get_registry_sz(root, key, name)
    }
    fn get_value(&self, root: &str, key: &str, name: &str) -> Option<crate::RegValue> {
        get_registry_value(root, key, name)
    }
    fn snapshot_tree(&self, root: &str, key: &str) -> crate::TreeSnapshot {
        snapshot_registry_tree(root, key).unwrap_or_else(|| crate::TreeSnapshot {
            existed: registry_key_exists(root, key),
            keys: Vec::new(),
            values: Vec::new(),
        })
    }
    fn key_exists(&self, root: &str, key: &str) -> bool {
        registry_key_exists(root, key)
    }
    fn set_value(&mut self, root: &str, key: &str, name: &str, value: &crate::RegValue) {
        match value {
            crate::RegValue::Sz(v) => {
                let _ = set_registry_sz(root, key, name, v);
            }
            crate::RegValue::Dword(d) => {
                let _ = set_registry_dword(root, key, name, *d);
            }
        }
    }
    fn delete_value(&mut self, root: &str, key: &str, name: &str) {
        let _ = delete_registry_value(root, key, name);
    }
    fn delete_tree(&mut self, root: &str, key: &str) {
        let _ = delete_registry_tree(root, key);
    }
}

/// Running Windows build number (e.g. 22000 = Windows 11 21H2).
/// GetVersionExW is deprecated but functional; our manifest declares
/// the Windows 10/11 compatibility GUID, so it reports the true build.
pub fn windows_build() -> u32 {
    use windows_sys::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};
    unsafe {
        let mut info: OSVERSIONINFOW = std::mem::zeroed();
        info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        if GetVersionExW(&mut info) != 0 {
            info.dwBuildNumber
        } else {
            0
        }
    }
}

/// The Windows display language as an installer language code, when
/// the installer has a translation for it.
pub fn system_language() -> Option<&'static str> {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    crate::i18n::from_langid(unsafe { GetUserDefaultUILanguage() })
}

/// Free bytes on the volume that holds `path` (or its nearest ancestor).
pub fn free_space(path: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut p = path.to_path_buf();
    loop {
        let w = wide_path(&p);
        let mut free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                w.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok != 0 {
            return Some(free);
        }
        if !p.pop() {
            return None;
        }
    }
}

/// Put text on the clipboard (CF_UNICODETEXT) — used by "Copy log path".
pub fn set_clipboard_text(text: &str) -> bool {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        let wtext = wide(text);
        let bytes = wtext.len() * 2;
        let mut ok = false;
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !h.is_null() {
            let ptr = GlobalLock(h);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wtext.as_ptr() as *const u8, ptr as *mut u8, bytes);
                GlobalUnlock(h);
                let _ = EmptyClipboard();
                if !SetClipboardData(13, h).is_null() {
                    // CF_UNICODETEXT = 13; clipboard owns the memory now.
                    ok = true;
                }
            }
        }
        CloseClipboard();
        ok
    }
}

pub fn pcw(s: &[u16]) -> PCWSTR {
    s.as_ptr()
}

/// Ids of the processes (other than this one) whose executable lives in
/// `dir` — copies of the program that would block replacing its files.
pub fn processes_in_dir(dir: &Path) -> Vec<u32> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    let mut out = Vec::new();
    unsafe {
        let me = GetCurrentProcessId();
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e) != 0;
        while more {
            let pid = e.th32ProcessID;
            if pid != me && pid != 0 {
                if let Some(image) = process_image(pid) {
                    if crate::path_is_inside(dir, &image) {
                        out.push(pid);
                    }
                }
            }
            more = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

fn process_image(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

/// Ask each process to close (WM_CLOSE to its top-level windows), wait
/// up to `wait_ms` in total, then end any still running. Returns the ids
/// that could not be stopped.
pub fn close_processes(pids: &[u32], wait_ms: u32) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    unsafe extern "system" fn post_close(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let pids = &*(lparam as *const Vec<u32>);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pids.contains(&pid) {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        1
    }

    let list: Vec<u32> = pids.to_vec();
    let mut left = Vec::new();
    unsafe {
        EnumWindows(Some(post_close), &list as *const Vec<u32> as LPARAM);
        let start = std::time::Instant::now();
        for &pid in &list {
            let h = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
            if h.is_null() {
                continue; // already gone (or not ours to stop)
            }
            let spent = start.elapsed().as_millis() as u32;
            let mut gone = WaitForSingleObject(h, wait_ms.saturating_sub(spent)) == WAIT_OBJECT_0;
            if !gone {
                TerminateProcess(h, 1);
                gone = WaitForSingleObject(h, 3000) == WAIT_OBJECT_0;
            }
            CloseHandle(h);
            if !gone {
                left.push(pid);
            }
        }
    }
    left
}

/// Is `pid` a live process?
pub fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code);
        windows_sys::Win32::Foundation::CloseHandle(h);
        ok != 0 && code == 259 // STILL_ACTIVE
    }
}
