//! Native Codex app-server client. The executable and profile always come from
//! host discovery, never a path or command supplied by a WebView.
use super::AccountReply;
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, LazyLock,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

pub(super) const UNAVAILABLE: &str = "找不到可运行的 Codex CLI，请检查安装后刷新账户";
pub(super) const GENERIC: &str = "Codex 查询失败，请刷新或查看连接诊断";
pub(super) const LOGIN: &str = "登录状态失效，请在对应 Codex 实例重新登录";
pub(super) const LIMITED: &str = "查询被限流，稍后自动重试";
const CONNECTION: &str = "连接暂不可用，请检查该实例的代理或网络";
const UNSUPPORTED: &str = "当前 Codex 版本不支持这个查询";
const CANCELLED: &str = "查询已取消";
const RESPONSE_LIMIT: u64 = 4 * 1024 * 1024;
const ENV_NAMES: &[&str] = &[
    "HOME",
    "PATH",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LC_ALL",
    "SystemRoot",
    "WINDIR",
    "COMSPEC",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
];

type Output<T> = Result<T, &'static str>;

#[derive(Clone)]
pub(super) struct VerifiedCli {
    file: PathBuf,
    size: u64,
    modified: SystemTime,
    created: SystemTime,
}

impl VerifiedCli {
    fn unchanged(&self) -> bool {
        self.file.metadata().is_ok_and(|v| {
            v.is_file()
                && v.len() == self.size
                && v.modified().ok() == Some(self.modified)
                && v.created().ok() == Some(self.created)
        })
    }
}

fn gui_app(file: &Path) -> bool {
    let Some(parent) = file.parent() else {
        return true;
    };
    let resources = parent.join("resources");
    resources.join("app.asar").is_file() || resources.join("app").join("package.json").is_file()
}

fn native_files(dir: &Path) -> [PathBuf; 3] {
    let resources = dir.join("resources");
    [
        resources.join("codex.exe"),
        resources.join("codex-cli").join("bin").join("codex.exe"),
        dir.join("codex.exe"),
    ]
}

fn candidates(host: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(folder) = host.and_then(Path::parent) {
        dirs.push(folder.to_path_buf());
    }
    if let Some(paths) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&paths).filter(|p| p.is_absolute()));
    }
    let local = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    if let Some(root) = &local {
        dirs.push(root.join("Programs/Codex"));
    }
    let mut out = Vec::new();
    for dir in &dirs {
        out.extend(native_files(dir));
    }
    // npm also ships a native binary. We never run a .cmd script or Node.
    if let Some(root) = env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        dirs.insert(0, root.join("npm"));
    }
    for dir in dirs {
        let prefix = dir.join("node_modules/@openai");
        for pkg in [
            "codex",
            "codex-win32-x64",
            "codex/node_modules/@openai/codex-win32-x64",
        ] {
            for nested in ["bin", "codex"] {
                out.push(
                    prefix
                        .join(pkg)
                        .join("vendor/x86_64-pc-windows-msvc")
                        .join(nested)
                        .join("codex.exe"),
                );
            }
        }
    }
    if let Some(cache) = local.map(|root| root.join("OpenAI/Codex/bin")) {
        let mut cached = Vec::new();
        for folder in fs::read_dir(cache).into_iter().flatten().flatten() {
            if folder.file_type().is_ok_and(|t| t.is_dir()) {
                let file = folder.path().join("codex.exe");
                if let Ok(stamp) = file.metadata().and_then(|s| s.modified()) {
                    cached.push((stamp, file));
                }
            }
        }
        cached.sort_unstable_by_key(|(time, _)| std::cmp::Reverse(*time));
        out.extend(cached.into_iter().map(|(_, path)| path));
    }
    let mut seen = HashSet::new();
    out.retain(|p| p.is_absolute() && seen.insert(p.to_string_lossy().to_lowercase()));
    out
}

