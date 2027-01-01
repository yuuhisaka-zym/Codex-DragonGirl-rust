use crate::backend::{Reply, Service};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
use windows::{
    core::{w, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::HWND,
        System::Com::*,
        UI::{Controls::Dialogs::*, Shell::*, WindowsAndMessaging::*},
    },
};

pub fn startup_error(message: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            w!("大肥龙 Rust · 启动失败"),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn folder(owner: HWND) -> Option<PathBuf> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let info = BROWSEINFOW {
            hwndOwner: owner,
            lpszTitle: w!("选择 Codex 数据目录（包含 sessions 文件夹）"),
            ulFlags: BIF_NEWDIALOGSTYLE | BIF_RETURNONLYFSDIRS | BIF_NONEWFOLDERBUTTON,
            ..Default::default()
        };
        let pidl = SHBrowseForFolderW(&info);
        let mut path = [0u16; 260];
        let valid = !pidl.is_null() && SHGetPathFromIDListW(pidl, &mut path).as_bool();
        CoTaskMemFree(Some(pidl.cast()));
        CoUninitialize();
        valid.then(|| {
            PathBuf::from(String::from_utf16_lossy(
                path.split(|c| *c == 0).next().unwrap(),
            ))
        })
    }
}

fn select(owner: HWND, save: bool, name: &str, extension: &str) -> Option<PathBuf> {
    let mut file = vec![0u16; 32768];
    for (target, source) in file.iter_mut().zip(name.encode_utf16()) {
        *target = source;
    }
    let filter: Vec<u16> = format!("数据文件 (*.{extension})\0*.{extension}\0\0")
        .encode_utf16()
        .collect();
    let ext = HSTRING::from(extension);
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrDefExt: PCWSTR(ext.as_ptr()),
        Flags: OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_PATHMUSTEXIST
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    let accepted = unsafe {
        if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
    };
    accepted.as_bool().then(|| {
        PathBuf::from(String::from_utf16_lossy(
            file.split(|c| *c == 0).next().unwrap(),
        ))
    })
}

