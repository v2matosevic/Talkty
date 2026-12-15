use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
use zeroize::{Zeroize, Zeroizing};
fn dpapi(input: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    ensure!(!input.is_empty(), "Missing protected data");
    let src = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: DPAPI borrows src and allocates output with LocalAlloc.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &src,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &src,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        ensure!(
            ok != 0 && !out.pbData.is_null(),
            "Windows could not access protected data for this account"
        );
        let bytes = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let value = bytes.to_vec();
        bytes.zeroize();
        LocalFree(out.pbData.cast());
        Ok(value)
    }
}
pub fn seal(raw: &[u8]) -> Result<Vec<u8>> {
    dpapi(raw, true)
}
pub fn open(data: &[u8]) -> Result<Vec<u8>> {
    dpapi(data, false)
}
pub fn store(value: &str) -> Result<String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        "dpapi:{}",
        STANDARD.encode(seal(value.as_bytes())?)
    ))
}
pub fn secret(protected: &str) -> Result<Zeroizing<String>> {
    let b64 = protected
        .strip_prefix("dpapi:")
        .context("Enter a key under Settings")?;
    let plain = open(&STANDARD.decode(b64)?)?;
    Ok(Zeroizing::new(
        String::from_utf8(plain).map_err(|_| anyhow::anyhow!("Invalid protected text"))?,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn privacy() {
        let x = store("synthetic-value").unwrap();
        assert!(!x.contains("synthetic-value"));
        assert_eq!(**secret(&x).unwrap(), *"synthetic-value");
        assert!(secret("plain").is_err());
        let mut d = seal(&[1, 2, 3]).unwrap();
        let n = d.len();
        d[n - 1] ^= 1;
        assert!(open(&d).is_err())
    }
}
