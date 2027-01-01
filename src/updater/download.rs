//! Re-fetch GitHub's latest release at click time. The WebView supplies only
//! a version, never the URL, installer name, expected size or expected hash.
use crate::remote::releases::{version as parse_version, API, PAGE};
use reqwest::{
    blocking::{Client, ClientBuilder},
    header, redirect, NoProxy, Proxy, StatusCode, Url,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs::File,
    io::{Read, Write},
    time::Duration,
};

const MAX_METADATA: u64 = 4 * 1024 * 1024;
const MAX_INSTALLER: u64 = 256 * 1024 * 1024;
const INVALID: &str = "无法确认 GitHub 最新正式版的信息，请重新检查更新。";
const CHANGED: &str = "最新正式版已变化，请重新检查更新。";
const BAD_ASSET: &str = "未找到唯一且可校验的 Windows x64 安装包，请前往发布页查看。";
const INCOMPLETE: &str = "安装包下载不完整或大小异常，请重试。";
const WRITE_FAILED: &str = "无法保存安装包，请检查磁盘空间及目录权限。";

fn https_proxy(server: &str) -> Option<&str> {
    let server = server.trim();
    if !server.contains('=') {
        return (!server.is_empty()).then_some(server);
    }
    server.split(';').find_map(|entry| {
        let (key, value) = entry.split_once('=')?;
        (key.trim().eq_ignore_ascii_case("https") && !value.trim().is_empty()).then(|| value.trim())
    })
}

fn windows_proxy() -> Option<Proxy> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    if key.get_value::<u32, _>("ProxyEnable").ok()? != 1 {
        return None;
    }
    let servers: String = key.get_value("ProxyServer").ok()?;
    let proxy = Proxy::https(https_proxy(&servers)?).ok()?;
    let exceptions = NoProxy::from_env().or_else(|| {
        let entries: String = key.get_value("ProxyOverride").ok()?;
        NoProxy::from_string(&entries.replace(';', ",").replace("*.", "."))
    });
    Some(proxy.no_proxy(exceptions))
}

pub(crate) fn http_client() -> ClientBuilder {
    // This build of reqwest reads proxy environment variables but doesn't
    // include the optional Windows registry feature.
    let builder = Client::builder();
    if std::env::var_os("HTTPS_PROXY").is_none() && std::env::var_os("ALL_PROXY").is_none() {
        if let Some(proxy) = windows_proxy() {
            return builder.proxy(proxy);
        }
    }
    builder
}

#[derive(Deserialize)]
struct Release {
    id: u64,
    url: String,
    html_url: String,
    tag_name: String,
    draft: bool,
    prerelease: bool,
    published_at: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    url: String,
    name: String,
    state: String,
    size: u64,
    browser_download_url: String,
    digest: Option<String>,
}

struct Installer {
    url: String,
    size: u64,
    sha256: String,
}

fn select(metadata: &[u8], version: &str) -> Result<Installer, &'static str> {
    let release: Release = serde_json::from_slice(metadata).map_err(|_| INVALID)?;
    let tag = &release.tag_name;
    if release.draft
        || release.prerelease
        || release.id == 0
        || release.url != format!("{API}/{}", release.id)
        || release.html_url != format!("{PAGE}/tag/{tag}")
        || chrono::DateTime::parse_from_rfc3339(&release.published_at).is_err()
    {
        return Err(INVALID);
    }
    if version.starts_with('v')
        || tag.strip_prefix('v').unwrap_or(tag) != version
        || parse_version(version) <= parse_version(env!("CARGO_PKG_VERSION"))
    {
        return Err(CHANGED);
    }
    let prefix = format!("DragonGirl-Rust-Setup-V{version}-x64-");
    let mut candidates = release.assets.into_iter().filter(|a| {
        a.name
            .strip_prefix(&prefix)
            .and_then(|name| name.strip_suffix(".exe"))
            .is_some_and(|d| {
                d.len() == 8
                    && d.bytes().all(|b| b.is_ascii_digit())
                    && chrono::NaiveDate::parse_from_str(d, "%Y%m%d").is_ok()
            })
    });
    let asset = candidates.next().ok_or(BAD_ASSET)?;
    let url = format!("{PAGE}/download/{tag}/{}", asset.name);
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(BAD_ASSET)?
        .to_ascii_lowercase();
    if candidates.next().is_some()
        || asset.id == 0
        || asset.url != format!("{API}/assets/{}", asset.id)
        || asset.browser_download_url != url
        || asset.state != "uploaded"
        || !(2..=MAX_INSTALLER).contains(&asset.size)
    {
        return Err(BAD_ASSET);
    }
    Ok(Installer {
        url,
        size: asset.size,
        sha256,
    })
}

fn allowed_cdn(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}

