mod clicker;
mod config;
mod input;
mod window;

use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use clicker::{Clicker, RunPlan, WindowTarget, run_loop};
use config::{ClickConfig, ClickMode, Hotkey};
use input::{HighResTimer, Record, SystemInput};
use window::{Hwnd, WindowInfo};

/// Status updates go out at most this often while clicking, plus once when it stops.
const STATUS_EVERY: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Hotkeys {
    toggle: Option<Shortcut>,
    record: Option<Shortcut>,
}

#[derive(Default)]
struct AppState {
    config: Mutex<ClickConfig>,
    hotkeys: Mutex<Hotkeys>,
    records: Mutex<Vec<Record>>,
    /// The window Window mode clicks into.
    target: Mutex<Option<Hwnd>>,
    clicker: Clicker,
}

impl AppState {
    /// The Smart Click points that count in the current mode: all of them on screen, only the
    /// ones picked in the target window in Window mode.
    fn record_count(&self) -> usize {
        let mode = self.config.lock().unwrap().mode;
        let target = *self.target.lock().unwrap();
        let records = self.records.lock().unwrap();
        match mode {
            ClickMode::Screen => records.len(),
            ClickMode::Window => records.iter().filter(|r| Some(r.hwnd) == target).count(),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    running: bool,
    clicks: u64,
}

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

#[cfg(windows)]
fn own_hwnd(app: &AppHandle) -> Option<Hwnd> {
    main_window(app).and_then(|w| w.hwnd().ok()).map(|h| h.0 as Hwnd)
}

#[cfg(not(windows))]
fn own_hwnd(_: &AppHandle) -> Option<Hwnd> {
    None
}

fn emit_status(app: &AppHandle, running: bool, clicks: u64) {
    let _ = app.emit("clicker-status", Status { running, clicks });
}

fn emit_records(app: &AppHandle) {
    let _ = app.emit("clicker-records", app.state::<AppState>().record_count());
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

    let cfg = state.config.lock().unwrap().clone();
    let records = state.records.lock().unwrap().clone();
    let window = match (cfg.mode, *state.target.lock().unwrap()) {
        (ClickMode::Window, Some(hwnd)) => {
            let center = window::client_center(hwnd).ok_or("The target window was closed.")?;
            Some(WindowTarget { hwnd, center })
        }
        _ => None,
    };
    let plan = RunPlan::from_config(&cfg, &records, input::cursor_pos(), window)?;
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

/// Adds the pointer position to the Smart Click points. In Window mode the window under the
/// pointer also becomes the target, so one key press picks both the window and the spot.
fn record_point(app: &AppHandle) {
    let Some(screen) = input::cursor_pos() else { return };
    let state = app.state::<AppState>();
    let mode = state.config.lock().unwrap().mode;
    let root = window::root_at(screen);
    let client = root.and_then(|h| window::screen_to_client(h, screen));

    let record = match (root, client) {
        (Some(hwnd), Some(client)) => Record { screen, hwnd, client },
        _ if mode == ClickMode::Screen => Record { screen, hwnd: 0, client: screen },
        _ => return,
    };

    if mode == ClickMode::Window {
        if Some(record.hwnd) == own_hwnd(app) {
            emit_error(app, "Point at the window to click (not this one), then press the Record hotkey.");
            return;
        }
        let changed = state.target.lock().unwrap().replace(record.hwnd) != Some(record.hwnd);
        if changed {
            emit_target(app, window::info(record.hwnd));
        }
    }
    state.records.lock().unwrap().push(record);
    emit_records(app);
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
    if is_toggle {
        if let Err(error) = toggle(app) {
            emit_error(app, &error);
        }
    } else if is_record {
        record_point(app);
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
    *state.config.lock().unwrap() = config;
    emit_records(&app);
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
fn clear_records(app: AppHandle, state: State<'_, AppState>) {
    state.records.lock().unwrap().clear();
    emit_records(&app);
}

#[tauri::command]
fn record_count(state: State<'_, AppState>) -> usize {
    state.record_count()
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

/// Chooses the window Window mode clicks into (`None` clears it).
#[tauri::command]
fn set_target(
    app: AppHandle,
    state: State<'_, AppState>,
    hwnd: Option<Hwnd>,
) -> Result<Option<WindowInfo>, String> {
    let info = match hwnd {
        Some(hwnd) => Some(window::info(hwnd).ok_or("That window was closed.")?),
        None => None,
    };
    *state.target.lock().unwrap() = hwnd;
    emit_records(&app);
    Ok(info)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::default())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| on_shortcut(app, shortcut, event.state()))
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            set_config,
            set_hotkeys,
            toggle_clicking,
            stop_clicking,
            clear_records,
            record_count,
            is_running,
            set_always_on_top,
            list_windows,
            get_target,
            set_target,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AutoClick Studio");
}
