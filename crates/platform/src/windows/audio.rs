//! Volume of the speakers and the microphone, through the parts of the Core
//! Audio interfaces that `windows-sys` leaves out.

use super::icon_extractor::ComGuard;
use crate::PlatformError;
use std::ffi::c_void;
use std::ptr;
use windows_sys::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows_sys::core::{GUID, HRESULT};

static DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
static IID_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
static IID_ENDPOINT_VOLUME: GUID = GUID::from_u128(0x5cdf2c82_841e_4546_9722_0cf74078229a);

/// Positions in the tables of the interfaces.
const RELEASE: usize = 2;
const GET_DEFAULT_ENDPOINT: usize = 4;
const ACTIVATE: usize = 3;
const SET_LEVEL: usize = 7;
const SET_MUTE: usize = 14;
const GET_MUTE: usize = 15;

type Release = unsafe extern "system" fn(*mut c_void) -> u32;
type GetDefaultEndpoint =
    unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT;
type Activate = unsafe extern "system" fn(
    *mut c_void,
    *const GUID,
    u32,
    *const c_void,
    *mut *mut c_void,
) -> HRESULT;
type SetLevel = unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> HRESULT;
type SetMute = unsafe extern "system" fn(*mut c_void, i32, *const GUID) -> HRESULT;
type GetMute = unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT;

#[derive(Clone, Copy)]
enum Flow {
    Speakers = 0,
    Microphone = 1,
}

struct Object(*mut c_void);

impl Object {
    /// # Safety
    /// `F` must be the type of the function at `index` of the object's table.
    unsafe fn method<F: Copy>(&self, index: usize) -> F {
        // SAFETY: A COM object starts with a pointer to its table of functions.
        unsafe {
            let table = *self.0.cast::<*const *const c_void>();
            table.add(index).cast::<F>().read()
        }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: Every interface has this function, and nothing uses it afterwards.
        unsafe { self.method::<Release>(RELEASE)(self.0) };
    }
}

fn made(result: HRESULT, object: *mut c_void) -> Result<Object, PlatformError> {
    if result < 0 || object.is_null() {
        Err(PlatformError::Refused("No sound device was found".into()))
    } else {
        Ok(Object(object))
    }
}

fn checked(result: HRESULT) -> Result<(), PlatformError> {
    if result < 0 {
        Err(PlatformError::Refused(
            "The sound device did not answer".into(),
        ))
    } else {
        Ok(())
    }
}

/// The device that Windows uses, unless a program chose another one.
fn endpoint(flow: Flow) -> Result<Object, PlatformError> {
    const CONSOLE: i32 = 0;
    let mut found = ptr::null_mut();
    // SAFETY: The types are those of the interfaces, and each result is only
    // used if the call before it succeeded.
    unsafe {
        let result = CoCreateInstance(
            &raw const DEVICE_ENUMERATOR,
            ptr::null_mut(),
            CLSCTX_ALL,
            &raw const IID_DEVICE_ENUMERATOR,
            &raw mut found,
        );
        let devices = made(result, found)?;
        found = ptr::null_mut();
        let get = devices.method::<GetDefaultEndpoint>(GET_DEFAULT_ENDPOINT);
        let result = get(devices.0, flow as i32, CONSOLE, &raw mut found);
        let device = made(result, found)?;
        found = ptr::null_mut();
        let activate = device.method::<Activate>(ACTIVATE);
        let result = activate(
            device.0,
            &raw const IID_ENDPOINT_VOLUME,
            CLSCTX_ALL,
            ptr::null(),
            &raw mut found,
        );
        made(result, found)
    }
}

fn set_mute(volume: &Object, mute: bool) -> Result<(), PlatformError> {
    // SAFETY: The type is that of the function at this position.
    checked(unsafe { volume.method::<SetMute>(SET_MUTE)(volume.0, i32::from(mute), ptr::null()) })
}

pub fn set_volume(percent: u8) -> Result<(), PlatformError> {
    let _com = ComGuard::new();
    let volume = endpoint(Flow::Speakers)?;
    let level = f32::from(percent.min(100)) / 100.0;
    // SAFETY: The type is that of the function at this position.
    checked(unsafe { volume.method::<SetLevel>(SET_LEVEL)(volume.0, level, ptr::null()) })?;
    if percent > 0 {
        set_mute(&volume, false)?;
    }
    Ok(())
}

/// Returns whether the microphone is on now.
pub fn toggle_microphone() -> Result<bool, PlatformError> {
    let _com = ComGuard::new();
    let volume = endpoint(Flow::Microphone)
        .map_err(|_| PlatformError::Refused("No microphone was found".into()))?;
    let mut is_mute = 0;
    // SAFETY: The type is that of the function at this position.
    checked(unsafe { volume.method::<GetMute>(GET_MUTE)(volume.0, &raw mut is_mute) })?;
    set_mute(&volume, is_mute == 0)?;
    Ok(is_mute != 0)
}
