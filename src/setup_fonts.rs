//! Process-private Windows fonts for Setup. Nothing is installed on the PC.

use std::ffi::c_void;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HANDLE, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    AddFontMemResourceEx, CreateFontW, DeleteObject, RemoveFontMemResourceEx, DEFAULT_CHARSET,
    HFONT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetDlgCtrlID, GetWindow, SendMessageW, GW_CHILD, GW_HWNDNEXT, WM_GETFONT, WM_SETFONT,
};

const BARLOW: &[u8] = include_bytes!("../assets/setup-fonts/BarlowSemiCondensed-SemiBold.ttf");
const SOURCE: &[u8] = include_bytes!("../assets/setup-fonts/SourceSans3-Regular.otf");
const SOURCE_SEMIBOLD: &[u8] = include_bytes!("../assets/setup-fonts/SourceSans3-Semibold.otf");

const SEGOE_UI: &str = "Segoe UI";
const BARLOW_FACE: &str = "Barlow Semi Condensed SemiBold";
const SOURCE_FACE: &str = "Source Sans 3";
const SOURCE_SEMIBOLD_FACE: &str = "Source Sans 3 Semibold";

/// In order: header, title, tagline, body, action.
pub(super) type Roles = [HFONT; 5];

pub(super) struct SetupFonts {
    pub(super) system: Roles,
    branded: Option<Roles>,
    resources: [HANDLE; 3],
}

impl SetupFonts {
    pub(super) unsafe fn load(dpi: u32) -> Self {
        let resources = [BARLOW, SOURCE, SOURCE_SEMIBOLD].map(|bytes| {
            // GDI copies the face into process-private storage; it does not
            // write to the system Fonts folder or broadcast a font change.
            let mut count = 0;
            AddFontMemResourceEx(
                bytes.as_ptr().cast::<c_void>(),
                bytes.len() as u32,
                null_mut(),
                std::ptr::addr_of_mut!(count),
            )
        });
        let (system, branded) = build_fonts(dpi, resources.iter().all(|h| !h.is_null()));
        Self {
            system,
            branded,
            resources,
        }
    }

    pub(super) unsafe fn rescale(&mut self, dpi: u32, controls: &[(HWND, RECT)]) {
        // Resize the instances, not the font resources. Keep each control's
        // existing role and script fallback (including a focused edit).
        let (system, branded) = build_fonts(dpi, self.branded.is_some());
        if system
            .iter()
            .chain(branded.iter().flatten())
            .any(|h| h.is_null())
        {
            delete_fonts(&system, &branded);
            return;
        }
        for &(child, _) in controls {
            let current = SendMessageW(child, WM_GETFONT, 0, 0) as HFONT;
            if current.is_null() {
                continue;
            }
            let next = self
                .system
                .iter()
                .position(|&h| h == current)
                .map(|i| system[i])
                .or_else(|| {
                    self.branded
                        .as_ref()?
                        .iter()
                        .position(|&h| h == current)
                        .map(|i| branded.as_ref().map_or(system[i], |f| f[i]))
                });
            if let Some(next) = next {
                SendMessageW(child, WM_SETFONT, next as usize, 0);
            }
        }
        delete_fonts(&self.system, &self.branded);
        self.system = system;
        self.branded = branded;
    }

    fn roles(&self, language: &str, high_contrast: bool) -> &Roles {
        // Setups can switch language without restarting. Keep Windows'
        // larger script coverage outside the included Latin typefaces.
        if !high_contrast && matches!(language, "en" | "es" | "fr" | "de" | "it" | "pt-BR") {
            self.branded.as_ref().unwrap_or(&self.system)
        } else {
            &self.system
        }
    }

