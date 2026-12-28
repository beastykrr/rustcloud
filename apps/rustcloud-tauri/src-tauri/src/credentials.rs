//! Per-user Windows DPAPI. Plaintext buffers returned by DPAPI are scrubbed before LocalFree.
use zeroize::Zeroizing;

#[cfg(windows)]
fn transform(input: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    }};
    use zeroize::Zeroize;
    let src = CRYPT_INTEGER_BLOB { cbData: input.len().try_into().map_err(|_| "DPAPI input too long")?, pbData: input.as_ptr().cast_mut() };
    let mut dst = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // DPAPI only reads src, allocates dst, and never prompts or uses machine-wide scope.
    let ok = unsafe {
        if protect { CryptProtectData(&src, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut dst) }
        else { CryptUnprotectData(&src, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut dst) }
    };
    if ok == 0 { return Err(format!("Windows DPAPI: {}", std::io::Error::last_os_error())); }
    if dst.pbData.is_null() { return Err("Windows DPAPI: empty result".into()); }
    // Safe: successful call returned a LocalAlloc-owned buffer of exactly cbData bytes.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(dst.pbData, dst.cbData as usize);
        let owned = Zeroizing::new(bytes.to_vec());
        bytes.zeroize();
        LocalFree(dst.pbData.cast());
        Ok(owned)
    }
}

#[cfg(not(windows))]
fn transform(_: &[u8], _: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    Err("Protected OAuth persistence requires Windows DPAPI".into())
}

pub fn protect(secret: &str) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    Ok(STANDARD.encode(&*transform(secret.as_bytes(), true)?))
}

pub fn unprotect(encoded: &str) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if encoded.len() > 64 * 1024 { return None; }
    let blob = STANDARD.decode(encoded).ok()?;
    let bytes = transform(&blob, false).ok()?;
    super::state::sanitize_oauth_token(Some(std::str::from_utf8(&bytes).ok()?))
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn dpapi_synthetic_token_roundtrip() {
        let encrypted = super::protect("not-a-real-credential").unwrap();
        assert!(!encrypted.contains("not-a-real-credential"));
        assert_eq!(super::unprotect(&encrypted).as_deref(), Some("not-a-real-credential"));
        assert!(super::unprotect("!").is_none());
    }
}
