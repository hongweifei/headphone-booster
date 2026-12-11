use std::io;
use std::path::{Path, PathBuf};

use audio_engine::Settings;

const PREFERENCES_FILE: &str = "preferences.json";
const TEMP_FILE: &str = "preferences.json.tmp";

/// 产品默认设置：12 dB 增益、限幅开启、关闭单声道、输出跟随系统默认。
pub(crate) fn product_default_settings() -> Settings {
    Settings {
        gain_db: 12.0,
        limiter_enabled: true,
        mono_enabled: false,
        output_device_id: None,
    }
}

fn preferences_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PREFERENCES_FILE)
}

/// 读取持久化设置；文件不存在、无法读取或内容损坏时返回 `None`。
pub(crate) fn load(data_dir: &Path) -> Option<Settings> {
    let path = preferences_path(data_dir);
    match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
            Ok(settings) => Some(settings.sanitized()),
            Err(err) => {
                tracing::error!("解析偏好设置 {} 失败：{err}", path.display());
                None
            }
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::error!("读取偏好设置 {} 失败：{err}", path.display());
            None
        }
    }
}

/// 原子写入偏好设置：先写临时文件，再替换目标文件。
pub(crate) fn save(data_dir: &Path, settings: &Settings) {
    if let Err(err) = save_inner(data_dir, settings) {
        tracing::error!("保存偏好设置失败：{err}");
    }
}

fn save_inner(data_dir: &Path, settings: &Settings) -> io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = preferences_path(data_dir);
    let temp = data_dir.join(TEMP_FILE);
    let json = serde_json::to_vec_pretty(settings)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    std::fs::write(&temp, json)?;
    std::fs::rename(&temp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "headphone-booster-preferences-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_then_load_round_trips_settings() {
        let dir = temp_dir("round-trip");
        let settings = Settings {
            gain_db: 20.0,
            limiter_enabled: false,
            mono_enabled: true,
            output_device_id: Some("Speakers".to_string()),
        };
        save(&dir, &settings);
        assert_eq!(load(&dir), Some(settings));
        assert!(!dir.join(TEMP_FILE).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_file_loads_as_none() {
        let dir = temp_dir("missing");
        assert_eq!(load(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn product_default_uses_twelve_db() {
        let settings = product_default_settings();
        assert_eq!(settings.gain_db, 12.0);
        assert!(settings.limiter_enabled);
        assert!(!settings.mono_enabled);
        assert_eq!(settings.output_device_id, None);
    }
}
