//! Win32 Application Icon Extractor & Shortcut Resolver.
//! Resolves `.lnk` shortcuts to target executables to avoid shortcut arrow overlays,
//! and uses GDI `GetDIBits` with dynamic `BITMAP` sizing for uncropped 32x32/48x48 RGBA icons.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW,
};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, STGM_READ,
};
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW,
};

/// RAII guard for thread COM initialization state.
pub struct ComGuard(bool);

impl ComGuard {
    pub fn new() -> Self {
        // SAFETY: Initialize COM apartment thread.
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED as u32) };
        Self(hr >= 0)
    }
}

impl Default for ComGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Balance CoInitializeEx call.
            unsafe { CoUninitialize() };
        }
    }
}

#[repr(C)]
struct IUnknownVtbl {
    pub query_interface: unsafe extern "system" fn(
        this: *mut c_void,
        riid: *const windows_sys::core::GUID,
        ppv: *mut *mut c_void,
    ) -> i32,
    pub add_ref: unsafe extern "system" fn(this: *mut c_void) -> u32,
    pub release: unsafe extern "system" fn(this: *mut c_void) -> u32,
}

#[repr(C)]
struct IPersistFileVtbl {
    pub parent: IUnknownVtbl,
    pub get_class_id: usize,
    pub is_dirty: usize,
    pub load:
        unsafe extern "system" fn(this: *mut c_void, pszfilename: *const u16, dwmode: u32) -> i32,
}

#[repr(C)]
struct IShellLinkWVtbl {
    pub parent: IUnknownVtbl,
    pub get_path: unsafe extern "system" fn(
        this: *mut c_void,
        pszfile: *mut u16,
        cch: i32,
        pfd: *mut c_void,
        fflags: u32,
    ) -> i32,
}

#[derive(Debug, Clone)]
pub struct AppIconRgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// `size` is what is wanted; a program may only have smaller ones.
pub fn extract_app_icon_rgba(path: &Path, size: i32) -> Option<AppIconRgba> {
    // If path is a .lnk shortcut, resolve to target .exe first to strip shortcut arrow overlay
    let target_path = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        resolve_lnk_target(path).unwrap_or_else(|| path.to_path_buf())
    } else {
        path.to_path_buf()
    };

    let hicon =
        load_hicon_for_path(&target_path, size).or_else(|| load_hicon_for_path(path, size))?;
    hicon_to_rgba(hicon)
}

pub fn resolve_lnk_target(path: &Path) -> Option<PathBuf> {
    // SAFETY: COM call to instantiate ShellLink object and query IShellLink interface.
    unsafe { resolve_lnk_com(path) }
}

