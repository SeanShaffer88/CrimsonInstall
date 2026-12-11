//! DPI geometry for the native Setup wizard. Layout is authored at 96 DPI.
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MapWindowPoints, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, GetWindow, GetWindowRect, GW_CHILD, GW_HWNDNEXT, WS_CAPTION, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU,
};

pub(super) const BASE_DPI: u32 = 96;
pub(super) const LOGICAL_WIDTH: i32 = 540;
pub(super) const LOGICAL_HEIGHT: i32 = 550;
pub(super) const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

pub(super) fn scale(value: i32, dpi: u32) -> i32 {
    // Position and size are always calculated from the original logical values.
    (value * dpi as i32 + 48) / 96
}

pub(super) unsafe fn capture_children(hwnd: HWND) -> Vec<(HWND, RECT)> {
    let mut children = Vec::new();
    let mut child = GetWindow(hwnd, GW_CHILD);
    while !child.is_null() {
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(child, &mut rect) != 0 {
            MapWindowPoints(
                null_mut(),
                hwnd,
                (&mut rect as *mut RECT).cast::<POINT>(),
                2,
            );
            children.push((child, rect));
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    children
}

fn fit_dpi(wanted: u32, available_width: i32, available_height: i32) -> u32 {
    let width_dpi = (available_width.max(1) as u32 * BASE_DPI) / LOGICAL_WIDTH as u32;
    let height_dpi = (available_height.max(1) as u32 * BASE_DPI) / LOGICAL_HEIGHT as u32;
    wanted.min(width_dpi).min(height_dpi).max(1)
}

pub(super) unsafe fn placement(
    current: RECT,
    suggested: Option<RECT>,
    requested: u32,
) -> (u32, RECT) {
    let target = suggested.unwrap_or(current);
    let dpi = if requested == 0 { BASE_DPI } else { requested };
    let mut frame: RECT = std::mem::zeroed();
    if AdjustWindowRectExForDpi(&mut frame, STYLE, 0, 0, dpi) == 0 {
        AdjustWindowRect(&mut frame, STYLE, 0);
    }
    let frame_w = frame.right - frame.left;
    let frame_h = frame.bottom - frame.top;
    let monitor = MonitorFromRect(&target, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..std::mem::zeroed()
    };
    let work = (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info.rcWork);
    let effective = work.map_or(dpi, |r| {
        fit_dpi(dpi, r.right - r.left - frame_w, r.bottom - r.top - frame_h)
    });
    let width = scale(LOGICAL_WIDTH, effective) + frame_w;
    let height = scale(LOGICAL_HEIGHT, effective) + frame_h;
    let (mut left, mut top) = if suggested.is_some() {
        (target.left, target.top)
    } else {
        (
            target.left + (target.right - target.left - width) / 2,
            target.top + (target.bottom - target.top - height) / 2,
        )
    };
    if let Some(r) = work {
        left = left.clamp(r.left, (r.right - width).max(r.left));
        top = top.clamp(r.top, (r.bottom - height).max(r.top));
    }
    (
        effective,
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_axes_scale_from_the_same_base() {
        for (dpi, width, title) in [
            (96, 540, 58),
            (120, 675, 73),
            (144, 810, 87),
            (192, 1080, 116),
        ] {
            assert_eq!(scale(LOGICAL_WIDTH, dpi), width);
            assert_eq!(scale(58, dpi), title);
        }
    }

    #[test]
    fn fit_keeps_the_last_row_inside_the_monitor_work_area() {
        assert_eq!(fit_dpi(192, 1400, 1200), 192);
        let effective = fit_dpi(192, 1800, 1000);
        assert!((144..192).contains(&effective));
        assert!(scale(LOGICAL_HEIGHT, effective) <= 1000);
        assert!(scale(530, effective) < 1000);
        let narrow = fit_dpi(192, 800, 1200);
        assert!(scale(LOGICAL_WIDTH, narrow) <= 800);
    }
}
