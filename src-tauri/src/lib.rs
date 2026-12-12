mod clicker;
mod config;
mod input;
mod scenario;
mod window;

use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use clicker::{Clicker, RunPlan, WindowTarget, run_loop};
use config::{ClickConfig, ClickMode, Hotkey};
use input::{HighResTimer, SystemInput};
use scenario::{Library, Scenario, Step, TargetMatch, match_window};
use window::{ClientRect, Hwnd, WindowInfo};

/// Status updates go out at most this often while clicking, plus once when it stops.
const STATUS_EVERY: Duration = Duration::from_millis(100);
const OVERLAY: &str = "overlay";

#[derive(Default)]
struct Hotkeys {
    toggle: Option<Shortcut>,
    record: Option<Shortcut>,
}

/// The scenario being built or played, one per Target mode, so switching modes loses nothing.
#[derive(Default)]
struct Working {
    screen: Scenario,
    window: Scenario,
}

impl Working {
    fn get(&mut self, mode: ClickMode) -> &mut Scenario {
        let slot = match mode {
            ClickMode::Screen => &mut self.screen,
            ClickMode::Window => &mut self.window,
        };
        slot.mode = mode;
        slot
    }
}

/// The screen area the overlay covers, in physical pixels.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OverlayFrame {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f64,
}

struct AppState {
    config: Mutex<ClickConfig>,
    hotkeys: Mutex<Hotkeys>,
    working: Mutex<Working>,
    library: Mutex<Library>,
    /// The window Window mode clicks into.
    target: Mutex<Option<Hwnd>>,
    overlay: Mutex<Option<OverlayFrame>>,
    clicker: Clicker,
}

impl AppState {
    fn mode(&self) -> ClickMode {
        self.config.lock().unwrap().mode
    }

