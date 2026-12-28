use crate::storage;
use chrono::{NaiveDate, Utc};
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path, sync::LazyLock};

static DEFAULTS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("default-settings.json")).expect("bundled settings")
});
const HAIR: &[&str] = &[
    "loose",
    "ponytail",
    "twin-tails",
    "side-braid",
    "double-buns",
    "straight-bangs",
];
const OUTFITS: &[&str] = &[
    "white",
    "moonlit-gala",
    "pumpkin-witch",
    "crimson-count",
    "mint-ghost",
    "pine-plaid",
    "midnight-duffle",
    "gingerbread-baker",
    "milk-lamb",
    "berry-lamb",
    "plump-fish",
];
const SWITCHES: &[&str] = &["snapEnabled", "speechEnabled"];

pub fn system_zone() -> String {
    iana_time_zone::get_timezone()
        .ok()
        .filter(|s| s.parse::<Tz>().is_ok())
        .unwrap_or_else(|| "UTC".into())
}

pub fn zone(settings: &Value, system: &str) -> Tz {
    settings["timezone"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| system.parse().ok())
        .unwrap_or(chrono_tz::UTC)
}
pub fn quiet(settings: &Value, tz: Tz) -> bool {
    let (Some(start), Some(end)) = (
        settings["quietStart"].as_str(),
        settings["quietEnd"].as_str(),
    ) else {
        return false;
    };
    if start.is_empty() || end.is_empty() {
        return false;
    }
    let now = Utc::now().with_timezone(&tz).format("%H:%M").to_string();
    if start < end {
        now.as_str() >= start && now.as_str() < end
    } else {
        now.as_str() >= start || now.as_str() < end
    }
}
fn trimmed(v: &Value, limit: usize) -> Value {
    Value::String(v.as_str().unwrap_or_default().chars().take(limit).collect())
}
fn one_of(v: &Value, items: &[&str]) -> bool {
    v.as_str().is_some_and(|s| items.contains(&s))
}
fn limit(v: &Value, lo: f64, hi: f64) -> Value {
    let n = v.as_f64().unwrap_or(lo);
    if n < lo {
        json!(lo)
    } else if n > hi {
        json!(hi)
    } else {
        v.clone()
    }
}
fn color(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim().strip_prefix('#')?;
    (s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", s.to_ascii_lowercase()))
}
// The legacy launchAtLogin flag is output only. It never grants permission
// to start the Rust app automatically.
pub fn startup_mode(settings: &Value) -> &'static str {
    match settings["startupMode"].as_str() {
        Some("login") => "login",
        Some("codex") => "codex",
        _ => "manual",
    }
}

pub fn normalize(input: &Value) -> Value {
    normalize_with_startup(input, startup_mode(input))
}

pub fn normalize_legacy(input: &Value) -> Value {
    normalize_with_startup(input, "manual")
}

