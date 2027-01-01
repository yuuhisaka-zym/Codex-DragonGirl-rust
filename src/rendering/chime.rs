//! Keep the user's update cue in the desktop profile across executable upgrades.
use std::{
    borrow::Cow,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use tauri::http::{header, HeaderValue, Response};

pub(super) fn path(base: &Path) -> PathBuf {
    base.join("sounds").join("update.wav")
}

// Only the fixed, short PCM WAV used for local notifications is supported.
// Leave the built-in response intact on missing, truncated or unsupported files.
fn load(path: &Path) -> Option<Vec<u8>> {
    const LIMIT: u64 = 2 * 1024 * 1024;
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || !(46..=LIMIT).contains(&meta.len()) {
        return None;
    }
    let mut wav = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut wav)
        .ok()?;
    if wav.len() != meta.len() as usize
        || &wav[..4] != b"RIFF"
        || &wav[8..16] != b"WAVEfmt "
        || &wav[36..40] != b"data"
    {
        return None;
    }
    let word = |i| u16::from_le_bytes([wav[i], wav[i + 1]]) as u32;
    let dword = |i| u32::from_le_bytes([wav[i], wav[i + 1], wav[i + 2], wav[i + 3]]);
    let channels = word(22);
    let rate = dword(24);
    let payload = wav.len() as u32 - 44;
    if dword(4) != payload + 36
        || dword(16) != 16
        || word(20) != 1
        || !matches!(channels, 1 | 2)
        || !(8000..=48000).contains(&rate)
        || word(34) != 16
        || word(32) != channels * 2
        || dword(28) != rate * channels * 2
        || dword(40) != payload
        || !payload.is_multiple_of(channels * 2)
    {
        return None;
    }
    Some(wav)
}

pub(super) fn apply(path: &Path, response: &mut Response<Cow<'static, [u8]>>) {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(bytes) = load(path) {
        headers.insert("x-dg-chime", HeaderValue::from_static("local"));
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));
        *response.body_mut() = Cow::Owned(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_keep_local_sound_and_fall_back_without_overwriting_it() {
        let tmp = tempfile::tempdir().unwrap();
        let file = path(tmp.path());
        let bundled = include_bytes!("../../web/assets/chimes/update.wav");
        let serve = || {
            let mut reply = Response::new(Cow::Borrowed(&bundled[..]));
            apply(&file, &mut reply);
            reply
        };
        assert!(serve().headers().get("x-dg-chime").is_none());
        assert!(!file.exists());
        fs::create_dir(file.parent().unwrap()).unwrap();
        let mut local = bundled.to_vec();
        local[44] ^= 1;
        fs::write(&file, &local).unwrap();
        for _ in 0..2 {
            let reply = serve();
            assert_eq!(reply.headers()["x-dg-chime"], "local");
            assert!(reply.body().as_ref() == local);
        }
        assert!(fs::read(&file).unwrap() == local);
        for bad in [
            vec![0; 11],
            local[..100].to_vec(),
            vec![1; 2 * 1024 * 1024 + 1],
        ] {
            fs::write(&file, &bad).unwrap();
            let reply = serve();
            assert!(reply.headers().get("x-dg-chime").is_none());
            assert!(reply.body().as_ref() == bundled);
            assert!(fs::read(&file).unwrap() == bad);
        }
    }
}
