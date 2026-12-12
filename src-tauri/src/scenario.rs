//! Click scenarios: ordered click points, each with its own wait, saved by name.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::{ClickMode, ClickType, MouseButton};
use crate::window::{Hwnd, WindowInfo};

/// One click of a scenario. `x`/`y` are screen pixels in Screen mode and pixels inside the target
/// window's client area in Window mode.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Step {
    pub x: i32,
    pub y: i32,
    pub button: MouseButton,
    pub click_type: ClickType,
    /// How long to wait after this click before the next one.
    pub delay_ms: u64,
}

/// How a Window-mode scenario finds its window again after the program restarts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TargetMatch {
    pub process: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Scenario {
    /// Empty until the scenario is saved.
    pub id: String,
    pub name: String,
    pub mode: ClickMode,
    pub target: Option<TargetMatch>,
    pub steps: Vec<Step>,
    /// Rounds through all steps; 0 repeats until stopped.
    pub loops: u32,
}

pub const DEFAULT_DELAY_MS: u64 = 500;

impl Scenario {
    pub fn empty(mode: ClickMode) -> Self {
        Self { mode, ..Self::default() }
    }

    /// The wait for a new step: the same as the last step, or the default.
    pub fn next_delay(&self) -> u64 {
        self.steps.last().map_or(DEFAULT_DELAY_MS, |s| s.delay_ms)
    }
}

/// Picks the window a saved scenario belongs to: same program and same title first, then the
/// only window of that program (titles change, e.g. a browser shows the current tab's title).
pub fn match_window(windows: &[WindowInfo], target: &TargetMatch) -> Option<Hwnd> {
    let same_process: Vec<&WindowInfo> =
        windows.iter().filter(|w| w.process.eq_ignore_ascii_case(&target.process)).collect();
    if let Some(w) = same_process.iter().find(|w| w.title == target.title) {
        return Some(w.hwnd);
    }
    match same_process.as_slice() {
        [only] => Some(only.hwnd),
        _ => None,
    }
}

/// Saved scenarios, kept in one JSON file.
pub struct Library {
    path: Option<PathBuf>,
    scenarios: Vec<Scenario>,
}

impl Library {
    /// Reads the file; a missing or unreadable file gives an empty library.
    pub fn load(path: PathBuf) -> Self {
        let scenarios = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { path: Some(path), scenarios }
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self { path: None, scenarios: Vec::new() }
    }

    pub fn all(&self) -> &[Scenario] {
        &self.scenarios
    }

    pub fn get(&self, id: &str) -> Option<&Scenario> {
        self.scenarios.iter().find(|s| s.id == id)
    }

    /// Adds or replaces a scenario by id (a new id when it has none) and writes the file.
    /// Returns the saved scenario.
    pub fn save(&mut self, mut scenario: Scenario) -> Result<Scenario, String> {
        scenario.name = scenario.name.trim().to_string();
        if scenario.name.is_empty() {
            scenario.name = self.free_name();
        }
        if scenario.id.is_empty() {
            scenario.id = new_id(&self.scenarios);
        }
        match self.scenarios.iter_mut().find(|s| s.id == scenario.id) {
            Some(existing) => *existing = scenario.clone(),
            None => self.scenarios.push(scenario.clone()),
        }
        self.write()?;
        Ok(scenario)
    }

    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        self.scenarios.retain(|s| s.id != id);
        self.write()
    }

    fn free_name(&self) -> String {
        (1..)
            .map(|n| format!("Scenario {n}"))
            .find(|name| !self.scenarios.iter().any(|s| &s.name == name))
            .unwrap()
    }

    fn write(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        write_atomically(path, &serde_json::to_string_pretty(&self.scenarios).unwrap())
            .map_err(|e| format!("Could not save scenarios to {}: {e}", path.display()))
    }
}

fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

fn new_id(existing: &[Scenario]) -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut id = format!("{nanos:x}");
    while existing.iter().any(|s| s.id == id) {
        id.push('x');
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(hwnd: Hwnd, process: &str, title: &str) -> WindowInfo {
        WindowInfo { hwnd, process: process.into(), title: title.into() }
    }

    fn target(process: &str, title: &str) -> TargetMatch {
        TargetMatch { process: process.into(), title: title.into() }
    }

    #[test]
    fn match_prefers_same_title() {
        let windows = [win(1, "chrome.exe", "Mail"), win(2, "chrome.exe", "Game")];
        assert_eq!(match_window(&windows, &target("chrome.exe", "Game")), Some(2));
    }

    #[test]
    fn match_falls_back_to_the_only_window_of_the_program() {
        let windows = [win(1, "notepad.exe", "a.txt"), win(2, "Chrome.EXE", "New title")];
        assert_eq!(match_window(&windows, &target("chrome.exe", "Old title")), Some(2));
    }

    #[test]
    fn match_gives_up_when_the_program_has_several_other_windows() {
        let windows = [win(1, "chrome.exe", "A"), win(2, "chrome.exe", "B")];
        assert_eq!(match_window(&windows, &target("chrome.exe", "C")), None);
        assert_eq!(match_window(&windows, &target("edge.exe", "A")), None);
    }

    #[test]
    fn save_assigns_id_and_name_then_updates_in_place() {
        let mut lib = Library::in_memory();
        let saved = lib.save(Scenario { name: "  ".into(), ..Scenario::default() }).unwrap();
        assert!(!saved.id.is_empty());
        assert_eq!(saved.name, "Scenario 1");
        let second = lib.save(Scenario::default()).unwrap();
        assert_eq!(second.name, "Scenario 2");

        let renamed = lib.save(Scenario { name: "Farm".into(), ..saved.clone() }).unwrap();
        assert_eq!(renamed.id, saved.id);
        assert_eq!(lib.all().len(), 2);
        assert_eq!(lib.get(&saved.id).unwrap().name, "Farm");

        lib.delete(&saved.id).unwrap();
        assert_eq!(lib.all().len(), 1);
    }

    #[test]
    fn library_round_trips_through_its_file() {
        let dir = std::env::temp_dir().join(format!("autoclick-test-{}", new_id(&[])));
        let path = dir.join("scenarios.json");
        let scenario = Scenario {
            name: "Window run".into(),
            mode: ClickMode::Window,
            target: Some(target("app.exe", "Main")),
            steps: vec![Step { x: 5, y: 6, delay_ms: 250, ..Step::default() }],
            loops: 3,
            ..Scenario::default()
        };
        let saved = Library::load(path.clone()).save(scenario).unwrap();
        let reloaded = Library::load(path);
        assert_eq!(reloaded.all(), [saved]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_or_broken_file_is_an_empty_library() {
        let dir = std::env::temp_dir().join(format!("autoclick-test-{}", new_id(&[])));
        assert!(Library::load(dir.join("none.json")).all().is_empty());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("bad.json"), "{oops").unwrap();
        assert!(Library::load(dir.join("bad.json")).all().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn step_reads_partial_json() {
        let step: Step = serde_json::from_str(r#"{"x": 1, "y": 2, "delayMs": 40}"#).unwrap();
        assert_eq!(step, Step { x: 1, y: 2, delay_ms: 40, ..Step::default() });
    }

    #[test]
    fn next_delay_copies_the_last_step() {
        let mut s = Scenario::default();
        assert_eq!(s.next_delay(), DEFAULT_DELAY_MS);
        s.steps.push(Step { delay_ms: 1200, ..Step::default() });
        assert_eq!(s.next_delay(), 1200);
    }
}
