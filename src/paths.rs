use std::env;
use std::path::{Path, PathBuf};

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn config_dir() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
        .join("cropper")
}

pub fn data_dir() -> PathBuf {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local").join("share"))
        .join("cropper")
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}

pub fn user_locales_dir() -> PathBuf {
    data_dir().join("locales")
}

pub fn videos_dir() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Videos)
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| home_dir().join("Videos"))
}

pub fn default_output_dir() -> PathBuf {
    videos_dir()
}

/// A friendly path for the interface, with the home folder shortened to `~`.
pub fn display_path(dir: &Path) -> String {
    let home = home_dir();
    match dir.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    }
}

pub fn expand_path(value: &str) -> PathBuf {
    if value == "~" {
        home_dir()
    } else if let Some(rest) = value.strip_prefix("~/") {
        home_dir().join(rest)
    } else {
        PathBuf::from(value)
    }
}

/// Pick a file name that does not overwrite an existing file:
/// `name.mp4`, `name (2).mp4`, `name (3).mp4`…
pub fn unique_output_path(dir: &Path, stem: &str, extension: &str) -> PathBuf {
    let extension = extension.trim_start_matches('.');
    let mut path = dir.join(format!("{stem}.{extension}"));
    let mut counter = 2u32;
    while path.exists() {
        path = dir.join(format!("{stem} ({counter}).{extension}"));
        counter += 1;
    }
    path
}

pub fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "video".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_is_expanded() {
        let home = home_dir();
        assert_eq!(expand_path("~"), home);
        assert_eq!(expand_path("~/Videos"), home.join("Videos"));
        assert_eq!(expand_path("/tmp"), PathBuf::from("/tmp"));
    }

    #[test]
    fn display_path_shortens_home() {
        let home = home_dir();
        assert_eq!(display_path(&home), "~");
        assert_eq!(
            display_path(&home.join("Videos")),
            format!("~/{}", "Videos")
        );
        assert_eq!(display_path(Path::new("/tmp")), "/tmp");
    }

    #[test]
    fn unique_path_adds_counter() {
        let dir = std::env::temp_dir().join(format!("cropper-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = unique_output_path(&dir, "clip-cropped", "mp4");
        assert_eq!(first, dir.join("clip-cropped.mp4"));
        std::fs::write(&first, b"x").unwrap();
        let second = unique_output_path(&dir, "clip-cropped", "mp4");
        assert_eq!(second, dir.join("clip-cropped (2).mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stem_falls_back_for_odd_names() {
        assert_eq!(file_stem(Path::new("/tmp/movie.mkv")), "movie");
        assert_eq!(file_stem(Path::new("")), "video");
    }
}
