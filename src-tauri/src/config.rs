//! Settings sent by the UI: what to click, how often, and which hotkeys control it.

use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClickType {
    #[default]
    Single,
    Double,
}

/// How clicks reach their target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClickMode {
    /// Real mouse input at screen positions: the pointer moves.
    #[default]
    Screen,
    /// Mouse messages posted to one chosen window: the pointer stays free.
    Window,
}

/// Time between two clicks, split the way the UI shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Interval {
    pub hours: u32,
    pub minutes: u32,
    pub seconds: u32,
    pub tenths: u32,
    pub hundredths: u32,
    pub thousandths: u32,
}

impl Default for Interval {
    fn default() -> Self {
        Self { hours: 0, minutes: 0, seconds: 0, tenths: 1, hundredths: 0, thousandths: 0 }
    }
}

impl Interval {
    /// Never shorter than 1 ms, so an all-zero interval cannot flood the system with input.
    pub fn to_duration(self) -> Duration {
        let ms = u64::from(self.hours) * 3_600_000
            + u64::from(self.minutes) * 60_000
            + u64::from(self.seconds) * 1_000
            + u64::from(self.tenths) * 100
            + u64::from(self.hundredths) * 10
            + u64::from(self.thousandths);
        Duration::from_millis(ms.max(1))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClickConfig {
    pub mode: ClickMode,
    pub button: MouseButton,
    pub click_type: ClickType,
    /// Stop by itself after `counter_limit` clicks.
    pub counter_enabled: bool,
    pub counter_limit: u64,
    pub interval: Interval,
    /// Keep clicking where the pointer was when clicking started, even if the mouse moves.
    pub freeze_pointer: bool,
    /// Minimize the window while clicking.
    pub hide_on_start: bool,
    /// Bring the window back to the front when clicking stops.
    pub show_on_stop: bool,
    /// Click the recorded points in turn instead of the pointer position.
    pub smart_click: bool,
}

pub const MODIFIERS: [&str; 7] =
    ["None", "Ctrl", "Alt", "Shift", "Ctrl+Shift", "Ctrl+Alt", "Alt+Shift"];
pub const KEYS: [&str; 13] =
    ["None", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"];

/// A hotkey as the UI picks it: a modifier combination and a key, either of which may be "None".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub modifier: String,
    pub key: String,
}

impl Hotkey {
    /// The accelerator string for the global-shortcut plugin, or `None` when the key is "None"
    /// (the hotkey is turned off).
    pub fn accelerator(&self) -> Result<Option<String>, String> {
        if !MODIFIERS.contains(&self.modifier.as_str()) {
            return Err(format!("Unknown modifier: {}", self.modifier));
        }
        if !KEYS.contains(&self.key.as_str()) {
            return Err(format!("Unknown key: {}", self.key));
        }
        if self.key == "None" {
            return Ok(None);
        }
        if self.modifier == "None" {
            return Ok(Some(self.key.clone()));
        }
        let modifier = self.modifier.replace("Ctrl", "Control");
        Ok(Some(format!("{modifier}+{}", self.key)))
    }

    pub fn label(&self) -> String {
        match self.modifier.as_str() {
            "None" => self.key.clone(),
            m => format!("{m}+{}", self.key),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hk(modifier: &str, key: &str) -> Hotkey {
        Hotkey { modifier: modifier.into(), key: key.into() }
    }

    #[test]
    fn interval_adds_every_unit() {
        let i = Interval { hours: 1, minutes: 2, seconds: 3, tenths: 4, hundredths: 5, thousandths: 6 };
        assert_eq!(i.to_duration(), Duration::from_millis(3_600_000 + 120_000 + 3_000 + 400 + 50 + 6));
    }

    #[test]
    fn zero_interval_is_one_millisecond() {
        let i = Interval { tenths: 0, ..Interval::default() };
        assert_eq!(i.to_duration(), Duration::from_millis(1));
    }

    #[test]
    fn default_interval_is_100ms() {
        assert_eq!(Interval::default().to_duration(), Duration::from_millis(100));
    }

    #[test]
    fn accelerator_without_modifier_is_the_key() {
        assert_eq!(hk("None", "F3").accelerator(), Ok(Some("F3".into())));
    }

    #[test]
    fn accelerator_maps_ctrl_to_control() {
        assert_eq!(hk("Ctrl+Shift", "F4").accelerator(), Ok(Some("Control+Shift+F4".into())));
        assert_eq!(hk("Alt", "F12").accelerator(), Ok(Some("Alt+F12".into())));
    }

    #[test]
    fn key_none_turns_the_hotkey_off() {
        assert_eq!(hk("Ctrl", "None").accelerator(), Ok(None));
    }

    #[test]
    fn unknown_values_are_rejected() {
        assert!(hk("Win", "F3").accelerator().is_err());
        assert!(hk("None", "A").accelerator().is_err());
    }

    #[test]
    fn every_accelerator_parses_as_a_shortcut() {
        use tauri_plugin_global_shortcut::Shortcut;
        for m in MODIFIERS {
            for k in KEYS {
                if let Some(acc) = hk(m, k).accelerator().unwrap() {
                    acc.parse::<Shortcut>().unwrap_or_else(|e| panic!("{acc}: {e}"));
                }
            }
        }
    }

    #[test]
    fn config_reads_the_ui_payload() {
        let json = r#"{
            "button": "right", "clickType": "double", "counterEnabled": true, "counterLimit": 5,
            "interval": {"hours":0,"minutes":0,"seconds":2,"tenths":0,"hundredths":0,"thousandths":0},
            "freezePointer": true, "hideOnStart": false, "showOnStop": true, "smartClick": false
        }"#;
        let cfg: ClickConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.button, MouseButton::Right);
        assert_eq!(cfg.click_type, ClickType::Double);
        assert_eq!(cfg.counter_limit, 5);
        assert_eq!(cfg.interval.to_duration(), Duration::from_secs(2));
        assert!(cfg.freeze_pointer && cfg.show_on_stop);
        assert_eq!(cfg.mode, ClickMode::Screen, "older settings without a mode click the screen");
    }

    #[test]
    fn config_reads_window_mode() {
        let cfg: ClickConfig = serde_json::from_str(r#"{"mode": "window"}"#).unwrap();
        assert_eq!(cfg.mode, ClickMode::Window);
    }
}
