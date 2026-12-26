//! Win32 Application Icon Extractor & Shortcut Resolver.
//! Resolves `.lnk` shortcuts to target executables to avoid shortcut arrow overlays,
//! and uses GDI `GetDIBits` with dynamic `BITMAP` sizing for uncropped 32x32/48x48 RGBA icons.

use super::com::Object;
use super::{APPS_FOLDER, wide};
use crate::image::{RgbaImage, has_no_opacity};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::SIZE;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC,
};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, STGM_READ,
};
use windows_sys::Win32::UI::Shell::{
    ExtractIconExW, SHCreateItemFromParsingName, SIIGBF, SIIGBF_ICONONLY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW,
};
use windows_sys::core::{GUID, HRESULT};

static IID_IMAGE_FACTORY: GUID = GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);
const GET_IMAGE: usize = 3;
type GetImage = unsafe extern "system" fn(*mut c_void, SIZE, SIIGBF, *mut HBITMAP) -> HRESULT;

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
        riid: *const GUID,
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

/// `size` is what is wanted; a program may only have smaller ones.
pub fn extract_app_icon(path: &Path, size: i32) -> Option<RgbaImage> {
    if path
        .to_str()
        .is_some_and(|path| path.starts_with(APPS_FOLDER))
    {
        return store_icon(path, size);
    }
    let is_shortcut = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
    // The icon of a shortcut itself would come with an arrow.
    let target = is_shortcut.then(|| resolve_lnk_target(path)).flatten();
    let hicon = target
        .and_then(|target| load_hicon_for_path(&target, size))
        .or_else(|| load_hicon_for_path(path, size))?;
    hicon_to_rgba(hicon)
}

/// Apps of the Store keep their icons in packages that only Windows reads.
fn store_icon(path: &Path, size: i32) -> Option<RgbaImage> {
    let _com = ComGuard::new();
    let path = wide(path);
    let mut factory = std::ptr::null_mut();
    let mut bitmap = std::ptr::null_mut();
    // SAFETY: The path is null-terminated. The object is only used if it was
    // made, and the bitmap, which is ours, is deleted once.
    let mut image = unsafe {
        let result = SHCreateItemFromParsingName(
            path.as_ptr(),
            std::ptr::null_mut(),
            &raw const IID_IMAGE_FACTORY,
            &raw mut factory,
        );
        if result < 0 || factory.is_null() {
            return None;
        }
        let factory = Object(factory);
        let wanted = SIZE { cx: size, cy: size };
        let get = factory.method::<GetImage>(GET_IMAGE);
        if get(factory.0, wanted, SIIGBF_ICONONLY, &raw mut bitmap) < 0 || bitmap.is_null() {
            return None;
        }
        let mut info: ICONINFO = std::mem::zeroed();
        info.hbmColor = bitmap;
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let image = read_icon(dc, &info);
        DeleteDC(dc);
        DeleteObject(bitmap.cast());
        image
    }?;
    undo_opacity(&mut image.pixels);
    Some(image)
}

/// Colours that were multiplied with their opacity become full ones again.
fn undo_opacity(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        let opacity = u32::from(pixel[3]);
        if opacity > 0 {
            for color in &mut pixel[..3] {
                *color = (u32::from(*color) * 255 / opacity).min(255) as u8;
            }
        }
    }
}

