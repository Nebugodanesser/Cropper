use std::fs;
use std::io;

use serde::{Deserialize, Serialize};

use crate::ffmpeg::{OutputFormat, Quality, Resolution};
use crate::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    System,
    En,
    Ru,
    #[serde(rename = "zh_CN")]
    ZhCn,
    Es,
    Fr,
    De,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub language: Language,
    pub format: OutputFormat,
    pub quality: Quality,
    pub resolution: Resolution,
    /// Folder chosen by the user. `None` saves new files in the XDG Videos folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_folder: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            language: Language::System,
            format: OutputFormat::Mp4,
            quality: Quality::Standard,
            resolution: Resolution::Original,
            output_folder: None,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = paths::settings_path();
        match fs::read_to_string(&path) {
            Ok(text) => match toml::from_str(&text) {
                Ok(settings) => settings,
                Err(error) => {
                    eprintln!("cropper: cannot parse {}: {error}", path.display());
                    Self::default()
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                eprintln!("cropper: cannot read {}: {error}", path.display());
                Self::default()
            }
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let path = paths::settings_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_config_uses_defaults() {
        let settings: Settings = toml::from_str("").unwrap();
        assert_eq!(settings.appearance, Appearance::System);
        assert_eq!(settings.language, Language::System);
        assert_eq!(settings.format, OutputFormat::Mp4);
        assert_eq!(settings.quality, Quality::Standard);
        assert_eq!(settings.resolution, Resolution::Original);
        assert!(settings.output_folder.is_none());
    }

    #[test]
    fn config_roundtrip() {
        let settings = Settings {
            appearance: Appearance::Dark,
            language: Language::Ru,
            format: OutputFormat::Webm,
            quality: Quality::Small,
            resolution: Resolution::Fhd1080,
            output_folder: Some("/home/user/Exports".to_string()),
        };
        let text = toml::to_string(&settings).unwrap();
        let parsed: Settings = toml::from_str(&text).unwrap();
        assert_eq!(parsed.appearance, Appearance::Dark);
        assert_eq!(parsed.language, Language::Ru);
        assert_eq!(parsed.format, OutputFormat::Webm);
        assert_eq!(parsed.quality, Quality::Small);
        assert_eq!(parsed.resolution, Resolution::Fhd1080);
        assert_eq!(parsed.output_folder.as_deref(), Some("/home/user/Exports"));
    }

    #[test]
    fn language_codes_roundtrip() {
        for (code, language) in [
            ("en", Language::En),
            ("ru", Language::Ru),
            ("zh_CN", Language::ZhCn),
            ("es", Language::Es),
            ("fr", Language::Fr),
            ("de", Language::De),
            ("system", Language::System),
        ] {
            let parsed: Settings = toml::from_str(&format!("language = \"{code}\"")).unwrap();
            assert_eq!(parsed.language, language);
            let text = toml::to_string(&Settings {
                language,
                ..Default::default()
            })
            .unwrap();
            assert!(text.contains(&format!("language = \"{code}\"")), "{text}");
        }
    }
}