fn transfer(
    mut input: impl Read,
    file: &mut File,
    package: &Installer,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), &'static str> {
    let mut downloaded = 0_u64;
    let mut percent = 0;
    let mut sha = Sha256::new();
    let mut chunk = vec![0; 128 * 1024];
    progress(0, package.size);
    loop {
        let n = input.read(&mut chunk).map_err(|_| INCOMPLETE)?;
        if n == 0 {
            break;
        }
        // The two bytes can arrive in separate reads.
        if downloaded < 2 {
            let start = downloaded as usize;
            let len = n.min(2 - start);
            if chunk[..len] != b"MZ"[start..start + len] {
                return Err("下载的文件不是 Windows 安装程序，已取消更新。");
            }
        }
        downloaded += n as u64;
        if downloaded > package.size {
            return Err(INCOMPLETE);
        }
        file.write_all(&chunk[..n]).map_err(|_| WRITE_FAILED)?;
        sha.update(&chunk[..n]);
        let next = downloaded * 100 / package.size;
        if next > percent {
            percent = next;
            progress(downloaded, package.size);
        }
    }
    if downloaded != package.size {
        return Err(INCOMPLETE);
    }
    if hex(&sha.finalize()) != package.sha256 {
        return Err("安装包 SHA-256 校验失败，已取消更新。");
    }
    file.sync_all().map_err(|_| WRITE_FAILED)
}

pub(super) fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