    fn current_scenario(&self) -> Scenario {
        let mode = self.mode();
        self.working.lock().unwrap().get(mode).clone()
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    running: bool,
    clicks: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScenarioSummary {
    id: String,
    name: String,
    mode: ClickMode,
    steps: usize,
}

/// What the main window shows about scenarios.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScenarioState {
    current: Scenario,
    library: Vec<ScenarioSummary>,
}

fn scenario_state(state: &AppState) -> ScenarioState {
    let library = state
        .library
        .lock()
        .unwrap()
        .all()
        .iter()
        .map(|s| ScenarioSummary {
            id: s.id.clone(),
            name: s.name.clone(),
            mode: s.mode,
            steps: s.steps.len(),
        })
        .collect();
    ScenarioState { current: state.current_scenario(), library }
}

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

fn emit_status(app: &AppHandle, running: bool, clicks: u64) {
    let _ = app.emit("clicker-status", Status { running, clicks });
}

fn emit_scenario(app: &AppHandle) {
    let _ = app.emit("scenario-changed", scenario_state(&app.state::<AppState>()));
}

fn emit_target(app: &AppHandle, info: Option<WindowInfo>) {
    let _ = app.emit("clicker-target", info);
}

fn emit_error(app: &AppHandle, message: &str) {
    let _ = app.emit("clicker-error", message);
}

fn bring_back(app: &AppHandle) {
    if let Some(window) = main_window(app) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Starts clicking, or stops it if it is running. Returns whether it is running afterwards.
fn toggle(app: &AppHandle) -> Result<bool, String> {
    let state = app.state::<AppState>();
    if state.clicker.stop() {
        return Ok(false);
    }
    if app.get_webview_window(OVERLAY).is_some() {
        return Err("Finish editing the scenario first (Save or Cancel).".into());
    }

    let cfg = state.config.lock().unwrap().clone();
    let scenario = state.current_scenario();
    let window = match (cfg.mode, *state.target.lock().unwrap()) {
        (ClickMode::Window, Some(hwnd)) => {
            let center = window::client_center(hwnd).ok_or("The target window was closed.")?;
            Some(WindowTarget { hwnd, center })
        }
        _ => None,
    };
    let plan = RunPlan::from_config(&cfg, &scenario, input::cursor_pos(), window)?;
    let signal = state.clicker.begin();

    if cfg.hide_on_start
        && let Some(window) = main_window(app)
    {
        let _ = window.minimize();
    }
    emit_status(app, true, 0);

    let app = app.clone();
    thread::spawn(move || {
        let _timer = HighResTimer::new();
        let mut last_emit = Instant::now();
        let outcome = run_loop(&plan, &signal, &mut SystemInput, |clicks| {
            if last_emit.elapsed() >= STATUS_EVERY {
                emit_status(&app, true, clicks);
                last_emit = Instant::now();
            }
        });
        signal.stop();

        // A newer run already replaced this one: leave the status and the window to it.
        if !app.state::<AppState>().clicker.is_current(&signal) {
            return;
        }
        emit_status(&app, false, outcome.clicks);
        if let Some(error) = &outcome.error {
            emit_error(&app, error);
        }
        if cfg.show_on_stop || outcome.error.is_some() {
            bring_back(&app);
        }
    });
    Ok(true)
}

/// Adds the pointer position as a new scenario step. In Window mode the window under the pointer
/// also becomes the target, so one key press picks both the window and the spot.
fn record_point(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(OVERLAY).is_some() {
        return Ok(()); // the overlay adds points with the mouse
    }
    let Some(screen) = input::cursor_pos() else { return Ok(()) };
    let state = app.state::<AppState>();
    let cfg = state.config.lock().unwrap().clone();

    let (x, y) = match cfg.mode {
        ClickMode::Screen => (screen.x, screen.y),
        ClickMode::Window => {
            let root = window::root_at(screen).ok_or("No window under the pointer.")?;
            if window::is_own(root) {
                return Err(
                    "Point at the window to click (not this one), then press the Record hotkey."
                        .into(),
                );
            }
            let info = window::info(root).ok_or("No window under the pointer.")?;
            let client = window::screen_to_client(root, screen).ok_or("No window under the pointer.")?;
            let previous = *state.target.lock().unwrap();
            let has_steps = !state.working.lock().unwrap().get(ClickMode::Window).steps.is_empty();
            if has_steps && previous.is_some_and(|h| h != root) {
                return Err(format!(
                    "This scenario clicks into another window. Clear it or start a new scenario to use \"{}\".",
                    info.title
                ));
            }
            if previous != Some(root) {
                *state.target.lock().unwrap() = Some(root);
                emit_target(app, Some(info.clone()));
            }
            state.working.lock().unwrap().get(ClickMode::Window).target =
                Some(TargetMatch { process: info.process, title: info.title });
            (client.x, client.y)
        }
    };

    {
        let mut working = state.working.lock().unwrap();
        let scenario = working.get(cfg.mode);
        let delay_ms = scenario.next_delay();
        scenario.steps.push(Step { x, y, button: cfg.button, click_type: cfg.click_type, delay_ms });
    }
    emit_scenario(app);
    Ok(())
}

fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, state: ShortcutState) {
    if state != ShortcutState::Pressed {
        return;
    }
    let state = app.state::<AppState>();
    let (is_toggle, is_record) = {
        let hotkeys = state.hotkeys.lock().unwrap();
        (hotkeys.toggle.as_ref() == Some(shortcut), hotkeys.record.as_ref() == Some(shortcut))
    };
    let result = if is_toggle {
        toggle(app).map(|_| ())
    } else if is_record {
        record_point(app)
    } else {
        Ok(())
    };
    if let Err(error) = result {
        emit_error(app, &error);
    }
}

fn parse_hotkey(hotkey: &Hotkey) -> Result<Option<Shortcut>, String> {
    hotkey
        .accelerator()?
        .map(|acc| acc.parse::<Shortcut>().map_err(|e| format!("{}: {e}", hotkey.label())))
        .transpose()
}

#[tauri::command]
fn set_config(app: AppHandle, config: ClickConfig, state: State<'_, AppState>) {
    let mode_changed = {
        let mut current = state.config.lock().unwrap();
        let changed = current.mode != config.mode;
        *current = config;
        changed
    };
    if mode_changed {
        emit_scenario(&app);
    }
}

/// Replaces both global hotkeys. On failure the previous ones stay registered.
#[tauri::command]
fn set_hotkeys(
    app: AppHandle,
    state: State<'_, AppState>,
    toggle: Hotkey,
    record: Hotkey,
) -> Result<(), String> {
    let new_toggle = parse_hotkey(&toggle)?;
    let new_record = parse_hotkey(&record)?;
    if new_toggle.is_some() && new_toggle == new_record {
        return Err(format!("Auto Click and Record cannot both use {}", toggle.label()));
    }

    let shortcuts = app.global_shortcut();
    let mut hotkeys = state.hotkeys.lock().unwrap();
    let old: Vec<Shortcut> = hotkeys.toggle.iter().chain(&hotkeys.record).copied().collect();
    let new: Vec<Shortcut> = new_toggle.iter().chain(&new_record).copied().collect();

    for shortcut in &old {
        let _ = shortcuts.unregister(*shortcut);
    }
    for (i, shortcut) in new.iter().enumerate() {
        if let Err(e) = shortcuts.register(*shortcut) {
            for done in &new[..i] {
                let _ = shortcuts.unregister(*done);
            }
            for shortcut in &old {
                let _ = shortcuts.register(*shortcut);
            }
            let label = if Some(*shortcut) == new_toggle { toggle.label() } else { record.label() };
            return Err(format!("{label} is not available (used by another program?): {e}"));
        }
    }
    *hotkeys = Hotkeys { toggle: new_toggle, record: new_record };
    Ok(())
}

#[tauri::command]
fn toggle_clicking(app: AppHandle) -> Result<bool, String> {
    toggle(&app)
}

#[tauri::command]
fn stop_clicking(state: State<'_, AppState>) -> bool {
    state.clicker.stop()
}

#[tauri::command]
fn is_running(state: State<'_, AppState>) -> bool {
    state.clicker.is_running()
}

#[tauri::command]
fn set_always_on_top(window: WebviewWindow, on: bool) -> Result<(), String> {
    window.set_always_on_top(on).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_windows() -> Vec<WindowInfo> {
    window::list_windows()
}

#[tauri::command]
fn get_target(state: State<'_, AppState>) -> Option<WindowInfo> {
    state.target.lock().unwrap().and_then(window::info)
}

/// Chooses the window Window mode clicks into (`None` clears it). The Window scenario then
/// belongs to that window.
#[tauri::command]
fn set_target(state: State<'_, AppState>, hwnd: Option<Hwnd>) -> Result<Option<WindowInfo>, String> {
    let info = match hwnd {
        Some(hwnd) => Some(window::info(hwnd).ok_or("That window was closed.")?),
        None => None,
    };
    *state.target.lock().unwrap() = hwnd;
    if let Some(info) = &info {
        state.working.lock().unwrap().get(ClickMode::Window).target =
            Some(TargetMatch { process: info.process.clone(), title: info.title.clone() });
    }
    Ok(info)
}

#[tauri::command]
fn get_scenarios(state: State<'_, AppState>) -> ScenarioState {
    scenario_state(&state)
}

/// Removes every step of the current scenario (it stays selected).
#[tauri::command]
fn clear_steps(app: AppHandle, state: State<'_, AppState>) {
    let mode = state.mode();
    state.working.lock().unwrap().get(mode).steps.clear();
    emit_scenario(&app);
}

/// Starts a new, unsaved scenario in the current mode.
#[tauri::command]
fn new_scenario(app: AppHandle, state: State<'_, AppState>) {
    let mode = state.mode();
    *state.working.lock().unwrap().get(mode) = Scenario::empty(mode);
    emit_scenario(&app);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Loaded {
    mode: ClickMode,
    target: Option<WindowInfo>,
    /// Set when a Window scenario's window could not be found.
    warning: Option<String>,
}

/// Makes a saved scenario the current one, switching to its Target mode. For a Window scenario
/// the matching open window becomes the target.
#[tauri::command]
fn load_scenario(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<Loaded, String> {
    let scenario = state.library.lock().unwrap().get(&id).cloned().ok_or("That scenario was deleted.")?;
    let mode = scenario.mode;
    state.config.lock().unwrap().mode = mode;

    let mut loaded = Loaded { mode, target: None, warning: None };
    if let (ClickMode::Window, Some(wanted)) = (mode, &scenario.target) {
        match match_window(&window::list_windows(), wanted) {
            Some(hwnd) => {
                *state.target.lock().unwrap() = Some(hwnd);
                loaded.target = window::info(hwnd);
                emit_target(&app, loaded.target.clone());
            }
            None => {
                loaded.warning = Some(format!(
                    "Open \"{}\" ({}), then choose its window.",
                    wanted.title, wanted.process
                ));
            }
        }
    }
    *state.working.lock().unwrap().get(mode) = scenario;
    emit_scenario(&app);
    Ok(loaded)
}

/// Deletes a saved scenario. If it is the current one, its steps stay as an unsaved scenario.
#[tauri::command]
fn delete_scenario(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.library.lock().unwrap().delete(&id)?;
    {
        let mut guard = state.working.lock().unwrap();
        let working = &mut *guard;
        for slot in [&mut working.screen, &mut working.window] {
            if slot.id == id {
                slot.id.clear();
            }
        }
    }
    emit_scenario(&app);
    Ok(())
}

/// Saves the current scenario under a name (a new copy when `as_new`).
#[tauri::command]
fn save_scenario(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    as_new: bool,
) -> Result<(), String> {
    let mode = state.mode();
    let mut scenario = state.current_scenario();
    scenario.name = name;
    if as_new {
        scenario.id.clear();
    }
    let saved = state.library.lock().unwrap().save(scenario)?;
    *state.working.lock().unwrap().get(mode) = saved;
    emit_scenario(&app);
    Ok(())
}

/// Opens the full-screen overlay to edit the current scenario's points.
///
/// Async on purpose: creating a window from a synchronous command blocks the event loop on
/// Windows, and the new webview never finishes loading.
#[tauri::command]
async fn open_overlay(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state.clicker.is_running() {
        return Err("Stop clicking before editing the scenario.".into());
    }
    if let Some(existing) = app.get_webview_window(OVERLAY) {
        let _ = existing.set_focus();
        return Ok(());
    }
    let main = main_window(&app).ok_or("The main window is gone.")?;
    let mode = state.mode();
    let target = *state.target.lock().unwrap();
    let client = target.and_then(window::client_rect);
    if mode == ClickMode::Window && client.is_none() {
        return Err("Choose a target window first (and keep it open).".into());
    }

    // The monitor holding the target window in Window mode, else the one holding this app.
    let monitor = match client {
        Some(r) if mode == ClickMode::Window => main
            .monitor_from_point(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2))
            .ok()
            .flatten(),
        _ => None,
    }
    .or_else(|| main.current_monitor().ok().flatten())
    .or_else(|| main.primary_monitor().ok().flatten())
    .ok_or("No monitor found.")?;
    let frame = OverlayFrame {
        x: monitor.position().x,
        y: monitor.position().y,
        width: monitor.size().width,
        height: monitor.size().height,
        scale: monitor.scale_factor(),
    };
    *state.overlay.lock().unwrap() = Some(frame);

    let overlay = WebviewWindowBuilder::new(&app, OVERLAY, WebviewUrl::App("overlay.html".into()))
        .title("AutoClick Studio - Edit scenario")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .position(f64::from(frame.x) / frame.scale, f64::from(frame.y) / frame.scale)
        .inner_size(f64::from(frame.width) / frame.scale, f64::from(frame.height) / frame.scale)
        .focused(true)
        .build()
        .map_err(|e| e.to_string())?;
    // Exact physical placement, whatever the scale of the monitors around it.
    let _ = overlay.set_position(PhysicalPosition::new(frame.x, frame.y));
    let _ = overlay.set_size(PhysicalSize::new(frame.width, frame.height));
    let _ = main.minimize();
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OverlayData {
    frame: OverlayFrame,
    mode: ClickMode,
    /// The target window's client area (Window mode), where points live.
    window: Option<ClientRect>,
    window_title: Option<String>,
    scenario: Scenario,
}

#[tauri::command]
fn overlay_data(state: State<'_, AppState>) -> Result<OverlayData, String> {
    let frame = state.overlay.lock().unwrap().ok_or("The overlay is not open.")?;
    let mode = state.mode();
    let target = *state.target.lock().unwrap();
    Ok(OverlayData {
        frame,
        mode,
        window: target.and_then(window::client_rect).filter(|_| mode == ClickMode::Window),
        window_title: target.and_then(window::info).map(|i| i.title),
        scenario: state.current_scenario(),
    })
}

/// Closes the overlay. With `edited`, its name, loops and steps replace the current scenario's;
/// with `save` too, the scenario is saved to the library.
#[tauri::command]
async fn overlay_finish(
    app: AppHandle,
    state: State<'_, AppState>,
    edited: Option<Scenario>,
    save: bool,
) -> Result<(), String> {
    if let Some(edited) = edited {
        let mode = state.mode();
        let mut scenario = state.current_scenario();
        scenario.name = edited.name;
        scenario.loops = edited.loops;
        scenario.steps = edited.steps;
        if save {
            scenario = state.library.lock().unwrap().save(scenario)?;
        }
        *state.working.lock().unwrap().get(mode) = scenario;
    }
    if let Some(overlay) = app.get_webview_window(OVERLAY) {
        let _ = overlay.close();
    }
    emit_scenario(&app);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| on_shortcut(app, shortcut, event.state()))
                .build(),
        )
        .setup(|app| {
            let path = app.path().app_data_dir()?.join("scenarios.json");
            app.manage(AppState {
                config: Mutex::default(),
                hotkeys: Mutex::default(),
                working: Mutex::default(),
                library: Mutex::new(Library::load(path)),
                target: Mutex::default(),
                overlay: Mutex::default(),
                clicker: Clicker::default(),
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // However the overlay goes away (Save, Cancel, Alt+F4), bring the main window back.
            if window.label() == OVERLAY && matches!(event, WindowEvent::Destroyed) {
                let app = window.app_handle();
                *app.state::<AppState>().overlay.lock().unwrap() = None;
                bring_back(app);
            }
        })
        .invoke_handler(tauri::generate_handler![
            set_config,
            set_hotkeys,
            toggle_clicking,
            stop_clicking,
            is_running,
            set_always_on_top,
            list_windows,
            get_target,
            set_target,
            get_scenarios,
            clear_steps,
            new_scenario,
            load_scenario,
            delete_scenario,
            save_scenario,
            open_overlay,
            overlay_data,
            overlay_finish,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AutoClick Studio");
}
