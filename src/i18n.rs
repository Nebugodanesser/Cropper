use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use crate::paths;
use crate::settings::Language;

pub const EN_TOML: &str = include_str!("../locales/en.toml");
pub const RU_TOML: &str = include_str!("../locales/ru.toml");
pub const ZH_CN_TOML: &str = include_str!("../locales/zh_CN.toml");
pub const ES_TOML: &str = include_str!("../locales/es.toml");
pub const FR_TOML: &str = include_str!("../locales/fr.toml");
pub const DE_TOML: &str = include_str!("../locales/de.toml");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
    ZhCn,
    Es,
    Fr,
    De,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ru => "ru",
            Lang::ZhCn => "zh_CN",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::De => "de",
        }
    }
}

#[derive(Clone)]
pub struct I18n {
    strings: HashMap<String, String>,
}

impl I18n {
    pub fn load(setting: Language) -> Self {
        let lang = match setting {
            Language::System => detect_system_lang(),
            Language::En => Lang::En,
            Language::Ru => Lang::Ru,
            Language::ZhCn => Lang::ZhCn,
            Language::Es => Lang::Es,
            Language::Fr => Lang::Fr,
            Language::De => Lang::De,
        };
        Self::load_for(lang)
    }

    pub fn load_for(lang: Lang) -> Self {
        let mut strings = parse_toml(EN_TOML);
        let embedded = match lang {
            Lang::En => EN_TOML,
            Lang::Ru => RU_TOML,
            Lang::ZhCn => ZH_CN_TOML,
            Lang::Es => ES_TOML,
            Lang::Fr => FR_TOML,
            Lang::De => DE_TOML,
        };
        strings.extend(parse_toml(embedded));

        for dir in locale_dirs() {
            let file = dir.join(format!("{}.toml", lang.code()));
            match fs::read_to_string(&file) {
                Ok(text) => match toml::from_str::<HashMap<String, String>>(&text) {
                    Ok(map) => strings.extend(map),
                    Err(error) => eprintln!(
                        "cropper: cannot parse translation {}: {error}",
                        file.display()
                    ),
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => eprintln!(
                    "cropper: cannot read translation {}: {error}",
                    file.display()
                ),
            }
        }

        Self { strings }
    }

    pub fn t(&self, key: &str) -> String {
        self.strings
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }

    pub fn tf(&self, key: &str, args: &[(&str, String)]) -> String {
        let mut text = self.t(key);
        for (name, value) in args {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }

    pub fn language_index(setting: Language) -> u32 {
        match setting {
            Language::System => 0,
            Language::En => 1,
            Language::Ru => 2,
            Language::ZhCn => 3,
            Language::Es => 4,
            Language::Fr => 5,
            Language::De => 6,
        }
    }

    pub fn language_from_index(index: u32) -> Language {
        match index {
            1 => Language::En,
            2 => Language::Ru,
            3 => Language::ZhCn,
            4 => Language::Es,
            5 => Language::Fr,
            6 => Language::De,
            _ => Language::System,
        }
    }
}

fn parse_toml(text: &str) -> HashMap<String, String> {
    toml::from_str(text).unwrap_or_else(|error| {
        eprintln!("cropper: bundled translation is invalid: {error}");
        HashMap::new()
    })
}

fn locale_dirs() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/share/cropper/locales"),
        PathBuf::from("/usr/local/share/cropper/locales"),
        paths::user_locales_dir(),
    ]
}

/// The interface follows the system language when it is one of the supported
/// languages, and falls back to English everywhere else.
fn detect_system_lang() -> Lang {
    let variables = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"];
    for variable in variables {
        if let Ok(value) = env::var(variable) {
            for part in value.split(':') {
                let code = part
                    .split(['_', '.', '@'])
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                match code.as_str() {
                    "ru" => return Lang::Ru,
                    "zh" => return Lang::ZhCn,
                    "es" => return Lang::Es,
                    "fr" => return Lang::Fr,
                    "de" => return Lang::De,
                    "en" => return Lang::En,
                    _ => {}
                }
            }
        }
    }
    Lang::En
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_have_same_keys() {
        let en = parse_toml(EN_TOML);
        for (name, text) in [
            ("Russian", RU_TOML),
            ("Simplified Chinese", ZH_CN_TOML),
            ("Spanish", ES_TOML),
            ("French", FR_TOML),
            ("German", DE_TOML),
        ] {
            let translated = parse_toml(text);
            for key in en.keys() {
                assert!(
                    translated.contains_key(key),
                    "missing {name} translation: {key}"
                );
            }
        }
    }

    #[test]
    fn language_index_roundtrips() {
        for language in [
            Language::System,
            Language::En,
            Language::Ru,
            Language::ZhCn,
            Language::Es,
            Language::Fr,
            Language::De,
        ] {
            assert_eq!(
                I18n::language_from_index(I18n::language_index(language)),
                language
            );
        }
    }

    #[test]
    fn every_language_loads_its_translation() {
        for language in [
            Language::En,
            Language::Ru,
            Language::ZhCn,
            Language::Es,
            Language::Fr,
            Language::De,
        ] {
            let i18n = I18n::load(language);
            assert_eq!(i18n.t("app_name"), "Cropper");
            assert_ne!(i18n.t("settings"), "settings");
        }
        assert_eq!(
            I18n::load(Language::Ru).t("convert"),
            "Обрезать и сохранить"
        );
        assert_eq!(I18n::load(Language::ZhCn).t("convert"), "裁剪并保存");
        assert_eq!(I18n::load(Language::Es).t("convert"), "Recortar y guardar");
        assert_eq!(
            I18n::load(Language::Fr).t("convert"),
            "Rogner et enregistrer"
        );
        assert_eq!(
            I18n::load(Language::De).t("convert"),
            "Zuschneiden und speichern"
        );
    }

    #[test]
    fn placeholders_are_replaced() {
        let i18n = I18n::load_for(Lang::Ru);
        let text = i18n.tf("saved_toast", &[("filename", "clip.mp4".to_string())]);
        assert!(text.contains("clip.mp4"));
        assert!(!text.contains("{filename}"));
    }

    #[test]
    fn unknown_key_falls_back_to_key() {
        assert_eq!(
            I18n::load_for(Lang::En).t("does-not-exist"),
            "does-not-exist"
        );
    }
}
