mod clicker;
mod config;
mod input;

use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use clicker::{Clicker, RunPlan, run_loop};
use config::{ClickConfig, Hotkey};
use input::{HighResTimer, Point, SystemInput};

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
    records: Mutex<Vec<Point>>,
    clicker: Clicker,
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

fn emit_status(app: &AppHandle, running: bool, clicks: u64) {
    let _ = app.emit("clicker-status", Status { running, clicks });
}

fn emit_records(app: &AppHandle, count: usize) {
    let _ = app.emit("clicker-records", count);
}

/// Starts clicking, or stops it if it is running. Returns whether it is running afterwards.
fn toggle(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    if state.clicker.stop() {
        return false;
    }

    let cfg = state.config.lock().unwrap().clone();
    let records = state.records.lock().unwrap().clone();
    let plan = RunPlan::from_config(&cfg, &records, input::cursor_pos());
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
        let total = run_loop(&plan, &signal, &mut SystemInput, |clicks| {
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
        emit_status(&app, false, total);
        if cfg.show_on_stop
            && let Some(window) = main_window(&app)
        {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    });
    true
}

/// Adds the pointer position to the Smart Click points.
fn record_point(app: &AppHandle) {
    let Some(point) = input::cursor_pos() else { return };
    let state = app.state::<AppState>();
    let count = {
        let mut records = state.records.lock().unwrap();
        records.push(point);
        records.len()
    };
    emit_records(app, count);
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
        toggle(app);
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
fn set_config(config: ClickConfig, state: State<'_, AppState>) {
    *state.config.lock().unwrap() = config;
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
fn toggle_clicking(app: AppHandle) -> bool {
    toggle(&app)
}

#[tauri::command]
fn stop_clicking(state: State<'_, AppState>) -> bool {
    state.clicker.stop()
}

#[tauri::command]
fn clear_records(app: AppHandle, state: State<'_, AppState>) {
    state.records.lock().unwrap().clear();
    emit_records(&app, 0);
}

#[tauri::command]
fn record_count(state: State<'_, AppState>) -> usize {
    state.records.lock().unwrap().len()
}

#[tauri::command]
fn is_running(state: State<'_, AppState>) -> bool {
    state.clicker.is_running()
}

#[tauri::command]
fn set_always_on_top(window: WebviewWindow, on: bool) -> Result<(), String> {
    window.set_always_on_top(on).map_err(|e| e.to_string())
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running AutoClick Studio");
}