pub(super) fn fetch(
    version: &str,
    file: &mut File,
    progress: impl FnMut(u64, u64),
) -> Result<String, String> {
    let client = http_client()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .referer(false)
        .user_agent(concat!("DragonGirl-Rust/", env!("CARGO_PKG_VERSION")))
        .redirect(redirect::Policy::custom(|attempt| {
            // No redirect for the API. Only downloads can go to GitHub's CDN.
            if attempt.previous().len() <= 4
                && attempt.previous().first().and_then(Url::host_str) == Some("github.com")
                && allowed_cdn(attempt.url())
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| "无法初始化更新连接。")?;
    let reply = client
        .get(format!("{API}/latest"))
        .header(header::ACCEPT, "application/vnd.github+json")
        .header(header::CACHE_CONTROL, "no-cache, no-store")
        .timeout(Duration::from_secs(25))
        .send()
        .map_err(|_| "连接 GitHub 失败，请检查网络后重试。")?;
    if reply.status() != StatusCode::OK {
        return Err(format!(
            "无法确认 GitHub 最新正式版（HTTP {}）。",
            reply.status().as_u16()
        ));
    }
    let mut metadata = Vec::new();
    reply
        .take(MAX_METADATA + 1)
        .read_to_end(&mut metadata)
        .map_err(|_| INVALID)?;
    if metadata.len() as u64 > MAX_METADATA {
        return Err(INVALID.into());
    }
    let package = select(&metadata, version)?;
    let body = client
        .get(&package.url)
        .header(header::ACCEPT_ENCODING, "identity")
        .send()
        .map_err(|_| "下载安装包失败，请检查网络后重试。")?;
    if body.status() != StatusCode::OK {
        return Err(format!(
            "无法获取安装包（HTTP {}）。",
            body.status().as_u16()
        ));
    }
    if body
        .content_length()
        .is_some_and(|size| size != package.size)
    {
        return Err(INCOMPLETE.into());
    }
    transfer(body, file, &package, progress)?;
    Ok(package.sha256)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::io::{Cursor, Seek};

    const HASH: &str = "d20ddd75a42c4db549cd1fa807dd9fbaaa30d2c02391587a2ea6d27d2950795d";

    fn release(version: &str) -> Value {
        let filename = format!("DragonGirl-Rust-Setup-V{version}-x64-20270101.exe");
        json!({
            "id":1, "url":format!("{API}/1"), "html_url":format!("{PAGE}/tag/v{version}"),
            "tag_name":format!("v{version}"), "draft":false, "prerelease":false,
            "published_at":"2027-01-01T10:00:00Z",
            "assets":[{
                "id":2, "url":format!("{API}/assets/2"), "name":filename,
                "state":"uploaded", "size":6, "digest":format!("sha256:{HASH}"),
                "browser_download_url":format!("{PAGE}/download/v{version}/{filename}")
            }]
        })
    }

    fn next() -> String {
        let [a, b, c] = parse_version(env!("CARGO_PKG_VERSION")).unwrap();
        format!("{a}.{b}.{}", c + 1)
    }

    #[test]
    fn only_install_the_newer_release_confirmed_by_the_user() {
        let v = next();
        let package = release(&v);
        let metadata = package.to_string();
        let installer = select(metadata.as_bytes(), &v).unwrap();
        assert_eq!(installer.sha256, HASH);
        assert_eq!(installer.url, package["assets"][0]["browser_download_url"]);
        assert!(select(metadata.as_bytes(), "99.9.9").is_err());
        for version in [
            env!("CARGO_PKG_VERSION"),
            "0.0.1",
            "9.0.0-rc1",
            "../9.0.0",
            "v9.0.0",
        ] {
            assert!(select(release(version).to_string().as_bytes(), version).is_err());
        }
        for (pointer, value) in [
            ("/prerelease", json!(true)),
            ("/draft", json!(true)),
            (
                "/url",
                json!("https://api.github.com/repos/other/other/releases/1"),
            ),
            (
                "/html_url",
                json!("https://github.com/other/other/releases/tag/v9.9.9"),
            ),
            ("/published_at", Value::Null),
            ("/assets/0/url", json!(format!("{API}/assets/3"))),
            ("/assets/0/state", json!("new")),
            ("/assets/0/digest", Value::Null),
            (
                "/assets/0/digest",
                json!(format!("sha256:{}g", &HASH[..63])),
            ),
            ("/assets/0/digest", json!(format!("sha1:{HASH}"))),
            (
                "/assets/0/name",
                json!(format!("DragonGirl-Rust-Setup-V{v}-x64-20270230.exe")),
            ),
            (
                "/assets/0/name",
                json!(format!("DragonGirl-Rust-Setup-V{v}-x64-20270101.exe.bak")),
            ),
            (
                "/assets/0/browser_download_url",
                json!("https://github.com/other/other"),
            ),
            ("/assets/0/size", json!(MAX_INSTALLER + 1)),
            ("/assets/0/size", json!(0)),
            (
                "/assets",
                json!([package["assets"][0], package["assets"][0]]),
            ),
        ] {
            let mut bad = package.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(select(bad.to_string().as_bytes(), &v).is_err(), "{pointer}");
        }
    }

    #[test]
    fn streaming_download_rejects_short_extra_interrupted_and_corrupted_data() {
        let v = next();
        let package = select(release(&v).to_string().as_bytes(), &v).unwrap();
        let mut file = tempfile::tempfile().unwrap();
        let mut progress = Vec::new();
        transfer(&b"MZtest"[..], &mut file, &package, |i, n| {
            progress.push((i, n))
        })
        .unwrap();
        assert_eq!(progress, [(0, 6), (6, 6)]);
        file.rewind().unwrap();
        let mut contents = Vec::new();
        file.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, b"MZtest");
        for input in ["MZtes", "MZtest!", "MZtesx", "xZtest", "Mxtest"] {
            let mut tmp = tempfile::tempfile().unwrap();
            assert!(transfer(input.as_bytes(), &mut tmp, &package, |_, _| {}).is_err());
            assert!(tmp.metadata().unwrap().len() <= package.size);
        }
        let mut tmp = tempfile::tempfile().unwrap();
        let split = (&b"M"[..]).chain(&b"Ztest"[..]);
        transfer(split, &mut tmp, &package, |_, _| {}).unwrap();
        let mut tmp = tempfile::tempfile().unwrap();
        let mut reported = Vec::new();
        struct Slow;
        impl Read for Slow {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                if bytes.is_empty() {
                    return Ok(0);
                }
                bytes[0] = 0;
                Ok(1)
            }
        }
        let large = Installer {
            size: 512,
            url: String::new(),
            sha256: HASH.to_string(),
        };
        let contents = (&b"MZ"[..]).chain(Slow.take(large.size - 2));
        assert_eq!(
            transfer(contents, &mut tmp, &large, |i, _| reported.push(i)),
            Err("安装包 SHA-256 校验失败，已取消更新。")
        );
        assert!(reported.len() <= 101);
        assert_eq!(reported.last(), Some(&large.size));
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::TimedOut.into())
            }
        }
        let partial = Cursor::new(b"MZ").chain(Broken);
        let mut tmp = tempfile::tempfile().unwrap();
        assert_eq!(
            transfer(partial, &mut tmp, &package, |_, _| {}),
            Err(INCOMPLETE)
        );
    }

    #[test]
    fn only_https_github_asset_hosts_may_follow_the_pinned_link() {
        assert!(allowed_cdn(
            &Url::parse("https://release-assets.githubusercontent.com/a?b=c").unwrap()
        ));
        for bad in [
            "http://release-assets.githubusercontent.com/a",
            "https://user@objects.githubusercontent.com/a",
            "https://objects.githubusercontent.com:123/a",
            "https://objects.githubusercontent.com.example.com/a",
            "https://github.com/other/owner",
            "https://127.0.0.1/a",
        ] {
            assert!(!allowed_cdn(&Url::parse(bad).unwrap()));
        }
        assert_eq!(https_proxy("127.0.0.1:7890"), Some("127.0.0.1:7890"));
        assert_eq!(https_proxy("http=a:80;HTTPS=b:443"), Some("b:443"));
        assert_eq!(https_proxy("http=a:80"), None);
    }
}