    pub(super) unsafe fn apply(
        &self,
        hwnd: HWND,
        language: &str,
        high_contrast: bool,
        system_only: &[i32],
    ) {
        let Some(branded) = &self.branded else { return };
        let next = self.roles(language, high_contrast);
        let mut child = GetWindow(hwnd, GW_CHILD);
        while !child.is_null() {
            if !system_only.contains(&GetDlgCtrlID(child)) {
                let current = SendMessageW(child, WM_GETFONT, 0, 0) as HFONT;
                for (i, &desired) in next.iter().enumerate() {
                    if !current.is_null() && (current == self.system[i] || current == branded[i]) {
                        if current != desired && !desired.is_null() {
                            SendMessageW(child, WM_SETFONT, desired as usize, 1);
                        }
                        break;
                    }
                }
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
}

impl Drop for SetupFonts {
    fn drop(&mut self) {
        unsafe {
            delete_fonts(&self.system, &self.branded);
            for handle in self.resources {
                if !handle.is_null() {
                    RemoveFontMemResourceEx(handle);
                }
            }
        }
    }
}

unsafe fn delete_fonts(system: &Roles, branded: &Option<Roles>) {
    for font in system.iter().chain(branded.iter().flatten()) {
        if !font.is_null() {
            DeleteObject(*font);
        }
    }
}

unsafe fn build_fonts(dpi: u32, has_branded: bool) -> (Roles, Option<Roles>) {
    let system = [
        (14, 600, SEGOE_UI),
        (32, 700, SEGOE_UI),
        (11, 400, SEGOE_UI),
        (12, 400, SEGOE_UI),
        (15, 700, SEGOE_UI),
    ]
    .map(|(pt, weight, face)| font(dpi, pt, weight, face));
    let branded = has_branded.then(|| {
        [
            (14, 600, BARLOW_FACE),
            (32, 600, BARLOW_FACE),
            (11, 400, SOURCE_FACE),
            (12, 400, SOURCE_FACE),
            (15, 600, SOURCE_SEMIBOLD_FACE),
        ]
        .map(|(pt, weight, face)| font(dpi, pt, weight, face))
    });
    (system, branded)
}

unsafe fn font(dpi: u32, pt: i32, weight: i32, face: &str) -> HFONT {
    let name: Vec<u16> = face.encode_utf16().chain([0]).collect();
    // A negative height specifies the font's character height in pixels.
    CreateFontW(
        -((pt * dpi as i32) / 72),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        0,
        0,
        name.as_ptr(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, GetTextFaceW, SelectObject,
    };

    #[test]
    fn language_switch_updates_form_controls_but_not_path_fields() {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_CHILD, WS_OVERLAPPED,
        };

        unsafe {
            let mut fonts = SetupFonts::load(96);
            let child_class: Vec<u16> = "STATIC".encode_utf16().chain([0]).collect();
            let module = GetModuleHandleW(null_mut());
            let make = |parent, id, style| {
                CreateWindowExW(
                    0,
                    child_class.as_ptr(),
                    null_mut(),
                    style,
                    0,
                    0,
                    200,
                    50,
                    parent,
                    id as usize as *mut c_void,
                    module,
                    null_mut(),
                )
            };
            let root = make(null_mut(), 0, WS_OVERLAPPED);
            assert!(!root.is_null());
            let heading = make(root, 1, WS_CHILD);
            let path = make(root, 2, WS_CHILD);
            assert!(!heading.is_null() && !path.is_null());
            SendMessageW(heading, WM_SETFONT, fonts.system[0] as usize, 0);
            SendMessageW(path, WM_SETFONT, fonts.system[3] as usize, 0);
            for (language, contrast, should_use_brand) in [
                ("en", false, true),
                ("ja", false, false),
                ("de", false, true),
                ("de", true, false),
            ] {
                fonts.apply(root, language, contrast, &[2]);
                let wanted = if should_use_brand {
                    fonts.branded.as_ref().unwrap()[0]
                } else {
                    fonts.system[0]
                };
                assert_eq!(SendMessageW(heading, WM_GETFONT, 0, 0) as HFONT, wanted);
                assert_eq!(
                    SendMessageW(path, WM_GETFONT, 0, 0) as HFONT,
                    fonts.system[3]
                );
            }
            let controls = super::super::setup_layout::capture_children(root);
            fonts.apply(root, "en", false, &[2]);
            for dpi in [144, 192, 96] {
                fonts.rescale(dpi, &controls);
                assert_eq!(
                    SendMessageW(heading, WM_GETFONT, 0, 0) as HFONT,
                    fonts.roles("en", false)[0]
                );
                assert_eq!(
                    SendMessageW(path, WM_GETFONT, 0, 0) as HFONT,
                    fonts.system[3]
                );
            }
            DestroyWindow(root);
        }
    }

    #[test]
    fn windows_maps_private_faces_and_preserves_system_fallbacks() {
        unsafe {
            for dpi in [96, 144, 192] {
                let fonts = SetupFonts::load(dpi);
                let dc = CreateCompatibleDC(null_mut());
                assert!(!dc.is_null());
                for (language, contrast, expected) in [
                    (
                        "en",
                        false,
                        [
                            BARLOW_FACE,
                            BARLOW_FACE,
                            SOURCE_FACE,
                            SOURCE_FACE,
                            SOURCE_SEMIBOLD_FACE,
                        ],
                    ),
                    (
                        "de",
                        false,
                        [
                            BARLOW_FACE,
                            BARLOW_FACE,
                            SOURCE_FACE,
                            SOURCE_FACE,
                            SOURCE_SEMIBOLD_FACE,
                        ],
                    ),
                    ("ja", false, [SEGOE_UI; 5]),
                    ("ko", false, [SEGOE_UI; 5]),
                    ("zh-Hans", false, [SEGOE_UI; 5]),
                    ("ru", false, [SEGOE_UI; 5]),
                    ("en", true, [SEGOE_UI; 5]),
                ] {
                    for (&font, expected_face) in
                        fonts.roles(language, contrast).iter().zip(expected)
                    {
                        assert!(!font.is_null());
                        let old = SelectObject(dc, font);
                        let mut name = [0u16; 64];
                        let len = GetTextFaceW(dc, name.len() as i32, name.as_mut_ptr());
                        SelectObject(dc, old);
                        assert!(len > 0);
                        let end = name.iter().position(|&ch| ch == 0).unwrap_or(name.len());
                        assert_eq!(String::from_utf16_lossy(&name[..end]), expected_face);
                    }
                }
                DeleteDC(dc);
            }
        }
    }
}