unsafe fn resolve_lnk_com(path: &Path) -> Option<PathBuf> {
    const CLSID_SHELLLINK: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x0002_1401,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    let path_wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let _com_guard = ComGuard::new();
    let mut shell_link_ptr: *mut c_void = std::ptr::null_mut();
    let clsid = CLSID_SHELLLINK;
    let iid_shell = windows_sys::core::GUID {
        data1: 0x0002_14f9,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    // SAFETY: Create CoCreateInstance for ShellLink COM object.
    let hr = unsafe {
        CoCreateInstance(
            &raw const clsid,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &raw const iid_shell,
            &raw mut shell_link_ptr,
        )
    };

    if hr != 0 || shell_link_ptr.is_null() {
        return None;
    }

    // SAFETY: Interface query and resolution over non-null COM pointer.
    let result = unsafe { read_lnk_target_from_interface(shell_link_ptr, &path_wide) };

    // SAFETY: Invoke IUnknown::Release on shell_link_ptr COM instance.
    unsafe {
        let vtbl = *(shell_link_ptr as *const *const IUnknownVtbl);
        let _ = ((*vtbl).release)(shell_link_ptr);
    }

    result
}

unsafe fn read_lnk_target_from_interface(
    shell_link_ptr: *mut c_void,
    path_wide: &[u16],
) -> Option<PathBuf> {
    const IID_IPERSISTFILE: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x0000_010b,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    // SAFETY: Query IPersistFile interface and load shortcut file target path.
    unsafe {
        let mut persist_file_ptr: *mut c_void = std::ptr::null_mut();
        let iid_persist = IID_IPERSISTFILE;
        let vtbl_shell = *(shell_link_ptr as *const *const IUnknownVtbl);
        let hr_qi = ((*vtbl_shell).query_interface)(
            shell_link_ptr,
            &raw const iid_persist,
            &raw mut persist_file_ptr,
        );

        let mut result = None;
        if hr_qi == 0 && !persist_file_ptr.is_null() {
            let vtbl_persist = *(persist_file_ptr as *const *const IPersistFileVtbl);
            let load_res = ((*vtbl_persist).load)(persist_file_ptr, path_wide.as_ptr(), STGM_READ);

            if load_res == 0 {
                let vtbl_link = *(shell_link_ptr as *const *const IShellLinkWVtbl);
                let mut buf = vec![0u16; 1024];
                let get_path_res = ((*vtbl_link).get_path)(
                    shell_link_ptr,
                    buf.as_mut_ptr(),
                    1024,
                    std::ptr::null_mut(),
                    0,
                );
                if get_path_res == 0 {
                    let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
                    if len > 0 {
                        let target_str = String::from_utf16_lossy(&buf[..len]);
                        let target_path = PathBuf::from(target_str);
                        if target_path.exists() {
                            result = Some(target_path);
                        }
                    }
                }
            }

            let vtbl_persist_unk = *(persist_file_ptr as *const *const IUnknownVtbl);
            let _ = ((*vtbl_persist_unk).release)(persist_file_ptr);
        }

        result
    }
}

fn load_hicon_for_path(path: &Path, size: i32) -> Option<HICON> {
    let path_wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // 1. Try PrivateExtractIconsW
    let mut extracted_hicon: HICON = std::ptr::null_mut();
    let mut icon_id = 0u32;
    // SAFETY: Extract an icon from executable or shortcut file path.
    let res_private = unsafe {
        PrivateExtractIconsW(
            path_wide.as_ptr(),
            0,
            size,
            size,
            &raw mut extracted_hicon,
            &raw mut icon_id,
            1,
            0,
        )
    };

    if res_private > 0 && !extracted_hicon.is_null() {
        return Some(extracted_hicon);
    }

    // 2. Try ExtractIconExW
    let mut hicon_large: HICON = std::ptr::null_mut();
    // SAFETY: Fallback icon extraction via ExtractIconExW.
    let res_ex = unsafe {
        ExtractIconExW(
            path_wide.as_ptr(),
            0,
            &raw mut hicon_large,
            std::ptr::null_mut(),
            1,
        )
    };

    if res_ex > 0 && !hicon_large.is_null() {
        return Some(hicon_large);
    }

    None
}

fn hicon_to_rgba(hicon: HICON) -> Option<AppIconRgba> {
    // SAFETY: Query Icon parameters via GetIconInfo. Destroy HICON on finish.
    let mut icon_info: ICONINFO = unsafe { std::mem::zeroed() };
    let icon_info_res = unsafe { GetIconInfo(hicon, &raw mut icon_info) };

    if icon_info_res == 0 {
        // SAFETY: Destroy HICON on failure.
        unsafe { DestroyIcon(hicon) };
        return None;
    }

    let (hbm_target, is_mask_only) = if icon_info.hbmColor.is_null() {
        (icon_info.hbmMask, true)
    } else {
        (icon_info.hbmColor, false)
    };

    // SAFETY: Query bitmap dimensions via GetObjectW.
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    let get_obj_res = unsafe {
        GetObjectW(
            hbm_target.cast(),
            std::mem::size_of::<BITMAP>() as i32,
            (&raw mut bm).cast(),
        )
    };

    if get_obj_res == 0 {
        // SAFETY: Clean up GDI objects and destroy HICON.
        unsafe {
            if !icon_info.hbmColor.is_null() {
                DeleteObject(icon_info.hbmColor.cast());
            }
            if !icon_info.hbmMask.is_null() {
                DeleteObject(icon_info.hbmMask.cast());
            }
            DestroyIcon(hicon);
        }
        return None;
    }

    let width = bm.bmWidth as u32;
    let height = if is_mask_only {
        (bm.bmHeight / 2) as u32
    } else {
        bm.bmHeight as u32
    };

    if width == 0 || height == 0 {
        // SAFETY: Clean up GDI objects and destroy HICON.
        unsafe {
            if !icon_info.hbmColor.is_null() {
                DeleteObject(icon_info.hbmColor.cast());
            }
            if !icon_info.hbmMask.is_null() {
                DeleteObject(icon_info.hbmMask.cast());
            }
            DestroyIcon(hicon);
        }
        return None;
    }

    // SAFETY: Create compatible DC and extract DIB bits into BGRA buffer.
    let hdc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = width as i32;
    bmi.bmiHeader.biHeight = -(height as i32); // top-down bitmap
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bgra_buf = vec![0u8; (width * height * 4) as usize];
    let success = unsafe {
        GetDIBits(
            hdc,
            hbm_target,
            0,
            height,
            bgra_buf.as_mut_ptr().cast(),
            &raw mut bmi,
            DIB_RGB_COLORS,
        ) != 0
    };

    // SAFETY: Clean up DC and GDI bitmap handles.
    unsafe {
        DeleteDC(hdc);
        if !icon_info.hbmColor.is_null() {
            DeleteObject(icon_info.hbmColor.cast());
        }
        if !icon_info.hbmMask.is_null() {
            DeleteObject(icon_info.hbmMask.cast());
        }
        DestroyIcon(hicon);
    }

    if !success {
        return None;
    }

    let mut rgba = vec![0u8; (width * height * 4) as usize];
    convert_bgra_to_rgba(width, height, &bgra_buf, &mut rgba);

    Some(AppIconRgba {
        width,
        height,
        rgba,
    })
}

fn convert_bgra_to_rgba(width: u32, height: u32, bgra_buf: &[u8], rgba: &mut [u8]) {
    let mut has_alpha = false;
    for i in 0..(width * height) as usize {
        let b = bgra_buf[i * 4];
        let g = bgra_buf[i * 4 + 1];
        let r = bgra_buf[i * 4 + 2];
        let a = bgra_buf[i * 4 + 3];

        if a > 0 {
            has_alpha = true;
        }

        rgba[i * 4] = r;
        rgba[i * 4 + 1] = g;
        rgba[i * 4 + 2] = b;
        rgba[i * 4 + 3] = a;
    }

    // If all alpha values were 0 (common in legacy 32-bit bitmaps with mask), set alpha to 255
    if !has_alpha {
        for i in 0..(width * height) as usize {
            rgba[i * 4 + 3] = 255;
        }
    }
}
