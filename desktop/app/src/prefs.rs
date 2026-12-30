// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the user chose, kept in prefs.json.

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    System,
    Vi,
    En,
}

/// A language the app has words for.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Words {
    Vi,
    En,
}

impl Words {
    pub fn pick<'a>(self, vi: &'a str, en: &'a str) -> &'a str {
        match self {
            Words::Vi => vi,
            Words::En => en,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    pub theme: Theme,
    pub language: Language,
    pub ask_every_time: bool,
    pub keep_sharing: bool,
    pub notify_done: bool,
    pub keep_awake: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            language: Language::System,
            ask_every_time: true,
            keep_sharing: true,
            notify_done: true,
            keep_awake: true,
        }
    }
}

/// The preferences as the page gets them.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    #[serde(flatten)]
    prefs: Prefs,
    resolved_language: Words,
}

impl Prefs {
    /// Anything missing, unknown or broken in the file keeps its default.
    pub fn load(file: &Path) -> Self {
        let saved: Map<String, Value> = fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        saved
            .into_iter()
            .fold(Self::default(), |prefs, (key, value)| {
                prefs.with(&key, value).unwrap_or(prefs)
            })
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        let draft = file.with_extension("json.new");
        fs::write(&draft, serde_json::to_vec_pretty(self)?)?;
        fs::rename(draft, file)
    }

    /// A change from the page. It is taken whole or not at all.
    pub fn patched(&self, patch: Map<String, Value>) -> Result<Self, String> {
        // The page may send back what it was given, and this part is not its to change.
        patch
            .into_iter()
            .filter(|(key, _)| key != "resolvedLanguage")
            .try_fold(self.clone(), |prefs, (key, value)| prefs.with(&key, value))
    }

    fn with(&self, key: &str, value: Value) -> Result<Self, String> {
        let mut all = serde_json::to_value(self).map_err(|e| e.to_string())?;
        *all.get_mut(key)
            .ok_or_else(|| format!("There is no preference called {key}"))? = value;
        serde_json::from_value(all).map_err(|e| format!("{key}: {e}"))
    }

    pub fn words(&self) -> Words {
        resolve(self.language, preferred_languages())
    }

    pub fn shown(&self) -> Shown {
        Shown {
            prefs: self.clone(),
            resolved_language: self.words(),
        }
    }
}

/// The languages of the Mac, the favourite first.
fn preferred_languages() -> Vec<String> {
    objc2_foundation::NSLocale::preferredLanguages()
        .iter()
        .map(|tag| tag.to_string())
        .collect()
}

fn resolve(language: Language, preferred: Vec<String>) -> Words {
    match language {
        Language::Vi => Words::Vi,
        Language::En => Words::En,
        Language::System => preferred
            .iter()
            .find_map(|tag| match tag.split('-').next() {
                Some("vi") => Some(Words::Vi),
                Some("en") => Some(Words::En),
                _ => None,
            })
            .unwrap_or(Words::En),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn patch(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn saved_preferences_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("prefs.json");
        assert_eq!(Prefs::load(&file), Prefs::default());
        let prefs = Prefs {
            theme: Theme::Dark,
            keep_sharing: false,
            ..Prefs::default()
        };
        prefs.save(&file).unwrap();
        assert_eq!(Prefs::load(&file), prefs);
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "the draft is gone"
        );
    }

    #[test]
    fn broken_files_fall_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("prefs.json");
        for content in ["", "{\"theme\":", "[1]", "null"] {
            fs::write(&file, content).unwrap();
            assert_eq!(Prefs::load(&file), Prefs::default(), "{content}");
        }
        // One bad value does not cost the good ones.
        fs::write(
            &file,
            r#"{"theme":"plaid","keepAwake":false,"notifyDone":"yes","tabs":3}"#,
        )
        .unwrap();
        assert_eq!(
            Prefs::load(&file),
            Prefs {
                keep_awake: false,
                ..Prefs::default()
            }
        );
    }

    #[test]
    fn patches_change_only_what_they_name() {
        let prefs = Prefs::default();
        let changed = prefs
            .patched(patch(json!({"language": "vi", "resolvedLanguage": "en"})))
            .unwrap();
        assert_eq!(
            changed,
            Prefs {
                language: Language::Vi,
                ..Prefs::default()
            }
        );
        assert!(
            prefs
                .patched(patch(json!({"keepAwake": false, "theme": "plaid"})))
                .is_err()
        );
        assert!(prefs.patched(patch(json!({"tabs": 3}))).is_err());
    }

    #[test]
    fn the_page_gets_the_names_in_the_contract() {
        let shown = serde_json::to_value(
            Prefs {
                language: Language::Vi,
                ..Prefs::default()
            }
            .shown(),
        )
        .unwrap();
        let expected = json!({
            "theme": "system", "language": "vi", "askEveryTime": true, "keepSharing": true,
            "notifyDone": true, "keepAwake": true, "resolvedLanguage": "vi",
        });
        assert_eq!(shown, expected);
    }

    #[test]
    fn language_follows_the_mac() {
        let mac = |tags: &[&str]| {
            resolve(
                Language::System,
                tags.iter().map(|t| t.to_string()).collect(),
            )
        };
        assert_eq!(mac(&["en-VN", "vi-VN"]), Words::En);
        assert_eq!(mac(&["fr-FR", "vi-VN", "en-US"]), Words::Vi);
        assert_eq!(mac(&["fr-FR"]), Words::En);
        assert_eq!(resolve(Language::Vi, vec!["en-US".into()]), Words::Vi);
    }
}
