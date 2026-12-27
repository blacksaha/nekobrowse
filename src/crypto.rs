//! DPAPI-backed sealing of sensitive values (passwords, tokens).
//!
//! On Windows `CryptProtectData` ties the ciphertext to the current user
//! account, so a stolen JSON file cannot be decrypted on another machine or
//! by another user. Ciphertext is stored hex-encoded inside the JSON stores.

use windows::core::{Error, Result};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
};

fn to_blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    }
}

pub fn seal(plaintext: &str) -> Result<String> {
    let input = to_blob(plaintext.as_bytes());
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let hex = to_hex(slice);
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut _)));
        Ok(hex)
    }
}

pub fn unseal(hex_cipher: &str) -> Result<String> {
    let bytes = from_hex(hex_cipher).map_err(|e| Error::new(windows::core::HRESULT(0x8007_0013u32 as i32), e))?;
    let input = to_blob(&bytes);
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let text = String::from_utf8_lossy(slice).to_string();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut _)));
        Ok(text)
    }
}

pub fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub fn from_hex(s: &str) -> std::result::Result<Vec<u8>, String> {
    if s.len() % 2 != 0 {
        return Err("odd-length hex".into());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = (bytes[i] as char).to_digit(16).ok_or("bad hex")?;
        let lo = (bytes[i + 1] as char).to_digit(16).ok_or("bad hex")?;
        out.push(((hi << 4) | lo) as u8);
    }
    Ok(out)
}

/// SHA-256 digest, used to verify downloaded updates.
pub fn sha256_hex(data: &[u8]) -> String {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut digest = [0u8; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            None,
            data,
            &mut digest[..],
        )
    };
    if status.is_err() {
        return String::new();
    }
    to_hex(&digest)
}
