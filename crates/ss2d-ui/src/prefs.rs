//! Small, best-effort persistence for desktop UI preferences.
//!
//! The file lives in the platform configuration directory (for example
//! `%APPDATA%\hdaltuntas\SlipSurface2D\preferences.json` on Windows). Failures to read or write
//! it are deliberately ignored: preferences are a convenience, never a reason to fail start-up.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::theme::UiTheme;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Preferences {
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    report_author: Option<String>,
    #[serde(default)]
    report_checker: Option<String>,
    #[serde(default)]
    report_company: Option<String>,
}

fn preferences_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("io", "hdaltuntas", "SlipSurface2D")
        .map(|dirs| dirs.config_dir().join("preferences.json"))
}

fn read_preferences() -> Preferences {
    let Some(path) = preferences_path() else {
        return Preferences::default();
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_preferences(prefs: &Preferences) {
    let Some(path) = preferences_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(prefs) {
        let _ = fs::write(path, text);
    }
}

/// Load the remembered theme, falling back to the light theme when no preference exists.
pub fn load_theme() -> UiTheme {
    match read_preferences().theme.as_deref() {
        Some("dark") => UiTheme::Dark,
        Some("light") => UiTheme::Light,
        _ => UiTheme::default(),
    }
}

/// Remember the selected theme.
pub fn save_theme(theme: UiTheme) {
    let mut prefs = read_preferences();
    prefs.theme = Some(
        match theme {
            UiTheme::Light => "light",
            UiTheme::Dark => "dark",
        }
        .to_string(),
    );
    write_preferences(&prefs);
}

/// Load the remembered report author, checker and company names, if any.
pub fn load_report_identity() -> Option<(String, String, String)> {
    let prefs = read_preferences();
    Some((
        prefs.report_author?,
        prefs.report_checker.unwrap_or_default(),
        prefs.report_company.unwrap_or_default(),
    ))
}

/// Remember the report author, checker and company names.
pub fn save_report_identity(author: &str, checker: &str, company: &str) {
    let mut prefs = read_preferences();
    prefs.report_author = Some(author.to_string());
    prefs.report_checker = Some(checker.to_string());
    prefs.report_company = Some(company.to_string());
    write_preferences(&prefs);
}