fn normalize_with_startup(input: &Value, startup: &str) -> Value {
    let mut d = DEFAULTS.clone();
    for (k, v) in d.as_object_mut().unwrap() {
        if v.is_boolean() && input[k].is_boolean() {
            *v = input[k].clone();
        }
    }
    d["multiplePets"] = json!(false);
    d["startupMode"] = json!(startup);
    d["launchAtLogin"] = json!(startup == "login");
    // The dashboard sends strings, while exported fixed scales are numbers.
    let scale = &input["bubbleScale"];
    let scale = scale
        .as_f64()
        .or_else(|| scale.as_str()?.trim().parse::<f64>().ok());
    if let Some(fixed) = scale.filter(|n| [1., 1.25, 1.5].contains(n)) {
        d["bubbleScale"] = json!(fixed);
    }
    for (key, min, max) in [
        ("refreshSeconds", 30., 3600.),
        ("scanSeconds", 5., 300.),
        ("taskCheckSeconds", 2., 60.),
        ("volume", 0., 1.),
        ("lowQuota", 0., 100.),
        ("bubbleSeconds", 1., 120.),
        ("tokenBudget", 0., 1e15),
        ("costBudget", 0., 1e8),
        ("exchangeRate", 0.001, 10000.),
        ("retentionDays", 0., 3650.),
    ] {
        if input[key].is_number() {
            d[key] = limit(&input[key], min, max)
        }
    }
    for (key, values) in [
        ("mode", &["desktop", "follow"][..]),
        ("dashboardTheme", &["light", "dark", "system"]),
        ("renderMode", &["normal", "low-memory"]),
        ("dragonFrameRate", &["auto", "native", "eco"]),
        ("currency", &["USD", "CNY"]),
        ("dragonHairstyleId", HAIR),
        ("dragonOutfitId", OUTFITS),
    ] {
        if one_of(&input[key], values) {
            d[key] = input[key].clone()
        }
    }
    for k in ["selectedHome", "bubbleTemplate"] {
        if input[k].is_string() {
            d[k] = trimmed(&input[k], 2000)
        }
    }
    if one_of(
        &d["bubbleTemplate"],
        &[
            "{name} · {plan}\n{quota}\n今日 {tokens} tokens · {status}",
            "{实例} · {套餐}\n{额度}\n今日 {今日用量} 词元 · {任务状态}",
            "{实例} · {套餐}\n{额度}\n今日 {今日用量} Tokens · {任务状态}",
            "{套餐}\n{额度}\n今日 {今日用量} Tokens · {任务状态}",
        ],
    ) {
        d["bubbleTemplate"] = DEFAULTS["bubbleTemplate"].clone()
    }
    for k in ["quietStart", "quietEnd"] {
        if input[k]
            .as_str()
            .is_some_and(|s| s.len() == 5 && chrono::NaiveTime::parse_from_str(s, "%H:%M").is_ok())
        {
            d[k] = input[k].clone()
        }
    }
    if input["timezone"]
        .as_str()
        .and_then(|s| s.parse::<Tz>().ok())
        .is_some()
    {
        d["timezone"] = input["timezone"].clone()
    }
    for k in ["hiddenHomes", "manualHomes"] {
        let mut paths = HashSet::new();
        d[k] = Value::Array(
            input[k]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| {
                    v.as_str().is_some_and(|s| {
                        (k == "hiddenHomes" || Path::new(s).is_absolute())
                            && paths.insert(s.to_ascii_lowercase())
                    })
                })
                .cloned()
                .collect(),
        );
    }
    for (k, v) in input["aliases"].as_object().into_iter().flatten() {
        if Path::new(k).is_absolute() && v.is_string() {
            d["aliases"][k] = trimmed(v, 60)
        }
    }
    for (k, v) in input["followOffsets"].as_object().into_iter().flatten() {
        if Path::new(k).is_absolute() && v["x"].is_number() && v["y"].is_number() {
            d["followOffsets"][k] = json!({"x":limit(&v["x"],0.,1.),"y":limit(&v["y"],0.,1.)})
        }
    }
    let legacy = match input["dragonEyeId"].as_str() {
        Some("blue") => Some("#739db9"),
        Some("green") => Some("#73b29c"),
        Some("amber") => Some("#bd9868"),
        Some("rose") => Some("#ba7b9e"),
        _ => None,
    };
    if let Some(s) = legacy
        .map(str::to_owned)
        .or_else(|| color(&input["dragonEyeColor"]))
    {
        d["dragonEyeColor"] = json!(s);
        if legacy.is_some() || input["dragonEyeId"] == "custom" {
            d["dragonEyeId"] = json!("custom")
        }
    }
    for k in DEFAULTS["eventSounds"].as_object().unwrap().keys() {
        if input["eventVolumes"][k].is_number() {
            d["eventVolumes"][k] = limit(&input["eventVolumes"][k], 0., 1.)
        }
        if one_of(
            &input["eventSounds"][k],
            &[
                "ya1",
                "ya2",
                "d1",
                "d2",
                "cost_a",
                "end_a",
                "ask_a",
                "approve_a",
                "update-chime",
                "exp_orb",
            ],
        ) {
            d["eventSounds"][k] = input["eventSounds"][k].clone()
        }
    }
    // Match the original migration of the old paired default levels.
    if one_of(&input["soundTheme"], &["crystal", "soft", "arcade"])
        && ["press", "release"].iter().all(|key| {
            input["eventSounds"][*key]
                .as_str()
                .unwrap_or_default()
                .is_empty()
        })
        && input["eventVolumes"]["press"].as_f64() == Some(0.65)
        && input["eventVolumes"]["release"].as_f64() == Some(0.5)
    {
        d["eventVolumes"]["press"] = json!(1);
        d["eventVolumes"]["release"] = json!(1);
    }
    for (k, v) in input["prices"].as_object().into_iter().flatten() {
        if k.chars().count() >= 120
            || !["input", "cached", "output"]
                .iter()
                .all(|f| v[*f].as_f64().is_some_and(|n| n >= 0.))
        {
            continue;
        }
        if !v["effective"].is_null() && !v["effective"].is_string() {
            continue;
        }
        let date = v["effective"].as_str().unwrap_or("");
        if !date.is_empty()
            && NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err()
            && chrono::DateTime::parse_from_rfc3339(date).is_err()
        {
            continue;
        }
        let number =
            |key: &str, fallback: f64, max: f64| v[key].as_f64().unwrap_or(fallback).clamp(0., max);
        d["prices"][k] = json!({"input":v["input"],"output":v["output"],"cached":v["cached"],"effective":date,"source":"用户设置",
          "cacheWrite":number("cacheWrite",v["input"].as_f64().unwrap(),1e6),"fast":number("fast",1.,100.),"flex":number("flex",1.,100.)});
    }
    d
}
pub fn appearance(old: &Value, patch: &Value) -> Value {
    let empty = Value::Null;
    let prev = if old["version"] == 1 { old } else { &empty };
    let mut d =
        json!({"version":1,"scale":1,"snapEnabled":true,"speechEnabled":true,"placement":null});
    for v in [prev, patch] {
        if v["scale"].is_number() {
            d["scale"] = limit(&v["scale"], 0.5, 1.5)
        }
        for k in SWITCHES {
            if v[*k].is_boolean() {
                d[*k] = v[*k].clone()
            }
        }
    }
    let place = &prev["placement"];
    if place["displayId"].is_string()
        && ["horizontal", "vertical"].iter().all(|k| {
            let a = &place[*k];
            a["ratio"].is_number() && (a["edge"].is_null() || one_of(&a["edge"], &["start", "end"]))
        })
    {
        d["placement"] = json!({"displayId":trimmed(&place["displayId"],80)});
        for k in ["horizontal", "vertical"] {
            d["placement"][k] =
                json!({"edge":place[k]["edge"],"ratio":limit(&place[k]["ratio"],0.,1.)})
        }
    }
    if let Some(items) = prev["sharedSwitches"].as_array() {
        d["sharedSwitches"] = Value::Array(
            items
                .iter()
                .filter(|i| one_of(i, SWITCHES))
                .cloned()
                .collect(),
        );
    }
    d
}

