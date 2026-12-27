//! Contents that Windows encrypts for the user who is signed in.

use std::fmt::Write;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

pub fn encrypt(text: &str) -> Option<String> {
    let encrypted = protect(text.as_bytes())?;
    let mut digits = String::with_capacity(encrypted.len() * 2);
    for byte in encrypted {
        write!(digits, "{byte:02x}").ok()?;
    }
    Some(digits)
}

pub fn decrypt(encrypted: &str) -> Option<String> {
    let digits = encrypted.as_bytes().chunks(2);
    let bytes: Option<Vec<u8>> = digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    String::from_utf8(unprotect(&bytes?)?).ok()
}

pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    convert(bytes, true)
}

pub fn unprotect(protected: &[u8]) -> Option<Vec<u8>> {
    convert(protected, false)
}

fn convert(bytes: &[u8], encrypts: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).ok()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let (from, to, flags) = (&raw const input, &raw mut output, CRYPTPROTECT_UI_FORBIDDEN);
    // SAFETY: Windows only reads the input, and hands over a buffer of the
    // length it wrote, which is copied before it is freed once.
    unsafe {
        let done = if encrypts {
            CryptProtectData(from, null(), null(), null(), null(), flags, to)
        } else {
            CryptUnprotectData(from, null_mut(), null(), null(), null(), flags, to)
        };
        if done == 0 || output.pbData.is_null() {
            return None;
        }
        let converted = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(converted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_encrypted_text_is_stored() {
        let encrypted = encrypt("ghp_Schlüssel").unwrap();
        assert!(!encrypted.contains("ghp"));
        assert_eq!(decrypt(&encrypted).as_deref(), Some("ghp_Schlüssel"));
        for text in ["", "a", "zz", "ghp_plain", "00ff"] {
            assert_eq!(decrypt(text), None, "{text}");
        }
    }
}