pub fn resolve_lnk_target(path: &Path) -> Option<PathBuf> {
    const CLSID_SHELLLINK: GUID = GUID {
        data1: 0x0002_1401,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    let path_wide = wide(path);

    let _com_guard = ComGuard::new();
    let mut shell_link_ptr: *mut c_void = std::ptr::null_mut();
    let clsid = CLSID_SHELLLINK;
    let iid_shell = GUID {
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
    const IID_IPERSISTFILE: GUID = GUID {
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
    let path_wide = wide(path);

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

fn hicon_to_rgba(hicon: HICON) -> Option<RgbaImage> {
    // SAFETY: Fills in a live ICONINFO, whose bitmaps are ours to delete, and
    // destroys the icon, which nothing uses afterwards.
    unsafe {
        let mut info: ICONINFO = std::mem::zeroed();
        let has_info = GetIconInfo(hicon, &raw mut info) != 0;
        DestroyIcon(hicon);
        if !has_info {
            return None;
        }
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let image = read_icon(dc, &info);
        DeleteDC(dc);
        for bitmap in [info.hbmColor, info.hbmMask] {
            if !bitmap.is_null() {
                DeleteObject(bitmap.cast());
            }
        }
        image
    }
}

/// # Safety
/// The context and the bitmaps must be live.
unsafe fn read_icon(dc: HDC, info: &ICONINFO) -> Option<RgbaImage> {
    let is_mask_only = info.hbmColor.is_null();
    let bitmap = if is_mask_only {
        info.hbmMask
    } else {
        info.hbmColor
    };
    // SAFETY: Fills in a live BITMAP of the size passed.
    let measured = unsafe {
        let mut measured: BITMAP = std::mem::zeroed();
        let size = size_of::<BITMAP>() as i32;
        GetObjectW(bitmap.cast(), size, (&raw mut measured).cast());
        measured
    };
    let width = measured.bmWidth as u32;
    let height = measured.bmHeight as u32 / if is_mask_only { 2 } else { 1 };
    if width == 0 || height == 0 {
        return None;
    }

    // SAFETY: Both bitmaps are live.
    let mut pixels = unsafe { read_bitmap(dc, bitmap, width, height) }?;
    if has_no_opacity(&pixels) {
        // Icons without opacity say in their mask which pixels stay empty.
        let mask = (!is_mask_only)
            // SAFETY: As above.
            .then(|| unsafe { read_bitmap(dc, info.hbmMask, width, height) })
            .flatten();
        apply_mask(&mut pixels, mask.as_deref());
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(RgbaImage {
        width,
        height,
        pixels,
    })
}

/// Pixels that are white in the mask are not drawn.
fn apply_mask(pixels: &mut [u8], mask: Option<&[u8]>) {
    for (index, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let is_empty = mask.is_some_and(|mask| mask[index * 4] != 0);
        pixel[3] = if is_empty { 0 } else { 255 };
    }
}

/// Rows from the top, each pixel as blue, green, red and opacity.
///
/// # Safety
/// The context and the bitmap must be live.
unsafe fn read_bitmap(dc: HDC, bitmap: HBITMAP, width: u32, height: u32) -> Option<Vec<u8>> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    // SAFETY: The buffer has room for the rows and format the header asks for.
    let rows = unsafe {
        let mut format: BITMAPINFO = std::mem::zeroed();
        format.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        format.bmiHeader.biWidth = width as i32;
        format.bmiHeader.biHeight = -(height as i32);
        format.bmiHeader.biPlanes = 1;
        format.bmiHeader.biBitCount = 32;
        format.bmiHeader.biCompression = BI_RGB;
        let buffer = pixels.as_mut_ptr().cast();
        GetDIBits(
            dc,
            bitmap,
            0,
            height,
            buffer,
            &raw mut format,
            DIB_RGB_COLORS,
        )
    };
    (rows != 0).then_some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::CreateIcon;

    #[test]
    fn apps_of_the_store_have_icons() {
        let settings = "shell:AppsFolder\\windows.immersivecontrolpanel_cw5n1h2txyewy\
                        !microsoft.windows.immersivecontrolpanel";
        let image = extract_app_icon(Path::new(settings), 32).unwrap();
        assert_eq!((image.width, image.height), (32, 32));
        assert!(image.pixels.chunks(4).any(|pixel| pixel[3] == 255));
        assert!(extract_app_icon(Path::new("shell:AppsFolder\\Lumos.No!App"), 32).is_none());
    }

    #[test]
    fn half_transparent_colors_become_full_again() {
        let mut pixels = [64, 128, 0, 128, 9, 9, 9, 0, 10, 20, 30, 255];
        undo_opacity(&mut pixels);
        assert_eq!(pixels, [127, 255, 0, 128, 9, 9, 9, 0, 10, 20, 30, 255]);
    }

    #[test]
    fn masked_out_pixels_of_an_icon_are_transparent() {
        // 16 by 16 pixels: the mask leaves only the left half visible.
        let mask = [0x00u8, 0xFF].repeat(16);
        let colors = vec![0u8; 16 * 16 * 3];
        // SAFETY: Both buffers match the size and depth passed.
        let icon = unsafe {
            CreateIcon(
                std::ptr::null_mut(),
                16,
                16,
                1,
                24,
                mask.as_ptr(),
                colors.as_ptr(),
            )
        };
        let image = hicon_to_rgba(icon).unwrap();
        assert_eq!((image.width, image.height), (16, 16));
        let row: Vec<u8> = image.pixels[..64].chunks(4).map(|pixel| pixel[3]).collect();
        assert_eq!(row, [[255; 8], [0; 8]].concat());
    }
}
