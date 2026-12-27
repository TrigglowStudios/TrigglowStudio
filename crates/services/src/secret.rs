//! Secrets on disk (the session, a manual OBS password). On Windows only this Windows user can open them; elsewhere the
//! file itself is the user's alone.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io;
use std::path::Path;
use studio_core::config::Secret;

#[cfg(windows)]
mod sys {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    use windows::core::PCWSTR;

    pub const TAG: &str = "dpapi:";

    fn run(data: &[u8], call: impl FnOnce(&CRYPT_INTEGER_BLOB, &mut CRYPT_INTEGER_BLOB) -> windows::core::Result<()>) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
        let mut out = CRYPT_INTEGER_BLOB::default();
        call(&input, &mut out).ok()?;
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(out.pbData.cast())));
            Some(bytes)
        }
    }
    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        run(data, |i, o| unsafe { CryptProtectData(i, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, o) })
    }
    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        run(data, |i, o| unsafe { CryptUnprotectData(i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, o) })
    }
}
#[cfg(not(windows))]
mod sys {
    pub const TAG: &str = "plain:";
    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        Some(data.to_vec())
    }
    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        Some(data.to_vec())
    }
}

#[cfg(windows)]
pub(crate) use sys::unprotect;

/// None if the system refuses.
pub fn seal(text: &str) -> Option<Secret> {
    let stored = format!("{}{}", sys::TAG, STANDARD.encode(sys::protect(text.as_bytes())?));
    Some(Secret { stored, encrypted: cfg!(windows) })
}

/// None: empty, or sealed by something else (another user, the Electron app).
pub fn open(secret: &Secret) -> Option<String> {
    match secret.stored.strip_prefix(sys::TAG) {
        Some(sealed) => String::from_utf8(sys::unprotect(&STANDARD.decode(sealed).ok()?)?).ok(),
        None => Some(secret.stored.clone()).filter(|s| !s.is_empty() && !secret.encrypted),
    }
}

pub fn read_file(file: &Path) -> Option<String> {
    open(&Secret { stored: std::fs::read_to_string(file).ok()?, encrypted: true })
}

pub fn write_file(file: &Path, text: &str) -> io::Result<()> {
    let sealed = seal(text).ok_or(io::ErrorKind::PermissionDenied)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(file)?, sealed.stored.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_what_it_sealed_and_nothing_else() {
        let s = seal("contraseña").unwrap();
        assert!(!s.stored.contains("contraseña"));
        assert_eq!(open(&s).as_deref(), Some("contraseña"));
        assert_eq!(open(&Secret { stored: "typed".into(), encrypted: false }).as_deref(), Some("typed"));
        assert_eq!(open(&Secret { stored: "djEwAAAA".into(), encrypted: true }), None);
        assert_eq!(open(&Secret::default()), None);

        let file = std::env::temp_dir().join(format!("trigglow-secret-{}", std::process::id()));
        write_file(&file, "t").unwrap();
        assert_eq!(read_file(&file).as_deref(), Some("t"));
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
        std::fs::remove_file(file).unwrap();
    }
}