#[derive(Clone)]
pub struct Preferences {
    pub settings: Value,
    pub appearance: Value,
    imported: Vec<Value>,
}
impl Preferences {
    pub fn load(dir: &Path) -> Result<Self, String> {
        Ok(Self {
            settings: normalize(&storage::preferences(&dir.join("settings.json"))?),
            appearance: appearance(
                &storage::preferences(&dir.join("preferences.json"))?,
                &Value::Null,
            ),
            imported: Vec::new(),
        })
    }
    pub fn change(
        &mut self,
        dir: &Path,
        cmd: &str,
        v: &Value,
        fixture: bool,
    ) -> Result<Value, String> {
        let mut next = self.settings.clone();
        match cmd {
            "follow-offset" => {
                let home = v["home"]
                    .as_str()
                    .filter(|h| Path::new(h).is_absolute())
                    .ok_or("无效的跟随账号")?;
                let [x, y]: [f64; 2] =
                    serde_json::from_value(v["offset"].clone()).map_err(|_| "无效的跟随位置")?;
                next["followOffsets"][home] = json!({"x":x,"y":y});
            }
            "import-settings" => {
                // A backup may be from another installation. Keep the local
                // mode in the preview until the user explicitly edits it.
                let s = normalize_with_startup(v, startup_mode(&self.settings));
                self.imported = s["manualHomes"].as_array().unwrap().clone();
                return Ok(s);
            }
            "appearance" => {
                let next = appearance(&self.appearance, v);
                storage::write(&dir.join("preferences.json"), &next)?;
                self.appearance = next.clone();
                return Ok(next);
            }
            "mode" if one_of(v, &["desktop", "follow"]) => next["mode"] = v.clone(),
            "select-character" if v == "dragon" => {}
            "dragon-equipment" => {
                let id = &v["itemId"];
                match v["slotId"].as_str() {
                    Some("hair") if one_of(id, HAIR) => next["dragonHairstyleId"] = id.clone(),
                    Some("clothes") if one_of(id, OUTFITS) => next["dragonOutfitId"] = id.clone(),
                    Some("eyes") if one_of(id, &["purple", "custom"]) => {
                        if id == "custom" {
                            next["dragonEyeColor"] =
                                json!(color(&v["color"]).ok_or("请输入六位十六进制颜色")?)
                        }
                        next["dragonEyeId"] = id.clone();
                    }
                    _ => return Err("无效的龙娘装扮".into()),
                }
            }
            "settings" | "replace-settings" if v.is_object() => {
                next = normalize(v);
                if cmd == "settings" {
                    for k in [
                        "manualHomes",
                        "followOffsets",
                        "dragonHairstyleId",
                        "dragonOutfitId",
                        "dragonEyeId",
                        "dragonEyeColor",
                    ] {
                        next[k] = self.settings[k].clone()
                    }
                } else if next["manualHomes"].as_array().unwrap().iter().any(|home| {
                    !self.settings["manualHomes"]
                        .as_array()
                        .unwrap()
                        .contains(home)
                        && !self.imported.contains(home)
                }) {
                    return Err("请通过目录选择器或导入设置添加 Codex 目录".into());
                }
                if fixture {
                    next["manualHomes"] = json!([])
                }
            }
            "add-home"
                if !fixture
                    && v.as_str()
                        .is_some_and(|x| Path::new(x).is_absolute() && Path::new(x).is_dir()) =>
            {
                next["manualHomes"].as_array_mut().unwrap().push(v.clone());
                next["hiddenHomes"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|h| h != v);
            }
            _ => return Err("无效的偏好设置".into()),
        }
        let next = normalize(&next);
        storage::write(&dir.join("settings.json"), &next)?;
        if cmd == "replace-settings" {
            self.imported.clear()
        }
        self.settings = next.clone();
        Ok(next)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_flag_and_invalid_modes_cannot_enable_startup() {
        for input in [
            Value::Null,
            json!({"launchAtLogin":true}),
            json!({"startupMode":null,"launchAtLogin":true}),
            json!({"startupMode":true}),
            json!({"startupMode":1}),
            json!({"startupMode":"LOGIN"}),
            json!({"startupMode":" codex "}),
            json!({"startupMode":"--startup"}),
            json!({"startupMode":["login"]}),
            json!({"startupMode":{"mode":"codex"}}),
        ] {
            let clean = normalize(&input);
            assert_eq!(clean["startupMode"], "manual");
            assert_eq!(clean["launchAtLogin"], false);
        }
    }

    #[test]
    fn startup_update_reminder_defaults_on_and_keeps_saved_choice() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        storage::write(&dir.join("settings.json"), &json!({"startupMode":"codex"})).unwrap();
        let mut prefs = Preferences::load(dir).unwrap();
        assert_eq!(prefs.settings["startupUpdateReminder"], true);
        for enabled in [false, true] {
            let mut draft = prefs.settings.clone();
            draft["startupUpdateReminder"] = json!(enabled);
            prefs.change(dir, "settings", &draft, false).unwrap();
            prefs = Preferences::load(dir).unwrap();
            assert_eq!(prefs.settings["startupUpdateReminder"], enabled);
            assert_eq!(prefs.settings["startupMode"], "codex");
        }
    }