// The pipe reader and writer both run outside the timeout loop. Killing the
// child unblocks a paused read, and the parent always reaps its process handle.
fn run<T: Send + 'static>(
    file: &Path,
    args: &[&str],
    home: Option<&Path>,
    stop: &AtomicBool,
    seconds: u64,
    action: impl FnOnce(ChildStdin, ChildStdout) -> Output<T> + Send + 'static,
) -> Output<T> {
    if stop.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    let mut command = Command::new(file);
    command
        .env_clear()
        .args(args)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in ENV_NAMES {
        if let Some(v) = env::var_os(key).filter(|v| !v.is_empty()) {
            command.env(key, v);
        }
    }
    if let Some(path) = home {
        command.env("CODEX_HOME", path);
    }
    let mut child = command.spawn().map_err(|_| UNAVAILABLE)?;
    let (tx, rx) = mpsc::sync_channel(1);
    let started = Instant::now();
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let reader = thread::Builder::new()
        .name("codex-account-pipe".into())
        .spawn(move || {
            let _ = tx.send(action(stdin, stdout));
        });
    let result = loop {
        if reader.is_err() {
            break Err(GENERIC);
        }
        if stop.load(Ordering::Acquire) {
            break Err(CANCELLED);
        }
        if started.elapsed() >= Duration::from_secs(seconds) {
            break Err(CONNECTION);
        }
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(v) => break v,
            Err(mpsc::RecvTimeoutError::Disconnected) => break Err(GENERIC),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    // The version probe closes stdout just before process exit. Reaping it
    // normally avoids occasionally rejecting a valid CLI as a killed process.
    if home.is_none() && result.is_ok() {
        while !stop.load(Ordering::Acquire) && started.elapsed() < Duration::from_secs(seconds) {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return result,
                Ok(Some(_)) => return Err(UNAVAILABLE),
                Ok(None) => thread::sleep(Duration::from_millis(5)),
                Err(_) => break,
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    if home.is_none() {
        return Err(UNAVAILABLE);
    }
    result
}

pub(super) fn locate(
    host: Option<&Path>,
    cached: &mut Option<VerifiedCli>,
    stop: &AtomicBool,
) -> Output<PathBuf> {
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^codex-cli\s+\d+\.\d+\.\d+(?:[-+][\w.+-]+)?$").unwrap());
    let host_real = host.and_then(|p| p.canonicalize().ok());
    if let Some(cli) = cached
        .as_ref()
        .filter(|v| v.unchanged() && Some(&v.file) != host_real.as_ref() && !gui_app(&v.file))
    {
        return Ok(cli.file.clone());
    }
    *cached = None;
    for path in candidates(host) {
        if stop.load(Ordering::Acquire) {
            return Err(CANCELLED);
        }
        if !path.is_file() {
            continue;
        }
        let Ok(file) = path.canonicalize() else {
            continue;
        };
        if Some(&file) == host_real.as_ref()
            || gui_app(&file)
            || !file
                .file_name()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.eq_ignore_ascii_case("codex.exe"))
        {
            continue;
        }
        let Ok(info) = file.metadata() else { continue };
        let version = run(&file, &["--version"], None, stop, 3, |stdin, stdout| {
            drop(stdin);
            let mut text = String::new();
            stdout
                .take(16_385)
                .read_to_string(&mut text)
                .map_err(|_| UNAVAILABLE)?;
            if text.len() > 16_384 || !VERSION.is_match(text.trim()) {
                return Err(UNAVAILABLE);
            }
            Ok(())
        });
        if version.is_err() {
            continue;
        }
        if let (Ok(modified), Ok(created)) = (info.modified(), info.created()) {
            *cached = Some(VerifiedCli {
                file: file.clone(),
                size: info.len(),
                modified,
                created,
            });
        }
        return Ok(file);
    }
    Err(UNAVAILABLE)
}

// Upstream error bodies can include proxy details or account information.
// Only a small set of fixed diagnostics may cross the app-server boundary.
fn diagnostic(error: &Value) -> &'static str {
    let message = error["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|s| message.contains(s));
    let code = error["code"]
        .as_i64()
        .or_else(|| error["code"].as_str()?.parse().ok());
    match code {
        Some(401) => LOGIN,
        Some(429) => LIMITED,
        Some(-32601) => UNSUPPORTED,
        _ if any(&[
            "401",
            "unauthorized",
            "refresh.token",
            "refresh_token",
            "refresh token",
            "authentication",
        ]) =>
        {
            LOGIN
        }
        _ if any(&[
            "429",
            "too many requests",
            "rate limit exceeded",
            "rate limit reached",
            "rate_limited",
        ]) =>
        {
            LIMITED
        }
        _ if any(&[
            "sending request",
            "connect",
            "network",
            "timeout",
            "timed out",
            "deadline",
        ]) =>
        {
            CONNECTION
        }
        _ if any(&["method not found", "-32601"]) => UNSUPPORTED,
        _ => GENERIC,
    }
}

fn send(w: &mut impl Write, data: Value) -> Output<()> {
    writeln!(w, "{data}")
        .and_then(|_| w.flush())
        .map_err(|_| GENERIC)
}

fn exchange(mut w: impl Write, mut r: impl BufRead, activity: bool) -> Output<AccountReply> {
    send(
        &mut w,
        json!({"id":1,"method":"initialize","params":{
        "clientInfo":{"name":"dragongirl","title":"GPT龙娘","version":env!("CARGO_PKG_VERSION")},
        "capabilities":{"experimentalApi":false}}}),
    )?;
    let mut initialized = false;
    let account_id = if activity { 5 } else { 2 };
    let mut quota_id = 3;
    let mut account = Value::Null;
    let mut quota = Value::Null;
    let mut unavailable = false;
    let mut needs_login = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = (&mut r)
            .take(RESPONSE_LIMIT + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| GENERIC)?;
        if n == 0 || n as u64 > RESPONSE_LIMIT {
            return Err(GENERIC);
        }
        let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if !msg["method"].is_null() {
            continue;
        }
        let Some(id) = msg["id"].as_i64() else {
            continue;
        };
        let err = &msg["error"];
        if !initialized {
            if id != 1 {
                continue;
            }
            if !err.is_null() {
                return Err(diagnostic(err));
            }
            initialized = true;
            send(&mut w, json!({"method":"initialized","params":{}}))?;
            let query = if activity {
                json!({"id":5,"method":"account/usage/read"})
            } else {
                json!({"id":2,"method":"account/read","params":{"refreshToken":false}})
            };
            send(&mut w, query)?;
            send(
                &mut w,
                json!({"id":3,"method":"account/rateLimits/read","params":{"excludeResetCreditDetails":activity}}),
            )?;
        } else if id == account_id {
            account = msg;
        } else if id == quota_id {
            let code = err["code"].as_i64();
            unavailable = code == Some(-32600) && err["data"]["reason"] == "usageUnavailable";
            needs_login = code == Some(-32600)
                && matches!(
                    err["message"].as_str(),
                    Some(
                        "chatgpt authentication required to read rate limits"
                            | "codex account authentication required to read rate limits"
                    )
                );
            if quota_id == 3
                && !unavailable
                && !needs_login
                && matches!(code, Some(-32600 | -32602))
            {
                quota_id = 4;
                send(
                    &mut w,
                    json!({"id":4,"method":"account/rateLimits/read","params":null}),
                )?;
                continue;
            }
            quota = msg;
        }
        if account.is_null() || quota.is_null() {
            continue;
        }
        if !account["error"].is_null() && (activity || quota["result"].is_null()) {
            return Err(diagnostic(&account["error"]));
        }
        let result = &account["result"];
        if needs_login
            && (result["account"]["type"] == "apiKey" || result["requiresOpenaiAuth"] == false)
        {
            unavailable = true;
        }
        if activity && !quota["error"].is_null() {
            return Err(diagnostic(&quota["error"]));
        }
        return Ok(AccountReply {
            account: result["account"].clone(),
            daily: result["dailyUsageBuckets"].clone(),
            quota: quota["result"].take(),
            unavailable,
            error: (!unavailable && !quota["error"].is_null()).then(|| diagnostic(&quota["error"])),
        });
    }
}

pub(super) fn query(
    file: &Path,
    home: &Path,
    activity: bool,
    stop: &AtomicBool,
) -> Output<AccountReply> {
    run(
        file,
        &["app-server", "--stdio"],
        Some(home),
        stop,
        15,
        move |stdin, stdout| exchange(stdin, BufReader::new(stdout), activity),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefer_packaged_cli_and_skip_both_desktop_entry_points() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp
            .path()
            .join("WindowsApps")
            .join("Codex sample")
            .join("app");
        fs::create_dir_all(dir.join("resources")).unwrap();
        fs::write(dir.join("resources").join("app.asar"), "").unwrap();
        let cli = dir.join("resources").join("codex.exe");
        fs::write(&cli, "").unwrap();
        for name in ["ChatGPT.exe", "Codex.exe"] {
            let app = dir.join(name);
            fs::write(&app, "").unwrap();
            let host = json!({"pid":123,"appPath":app});
            let path = super::super::host_path(&host).unwrap();
            let [preferred, _, fallback] = native_files(path.parent().unwrap());
            assert_eq!(preferred, cli);
            assert!(gui_app(&fallback));
            assert!(!gui_app(&preferred.canonicalize().unwrap()));
        }
        assert!(super::super::host_path(&json!({"appPath":"..\\codex.exe"})).is_none());
        assert!(super::super::host_path(&json!({"appPath":dir.join("electron.exe")})).is_none());
    }
    fn reply(input: &[Value], activity: bool) -> (Output<AccountReply>, Vec<Value>) {
        let input = input.iter().map(|v| format!("{v}\n")).collect::<String>();
        let mut sent = Vec::new();
        let out = exchange(&mut sent, input.as_bytes(), activity);
        let sent = String::from_utf8(sent)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        (out, sent)
    }
    #[test]
    fn handshake_supports_old_servers_and_out_of_order_messages() {
        let (result, req) = reply(
            &[
                json!({"id":1,"result":{}}),
                json!({"method":"notice"}),
                json!({"id":3,"error":{"code":-32602}}),
                json!({"id":4,"result":{"rateLimits":{},"accountId":"sample"}}),
                json!({"id":2,"result":{"account":{"type":"chatgpt","planType":"plus"}}}),
            ],
            false,
        );
        assert_eq!(result.unwrap().quota["accountId"], "sample");
        assert_eq!(req.len(), 5);
        assert_eq!(req[2]["params"]["refreshToken"], false);
        assert_eq!(
            req[4],
            json!({"id":4,"method":"account/rateLimits/read","params":null})
        );
    }
    #[test]
    fn provider_distinction_and_redaction() {
        for (kind, unavailable) in [("apiKey", true), ("chatgpt", false)] {
            let (r, sent) = reply(
                &[
                    json!({"id":1,"result":{}}),
                    json!({"id":3,"error":{"code":-32600,"message":"chatgpt authentication required to read rate limits"}}),
                    json!({"id":2,"result":{"account":{"type":kind}}}),
                ],
                false,
            );
            let r = r.unwrap();
            assert_eq!(r.unavailable, unavailable);
            assert_eq!(r.error, (!unavailable).then_some(LOGIN));
            assert_eq!(sent.len(), 4);
        }
        assert_eq!(
            diagnostic(&json!({"code":429,"message":"private"})),
            LIMITED
        );
        assert_eq!(diagnostic(&json!({"message":"private"})), GENERIC);
    }
    #[test]
    fn activity_is_bound_to_quota_response_from_the_same_session() {
        let (r, sent) = reply(
            &[
                json!({"id":1,"result":{}}),
                json!({"id":5,"result":{"dailyUsageBuckets":[{"startDate":"2026-01-01","tokens":10}]}}),
                json!({"id":3,"result":{"accountId":"current"}}),
            ],
            true,
        );
        let r = r.unwrap();
        assert_eq!(sent[2]["method"], "account/usage/read");
        assert_eq!(sent[3]["params"]["excludeResetCreditDetails"], true);
        assert_eq!(r.daily[0]["tokens"], 10);
        assert_eq!(r.quota["accountId"], "current");
    }
}
