use serde::{Deserialize, Serialize};

/// 用户设置。序列化到界面时使用 camelCase。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub gain_db: f32,
    pub limiter_enabled: bool,
    pub mono_enabled: bool,
    pub output_device_id: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            limiter_enabled: true,
            mono_enabled: false,
            output_device_id: None,
        }
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Self {
        // 非有限值（NaN/±∞）会让整个处理链传播 NaN，直接归零。
        self.gain_db = if self.gain_db.is_finite() {
            self.gain_db.clamp(0.0, 30.0)
        } else {
            0.0
        };
        if self.output_device_id.as_deref().is_some_and(str::is_empty) {
            self.output_device_id = None;
        }
        self
    }

    pub fn apply_patch(&self, patch: &SettingsPatch) -> Self {
        let mut next = self.clone();
        if let Some(gain) = patch.gain_db {
            next.gain_db = gain;
        }
        if let Some(enabled) = patch.limiter_enabled {
            next.limiter_enabled = enabled;
        }
        if let Some(enabled) = patch.mono_enabled {
            next.mono_enabled = enabled;
        }
        if let Some(device) = &patch.output_device_id {
            next.output_device_id = device.clone();
        }
        next.sanitized()
    }
}

/// 部分设置更新。`output_device_id` 为双重 Option：缺省表示不变，`null` 表示恢复默认输出。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limiter_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mono_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub output_device_id: Option<Option<String>>,
}

fn double_option<'de, T, D>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputDevice {
    /// 设备名同时也是 id。
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatus {
    pub running: bool,
    pub backend: String,
    pub capture_label: String,
    pub output_label: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub gain_db: f32,
    pub limiter_enabled: bool,
    pub mono_enabled: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeterSnapshot {
    pub peak_l_dbfs: f32,
    pub peak_r_dbfs: f32,
    /// 限幅衰减量，正数 dB。
    pub reduction_db: f32,
    pub underruns: u64,
}

#[derive(Clone, Debug)]
pub enum EngineEvent {
    StateChanged(AudioStatus),
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_distinguishes_missing_and_null_output_device() {
        let missing: SettingsPatch = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.output_device_id, None);

        let cleared: SettingsPatch = serde_json::from_str(r#"{"outputDeviceId":null}"#).unwrap();
        assert_eq!(cleared.output_device_id, Some(None));

        let selected: SettingsPatch =
            serde_json::from_str(r#"{"outputDeviceId":"Speakers"}"#).unwrap();
        assert_eq!(
            selected.output_device_id,
            Some(Some("Speakers".to_string()))
        );
    }

    #[test]
    fn non_finite_gain_is_reset_to_zero() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let settings = Settings {
                gain_db: bad,
                ..Settings::default()
            }
            .sanitized();
            assert_eq!(settings.gain_db, 0.0);

            let patch = SettingsPatch {
                gain_db: Some(bad),
                ..SettingsPatch::default()
            };
            assert_eq!(Settings::default().apply_patch(&patch).gain_db, 0.0);
        }
        assert_eq!(
            Settings {
                gain_db: 42.0,
                ..Settings::default()
            }
            .sanitized()
            .gain_db,
            30.0
        );
    }

    #[test]
    fn status_serializes_with_camel_case_keys() {
        let status = AudioStatus {
            running: false,
            backend: "test".to_string(),
            capture_label: String::new(),
            output_label: String::new(),
            sample_rate: 48_000,
            channels: 2,
            gain_db: 12.0,
            limiter_enabled: true,
            mono_enabled: false,
            error: None,
        };
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["sampleRate"], 48_000);
        assert_eq!(value["limiterEnabled"], true);
        assert_eq!(value["monoEnabled"], false);
    }
}