    #[test]
    fn update_alerts_and_audio_are_independent_and_persist_with_old_preferences() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let old = json!({
            "volume": 0.42, "eventVolumes": {"complete": 0.5},
            "eventSounds": {"complete": "ask_a"}, "startupUpdateReminder": false
        });
        storage::write(&dir.join("settings.json"), &old).unwrap();
        let mut prefs = Preferences::load(dir).unwrap();
        assert_eq!(prefs.settings["updateNotifications"], true);
        assert_eq!(prefs.settings["updateSound"], true);
        assert_eq!(prefs.settings["eventSounds"]["update"], "update-chime");
        assert_eq!(prefs.settings["eventVolumes"]["update"].as_f64(), Some(1.0));
        for (notify, sound, file, level) in [
            (false, true, "ya2", 0.45),
            (true, false, "cost_a", 0.0),
            (true, true, "update-chime", 1.0),
        ] {
            let mut draft = prefs.settings.clone();
            draft["updateNotifications"] = json!(notify);
            draft["updateSound"] = json!(sound);
            draft["eventSounds"]["update"] = json!(file);
            draft["eventSounds"]["quota"] = json!("update-chime");
            draft["eventVolumes"]["update"] = json!(level);
            prefs.change(dir, "settings", &draft, false).unwrap();
            prefs = Preferences::load(dir).unwrap();
            let saved = &prefs.settings;
            assert_eq!(saved["startupUpdateReminder"], false);
            assert_eq!(saved["updateNotifications"], notify);
            assert_eq!(saved["updateSound"], sound);
            assert_eq!(saved["eventSounds"]["update"], file);
            assert_eq!(saved["eventVolumes"]["update"].as_f64(), Some(level));
            assert_eq!(saved["eventSounds"]["quota"], "update-chime");
            assert_eq!(saved["volume"], 0.42);
            assert_eq!(saved["eventVolumes"]["complete"], 0.5);
            assert_eq!(saved["eventSounds"]["complete"], "ask_a");
        }
        let invalid = normalize(&json!({
            "eventSounds": {"update": "../not-allowed.wav"},
            "eventVolumes": {"update": 9}, "updateSound": 0, "updateNotifications": "off"
        }));
        assert_eq!(invalid["eventSounds"]["update"], "update-chime");
        assert_eq!(invalid["eventVolumes"]["update"].as_f64(), Some(1.0));
        assert_eq!(invalid["updateSound"], true);
        assert_eq!(invalid["updateNotifications"], true);
    }

    #[test]
    fn explicit_startup_changes_round_trip_and_derive_the_login_flag() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut prefs = Preferences::load(dir).unwrap();
        assert_eq!(prefs.settings["startupMode"], "manual");
        for cmd in ["settings", "replace-settings"] {
            for mode in ["login", "codex", "manual"] {
                let draft = json!({"startupMode":mode,"launchAtLogin":mode != "login"});
                let saved = prefs.change(dir, cmd, &draft, false).unwrap();
                assert_eq!(saved["startupMode"], mode);
                assert_eq!(saved["launchAtLogin"], mode == "login");
                assert_eq!(storage::read(&dir.join("settings.json")), saved);
                prefs = Preferences::load(dir).unwrap();
                assert_eq!(prefs.settings, saved);
            }
        }
    }

    #[test]
    fn backup_preview_preserves_local_startup_until_explicitly_changed() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut prefs = Preferences::load(dir).unwrap();
        for (local, foreign) in [("manual", "login"), ("login", "codex"), ("codex", "manual")] {
            let original = prefs
                .change(dir, "settings", &json!({"startupMode":local}), false)
                .unwrap();
            let backup = json!({"startupMode":foreign,"launchAtLogin":true,"refreshSeconds":73});
            let mut preview = prefs
                .change(dir, "import-settings", &backup, false)
                .unwrap();
            assert_eq!(preview["startupMode"], local);
            assert_eq!(preview["launchAtLogin"], local == "login");
            assert_eq!(preview["refreshSeconds"], 73);
            assert_eq!(prefs.settings, original);
            assert_eq!(Preferences::load(dir).unwrap().settings, original);
            prefs
                .change(dir, "replace-settings", &preview, false)
                .unwrap();
            assert_eq!(Preferences::load(dir).unwrap().settings, preview);
            preview["startupMode"] = json!(foreign);
            prefs
                .change(dir, "replace-settings", &preview, false)
                .unwrap();
            let saved = Preferences::load(dir).unwrap().settings;
            assert_eq!(saved["startupMode"], foreign);
            assert_eq!(saved["launchAtLogin"], foreign == "login");
        }
    }

    #[test]
    fn render_mode_defaults_to_normal_and_rejects_unknown_values() {
        assert_eq!(normalize(&Value::Null)["renderMode"], "normal");
        for invalid in [
            Value::Null,
            json!(true),
            json!(1),
            json!(""),
            json!("LOW-MEMORY"),
            json!(" low-memory "),
            json!("--disable-gpu"),
            json!(["low-memory"]),
            json!({"mode":"low-memory"}),
        ] {
            assert_eq!(
                normalize(&json!({"renderMode":invalid}))["renderMode"],
                "normal"
            );
        }
    }

    #[test]
    fn legacy_settings_keep_preferences_when_switching_render_modes() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let legacy = json!({"version":1,"dragonFrameRate":"eco","bubbleScale":1.25,
            "mode":"desktop","questionSound":true,"dragonOutfitId":"moonlit-gala"});
        storage::write(&dir.join("settings.json"), &legacy).unwrap();
        let mut prefs = Preferences::load(dir).unwrap();
        assert_eq!(prefs.settings["renderMode"], "normal");
        let original = prefs.settings.clone();
        for mode in ["low-memory", "normal"] {
            let mut draft = original.clone();
            draft["renderMode"] = json!(mode);
            prefs.change(dir, "settings", &draft, false).unwrap();
            prefs = Preferences::load(dir).unwrap();
            assert_eq!(prefs.settings, draft);
        }
    }

    #[test]
    fn bubble_and_wait_preferences_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut prefs = Preferences::load(dir).unwrap();
        assert_eq!(prefs.settings["bubbleScale"], "auto");
        assert_eq!(prefs.settings["showComposerUsage"], false);
        assert_eq!(prefs.settings["questionSound"], false);
        assert_eq!(prefs.settings["approvalSound"], false);
        prefs
            .change(dir, "appearance", &json!({"scale":0.5}), true)
            .unwrap();
        for (index, scale) in [1., 1.25, 1.5].into_iter().enumerate() {
            let mut draft = prefs.settings.clone();
            draft["bubbleScale"] = json!(scale.to_string());
            draft["questionSound"] = json!(index == 0);
            draft["approvalSound"] = json!(index == 1);
            draft["showComposerUsage"] = json!(index == 2);
            prefs.change(dir, "settings", &draft, true).unwrap();
            prefs = Preferences::load(dir).unwrap();
            assert_eq!(prefs.settings["bubbleScale"].as_f64(), Some(scale));
            assert_eq!(prefs.appearance["scale"], 0.5);
            assert_eq!(prefs.settings["questionSound"], index == 0);
            assert_eq!(prefs.settings["approvalSound"], index == 1);
            assert_eq!(prefs.settings["showComposerUsage"], index == 2);
        }
        for invalid in [json!("auto"), json!(0.5), json!("2"), json!(true)] {
            let input = json!({"bubbleScale":invalid,"questionSound":"yes","approvalSound":1});
            let clean = normalize(&input);
            assert_eq!(clean["bubbleScale"], "auto");
            assert_eq!(clean["questionSound"], false);
            assert_eq!(clean["approvalSound"], false);
        }
    }

    #[test]
    fn moonlit_gala_survives_settings_save_restart_and_import() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut prefs = Preferences::load(dir).unwrap();
        let defaults = prefs.settings.clone();
        assert_eq!(defaults["dragonOutfitId"], "white");
        for item in [
            json!({"slotId":"hair","itemId":"straight-bangs"}),
            json!({"slotId":"eyes","itemId":"custom","color":"#46C984"}),
            json!({"slotId":"clothes","itemId":"moonlit-gala"}),
        ] {
            prefs.change(dir, "dragon-equipment", &item, true).unwrap();
        }
        // A settings form opened before the outfit change must not undo it.
        prefs.change(dir, "settings", &defaults, true).unwrap();
        let exported = Preferences::load(dir).unwrap().settings;
        assert_eq!(exported["dragonOutfitId"], "moonlit-gala");
        assert_eq!(exported["dragonHairstyleId"], "straight-bangs");
        assert_eq!(exported["dragonEyeId"], "custom");
        assert_eq!(exported["dragonEyeColor"], "#46c984");

        let destination = tempfile::tempdir().unwrap();
        let dir = destination.path();
        let mut restored = Preferences::load(dir).unwrap();
        let preview = restored
            .change(dir, "import-settings", &exported, true)
            .unwrap();
        assert_eq!(restored.settings["dragonOutfitId"], "white");
        restored
            .change(dir, "replace-settings", &preview, true)
            .unwrap();
        assert_eq!(Preferences::load(dir).unwrap().settings, exported);
    }

    #[test]
    fn follow_offsets_round_trip_per_home_and_reset() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut prefs = Preferences::load(dir).unwrap();
        for (name, x) in [("a", 0.2), ("b", 0.8)] {
            prefs
                .change(
                    dir,
                    "follow-offset",
                    &json!({"home":dir.join(name),"offset":[x,1.0]}),
                    true,
                )
                .unwrap();
        }
        let exported = Preferences::load(dir).unwrap().settings;
        let original = normalize(&Value::Null);
        prefs.change(dir, "settings", &original, true).unwrap();
        assert_eq!(prefs.settings["followOffsets"], exported["followOffsets"]);
        prefs
            .change(dir, "replace-settings", &original, true)
            .unwrap();
        assert_eq!(prefs.settings["followOffsets"], json!({}));
        let imported = prefs
            .change(dir, "import-settings", &exported, true)
            .unwrap();
        prefs
            .change(dir, "replace-settings", &imported, true)
            .unwrap();
        assert_eq!(
            prefs.settings["followOffsets"][dir.join("a").to_str().unwrap()]["x"],
            0.2
        );
        assert_eq!(
            prefs.settings["followOffsets"][dir.join("b").to_str().unwrap()]["x"],
            0.8
        );
    }

    #[test]
    fn old_defaults_migrate_without_overwriting_custom_settings() {
        let mut v = json!({"soundTheme":"soft","eventVolumes":{"press":0.65,"release":0.5,"error":0.2},
            "prices":{"bad":{"input":1,"cached":1,"output":1,"effective":123}}});
        let s = normalize(&v);
        assert_eq!(s["eventVolumes"]["press"], 1);
        assert_eq!(s["eventVolumes"]["release"], 1);
        assert_eq!(s["eventVolumes"]["error"], 0.2);
        assert!(s["prices"]["bad"].is_null());
        v["eventSounds"] = json!({"press":"ya2"});
        assert_eq!(normalize(&v)["eventVolumes"]["press"], 0.65);
    }
    #[test]
    fn validate() {
        let s = normalize(
            &json!({"refreshSeconds":1,"mode":"desktop","dragonEyeId":"blue","multiplePets":true,"manualHomes":["test"],"secret":"abc","dragonOutfitId":"missing"}),
        );
        assert_eq!(s["refreshSeconds"].as_f64(), Some(30.));
        assert_eq!(s["dragonEyeColor"], "#739db9");
        assert!(s.get("secret").is_none());
        assert_eq!(s["manualHomes"], json!([]));
        assert_eq!(s["multiplePets"], false);
        assert_eq!(s["dragonOutfitId"], "white");
        assert_eq!(normalize(&s), s);
    }
    #[test]
    fn preserve_concurrent_edits() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut prefs = Preferences::load(dir).unwrap();
        let original = prefs.settings.clone();
        prefs
            .change(
                dir,
                "dragon-equipment",
                &json!({"slotId":"hair","itemId":"ponytail"}),
                true,
            )
            .unwrap();
        prefs.change(dir, "settings", &original, true).unwrap();
        let saved = Preferences::load(dir).unwrap();
        assert_eq!(saved.settings["dragonHairstyleId"], "ponytail");
        assert!(prefs
            .change(
                dir,
                "replace-settings",
                &json!({"manualHomes":[dir]}),
                false
            )
            .is_err());
    }
}
