//! Only the current user's explicit startup choice for this installation.
use std::{
    env, io,
    path::{Path, PathBuf},
};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
    types::ToRegValue,
    RegKey, RegValue,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Codex DragonGirl Rust Startup";
const MAX_COMMAND: usize = 260;

fn executable() -> Result<PathBuf, String> {
    env::current_exe().map_err(|e| format!("无法获取挂件路径，{e}"))
}

fn command(exe: &Path, mode: &str) -> Result<Option<String>, String> {
    let flag = match mode {
        "manual" => return Ok(None),
        "login" => "--dg-startup=login",
        "codex" => "--watch-codex",
        _ => return Err("无法识别启动方式".into()),
    };
    let path = exe
        .to_str()
        .filter(|s| exe.is_absolute() && !s.contains(['"', '\0', '\r', '\n']))
        .ok_or("无法使用当前程序路径设置登录启动")?;
    let value = format!(r#""{path}" {flag}"#);
    // Windows limits the entire Run command, including quotes and arguments.
    if value.encode_utf16().count() > MAX_COMMAND {
        return Err("启动命令超过 Windows 的 260 字符限制，请将挂件移至较短的路径".into());
    }
    Ok(Some(value))
}

pub(super) fn desired(mode: &str) -> Result<Option<String>, String> {
    command(&executable()?, mode)
}

// Compare the raw REG_SZ representation so malformed text, expandable strings,
// extra arguments and commands belonging to another installation are untouched.
fn owned(exe: &Path, raw: &RegValue<'_>) -> Result<String, String> {
    ["login", "codex"]
        .into_iter()
        .filter_map(|mode| command(exe, mode).ok().flatten())
        .find(|s| &s.to_reg_value() == raw)
        .ok_or_else(|| "同名登录项与当前挂件不匹配，已保留原值".into())
}

fn optional<T>(result: io::Result<T>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法访问当前用户的登录项，{e}")),
    }
}

fn read_from(key: &RegKey, exe: &Path) -> Result<Option<String>, String> {
    optional(key.get_raw_value(NAME))?
        .map(|raw| owned(exe, &raw))
        .transpose()
}

pub(super) fn read() -> Result<Option<String>, String> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let Some(key) = optional(user.open_subkey_with_flags(RUN, KEY_QUERY_VALUE))? else {
        return Ok(None);
    };
    read_from(&key, &executable()?)
}

// Both applying a mode and restoring an earlier read() use this checked path.
pub(super) fn set(value: Option<&str>) -> Result<(), String> {
    let exe = executable()?;
    if let Some(command) = value {
        owned(&exe, &command.to_reg_value())?;
    }
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let flags = KEY_QUERY_VALUE | KEY_SET_VALUE;
    let key = match optional(user.open_subkey_with_flags(RUN, flags))? {
        Some(key) => key,
        None if value.is_none() => return Ok(()),
        None => {
            user.create_subkey_with_flags(RUN, flags)
                .map_err(|e| format!("无法创建当前用户的登录项，{e}"))?
                .0
        }
    };
    if read_from(&key, &exe)?.as_deref() == value {
        return Ok(());
    }
    match value {
        Some(command) => key.set_value(NAME, &command),
        None => key.delete_value(NAME),
    }
    .map_err(|e| format!("无法更新挂件登录项，{e}"))?;
    if read_from(&key, &exe)?.as_deref() != value {
        return Err("挂件登录项与设置不一致，请检查 Windows 启动应用设置".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\用户 目录\DragonGirl-Rust.exe";

    #[test]
    fn only_supported_modes_produce_quoted_commands() {
        let exe = Path::new(EXE);
        assert_eq!(command(exe, "manual").unwrap(), None);
        for (mode, expected) in [
            (
                "login",
                r#""C:\用户 目录\DragonGirl-Rust.exe" --dg-startup=login"#,
            ),
            (
                "codex",
                r#""C:\用户 目录\DragonGirl-Rust.exe" --watch-codex"#,
            ),
        ] {
            assert_eq!(command(exe, mode).unwrap().as_deref(), Some(expected));
            assert_eq!(owned(exe, &expected.to_reg_value()).unwrap(), expected);
        }
        assert!(command(exe, "--watch-codex").is_err());
        assert!(command(Path::new("relative.exe"), "login").is_err());
        assert!(command(Path::new(r#"C:\bad"name.exe"#), "codex").is_err());
    }

    #[test]
    fn run_limit_counts_utf16_and_includes_arguments() {
        let base = command(Path::new(r"C:\x.exe"), "login").unwrap().unwrap();
        let room = MAX_COMMAND - base.encode_utf16().count();
        let padded = "龙".repeat(room - 2);
        let path = format!(r"C:\{padded}🐉x.exe");
        assert!(command(Path::new(&path), "login").is_ok());
        let longer = format!(r"C:\{padded}🐉xx.exe");
        assert!(command(Path::new(&longer), "login").is_err());
    }

    #[test]
    fn rejects_foreign_and_malformed_values_without_opening_the_registry() {
        let exe = Path::new(EXE);
        for foreign in [
            r#""D:\DragonGirl-Rust.exe" --watch-codex"#,
            r#""C:\用户 目录\DragonGirl-Rust.exe" --watch-codex --extra"#,
            r#""C:\用户 目录\DragonGirl-Rust.exe" --startup"#,
            "",
        ] {
            assert!(owned(exe, &foreign.to_reg_value()).is_err());
        }
        let value = command(exe, "login").unwrap().unwrap();
        let mut raw = value.to_reg_value();
        raw.vtype = winreg::enums::REG_EXPAND_SZ;
        assert!(owned(exe, &raw).is_err());
        raw.vtype = winreg::enums::REG_SZ;
        raw.bytes.to_mut().push(0);
        assert!(owned(exe, &raw).is_err());
    }
}
