//! The native API usage worker protects credentials with Windows DPAPI.
//! This interface stays private to Rust. Old Electron secrets are left untouched.
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::*,
    },
};

const PREFIX: &str = "dpapi1:";

fn protect(bytes: &mut [u8], encrypt: bool) -> Option<Vec<u8>> {
    let mut entropy = *b"io.github.yuuhisaka-zym.dragongirl-rust/api/v1";
    let scope = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_mut_ptr(),
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                Some(&scope),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .ok()?;
        } else {
            CryptUnprotectData(
                &input,
                None,
                Some(&scope),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .ok()?;
        }
        if output.pbData.is_null() {
            return None;
        }
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = data.to_vec();
        if !encrypt {
            for b in data {
                std::ptr::write_volatile(b, 0);
            }
        }
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Some(copy)
    }
}

pub fn transform(op: &str, text: &str) -> Option<String> {
    if text.is_empty() || text.len() > 2_000_000 {
        return None;
    }
    match op {
        "seal" => {
            use std::fmt::Write;
            let mut bytes = text.as_bytes().to_vec();
            let encoded = protect(&mut bytes, true)?;
            let mut value = String::from(PREFIX);
            for byte in encoded {
                write!(value, "{byte:02x}").ok()?;
            }
            Some(value)
        }
        "unseal" => {
            let suffix = text.strip_prefix(PREFIX)?;
            if !suffix.is_ascii() || suffix.len() % 2 != 0 || suffix.is_empty() {
                return None;
            }
            let mut bytes = (0..suffix.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&suffix[i..i + 2], 16).ok())
                .collect::<Option<Vec<_>>>()?;
            String::from_utf8(protect(&mut bytes, false)?).ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_new_credentials_only() {
        let clear = "测试 · synthetic fixture";
        let sealed = transform("seal", clear).unwrap();
        assert!(sealed.starts_with(PREFIX));
        assert_eq!(transform("unseal", &sealed).as_deref(), Some(clear));
        assert_eq!(transform("unseal", "old-electron-data"), None);
        assert_eq!(transform("unseal", "dpapi1:zz"), None);
        assert_eq!(transform("unseal", "dpapi1:字"), None);
    }
}