fn iso_time(timestamp: &DateTime<Utc>) -> String {
    timestamp.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn usage_export(rows: Value, zone: &str, exported: DateTime<Utc>) -> Value {
    json!({"scope":"本机用量","timezone":zone,"exportedAt":iso_time(&exported),"rows":rows})
}

fn csv(rows: &Value) -> String {
    const COLUMNS: [&str; 13] = [
        "home",
        "thread",
        "time",
        "model",
        "tier",
        "project",
        "source",
        "input_tokens",
        "cached_input_tokens",
        "cache_write_input_tokens",
        "output_tokens",
        "reasoning_output_tokens",
        "total_tokens",
    ];
    let mut out = format!("\u{feff}{}\n", COLUMNS.join(","));
    for (index, row) in rows.as_array().into_iter().flatten().enumerate() {
        let cells = COLUMNS.map(|column| {
            let mut cell = match &row[column] {
                time if column == "time" => time
                    .as_i64()
                    .and_then(DateTime::<Utc>::from_timestamp_millis)
                    .map(|at| iso_time(&at))
                    .unwrap_or_default(),
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if cell.trim_start().starts_with(['+', '-', '=', '@']) {
                cell.insert(0, '\'');
            }
            format!("\"{}\"", cell.replace('"', "\"\""))
        });
        if index != 0 {
            out.push('\n');
        }
        out.push_str(&cells.join(","));
    }
    out
}

pub fn file_action(id: isize, service: &Service, key: &str, value: &Value) -> Reply {
    if service.fixture {
        return Err("演示模式不会读写外部文件".into());
    }
    let owner = HWND(id as _);
    match key {
        "add-home" => {
            let Some(path) = folder(owner) else {
                return Ok(json!(false));
            };
            service.call("add-home", json!({"path":path}))
        }
        "rebuild" => {
            let answer = unsafe {
                MessageBoxW(
                    Some(owner),
                    w!("将先备份新版数据库，再重新读取会话日志。继续重建吗？"),
                    w!("重建用量账本"),
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                )
            };
            if answer == IDYES {
                service.call("rebuild", json!({}))
            } else {
                Ok(json!(false))
            }
        }
        "import-settings" => {
            let Some(path) = select(owner, false, "", "json") else {
                return Ok(Value::Null);
            };
            let size = fs::metadata(&path).map_err(|_| "无法打开设置文件")?.len();
            if size > 1024 * 1024 {
                return Err("设置文件不能超过 1 MiB".into());
            }
            let input: Value = serde_json::from_slice(&fs::read(path).map_err(|_| "读取失败")?)
                .map_err(|_| "无效的 JSON 文件")?;
            if !input.is_object() {
                return Err("设置格式无效".into());
            }
            service.call("import-settings", json!({"settings":input}))
        }
        _ => {
            let (name, ext) = match key {
                "backup" => ("大肥龙-账本备份.sqlite", "sqlite"),
                "export-settings" => ("大肥龙-设置.json", "json"),
                "diagnostics" => ("大肥龙-诊断.json", "json"),
                "export-json" => ("大肥龙-用量.json", "json"),
                "export-csv" => ("大肥龙-用量.csv", "csv"),
                _ => return Err("不支持此操作".into()),
            };
            // The save dialog may remain open across a time-zone change.
            let zone = (key == "export-json").then(|| service.export_zone());
            let Some(path) = select(owner, true, name, ext) else {
                return Ok(json!(false));
            };
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case(ext))
            {
                return Err(format!("请使用 .{ext} 扩展名"));
            }
            if path.starts_with(&service.directory) {
                return Err("请将导出文件保存在应用数据目录之外".into());
            }
            if key == "backup" {
                return service.call("backup", json!({"path":path}));
            }
            let data = match key {
                "diagnostics" => service.call("command", json!({"command":"diagnostics"}))?,
                "export-settings" => service.call("snapshot", json!({}))?["settings"].clone(),
                _ => service.call("rows", json!({"filter":value}))?,
            };
            let content = if key == "export-csv" {
                csv(&data)
            } else {
                let wrapper = if let Some(zone) = zone {
                    usage_export(data, &zone, Utc::now())
                } else {
                    data
                };
                serde_json::to_string_pretty(&wrapper).map_err(|_| "导出格式错误")?
            };
            fs::write(path, content).map_err(|_| "保存失败，请检查文件权限")?;
            Ok(json!(true))
        }
    }
}

fn allowed(url: &str) -> bool {
    let Some(tail) = url.strip_prefix("https://") else {
        return false;
    };
    if !tail
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
        || tail.contains("..")
    {
        return false;
    }
    if let Some(post) = tail.strip_prefix("x.com/") {
        return post.split_once("/status/").is_some_and(|(name, id)| {
            !name.is_empty() && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
        });
    }
    crate::remote::is_release_page(url) || tail == "codex-resets.com/zh-CN"
}
pub fn open_url(owner: HWND, url: &str) -> Result<(), String> {
    if !allowed(url) {
        return Err("仅允许打开大肥龙 Rust 发布页与公告来源".into());
    }
    let result = unsafe {
        ShellExecuteW(
            Some(owner),
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (result.0 as isize) <= 32 {
        Err("无法打开浏览器".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csv_quotes_and_neutralizes_spreadsheet_formulas() {
        let text = csv(&json!([{"project":"  =test","thread":"a\"b"}]));
        assert!(text.contains("\"'  =test\""));
        assert!(text.contains("\"a\"\"b\""));
    }
    #[test]
    fn usage_exports_match_legacy_dates_and_metadata() {
        let at = DateTime::from_timestamp_millis(1_234).unwrap();
        let rows = json!([{"time":1234,"total_tokens":42}]);
        let sheet = csv(&rows);
        assert!(sheet.starts_with("\u{feff}home,thread,time,"));
        assert!(sheet.contains("\"1970-01-01T00:00:01.234Z\""));
        assert_eq!(
            usage_export(rows.clone(), "Asia/Shanghai", at),
            json!({"scope":"本机用量","timezone":"Asia/Shanghai","exportedAt":"1970-01-01T00:00:01.234Z","rows":rows})
        );
    }
    #[test]
    fn links_are_fixed_release_pages_or_announcements() {
        let page = "https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases";
        for suffix in ["", "/latest", "/tag/v1.2.3", "/tag/1.0.0"] {
            assert!(allowed(&format!("{page}{suffix}")));
        }
        for suffix in [
            "/tag/v1.0.3-rc.1",
            "/tag/vv1.2.3",
            "/tag/v01.2.3",
            "/tag/v1.2.3/../../other",
            "/download/v1.2.3/install.exe",
            "/latest?next=bad",
            ".evil/latest",
        ] {
            assert!(!allowed(&format!("{page}{suffix}")));
        }
        assert!(allowed("https://x.com/example/status/100"));
        assert!(allowed("https://codex-resets.com/zh-CN"));
        assert!(!allowed(
            "https://github.com/InhamiRei/Codex-DragonGirl/releases/tag/v1.11.2"
        ));
        assert!(!allowed(
            &page.replace("github.com", "github.com.evil.test")
        ));
        assert!(!allowed(&page.replace("https://", "http://")));
        assert!(!allowed("https://x.com.evil.test/example/status/100"));
        assert!(!allowed("file:///local"));
    }
}
