//! The click loop and the start/stop bookkeeping around it.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::config::{ClickConfig, ClickMode, ClickType, MouseButton};
use crate::input::{InputBackend, Point, Record};
use crate::window::Hwnd;

/// Where each click lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Targets {
    /// Wherever the pointer is.
    Current,
    /// Always the same screen point (Freeze Pointer).
    Fixed(Point),
    /// The recorded screen points in turn (Smart Click).
    Cycle(Vec<Point>),
    /// Points inside one window, in turn, clicked in the background.
    Window { hwnd: Hwnd, points: Vec<Point> },
}

/// The window chosen for Window mode, with the middle of its client area (where it is clicked
/// when no point was picked in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowTarget {
    pub hwnd: Hwnd,
    pub center: Point,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPlan {
    pub button: MouseButton,
    pub click_type: ClickType,
    pub interval: Duration,
    pub limit: Option<u64>,
    pub targets: Targets,
}

impl RunPlan {
    /// `cursor` is the pointer position when clicking starts; `window` is the chosen target
    /// window, needed in Window mode only.
    pub fn from_config(
        cfg: &ClickConfig,
        records: &[Record],
        cursor: Option<Point>,
        window: Option<WindowTarget>,
    ) -> Result<Self, String> {
        let targets = match cfg.mode {
            ClickMode::Screen => {
                if cfg.smart_click && !records.is_empty() {
                    Targets::Cycle(records.iter().map(|r| r.screen).collect())
                } else if cfg.freeze_pointer {
                    cursor.map_or(Targets::Current, Targets::Fixed)
                } else {
                    Targets::Current
                }
            }
            ClickMode::Window => {
                let Some(window) = window else {
                    return Err("Choose a target window first.".into());
                };
                let picked: Vec<Point> =
                    records.iter().filter(|r| r.hwnd == window.hwnd).map(|r| r.client).collect();
                let points = match picked.last() {
                    None => vec![window.center],
                    Some(_) if cfg.smart_click => picked,
                    Some(last) => vec![*last],
                };
                Targets::Window { hwnd: window.hwnd, points }
            }
        };
        Ok(Self {
            button: cfg.button,
            click_type: cfg.click_type,
            interval: cfg.interval.to_duration(),
            limit: cfg.counter_enabled.then_some(cfg.counter_limit.max(1)),
            targets,
        })
    }
}

fn nth<T: Copy>(items: &[T], step: u64) -> T {
    items[(step % items.len() as u64) as usize]
}

/// A stop flag a sleeping loop wakes up on at once.
#[derive(Default)]
pub struct StopSignal {
    stopped: Mutex<bool>,
    wake: Condvar,
}

impl StopSignal {
    pub fn stop(&self) {
        *self.stopped.lock().unwrap() = true;
        self.wake.notify_all();
    }

    pub fn is_stopped(&self) -> bool {
        *self.stopped.lock().unwrap()
    }

    /// Waits `timeout`; returns `true` as soon as the signal is stopped.
    pub fn wait(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut stopped = self.stopped.lock().unwrap();
        while !*stopped {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            stopped = self.wake.wait_timeout(stopped, deadline - now).unwrap().0;
        }
        true
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub clicks: u64,
    /// Why clicking stopped by itself, when it was not a stop request or the counter.
    pub error: Option<String>,
}

/// Clicks until stopped, until the counter limit, or until the target window cannot be clicked.
/// `on_click` gets the running total after every click.
pub fn run_loop(
    plan: &RunPlan,
    stop: &StopSignal,
    input: &mut impl InputBackend,
    mut on_click: impl FnMut(u64),
) -> Outcome {
    let mut clicks = 0;
    while !stop.is_stopped() && plan.limit.is_none_or(|limit| clicks < limit) {
        match &plan.targets {
            Targets::Window { hwnd, points } => {
                if let Err(error) =
                    input.post_click(*hwnd, nth(points, clicks), plan.button, plan.click_type)
                {
                    return Outcome { clicks, error: Some(error) };
                }
            }
            screen => {
                match screen {
                    Targets::Fixed(p) => input.move_to(*p),
                    Targets::Cycle(points) => input.move_to(nth(points, clicks)),
                    _ => {}
                }
                input.click(plan.button, plan.click_type);
            }
        }
        clicks += 1;
        on_click(clicks);
        if plan.limit == Some(clicks) || stop.wait(plan.interval) {
            break;
        }
    }
    Outcome { clicks, error: None }
}

/// Which run, if any, is the live one.
#[derive(Default)]
pub struct Clicker {
    current: Mutex<Option<Arc<StopSignal>>>,
}

impl Clicker {
    pub fn is_running(&self) -> bool {
        self.current.lock().unwrap().as_ref().is_some_and(|s| !s.is_stopped())
    }

    /// Makes a new run the live one and returns its stop signal.
    pub fn begin(&self) -> Arc<StopSignal> {
        let signal = Arc::new(StopSignal::default());
        if let Some(old) = self.current.lock().unwrap().replace(signal.clone()) {
            old.stop();
        }
        signal
    }

    /// Stops the live run; returns whether one was running.
    pub fn stop(&self) -> bool {
        match self.current.lock().unwrap().as_ref() {
            Some(signal) if !signal.is_stopped() => {
                signal.stop();
                true
            }
            _ => false,
        }
    }

    /// Whether `signal` belongs to the live run (a newer start replaces it).
    pub fn is_current(&self, signal: &Arc<StopSignal>) -> bool {
        self.current.lock().unwrap().as_ref().is_some_and(|s| Arc::ptr_eq(s, signal))
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;
    use crate::config::Interval;

    #[derive(Debug, PartialEq, Eq)]
    enum Event {
        Move(Point),
        Click(MouseButton, ClickType),
        Post(Hwnd, Point),
    }

    /// Records input; window clicks fail once `fail_after` of them were made.
    #[derive(Default)]
    struct Recorder {
        events: Vec<Event>,
        fail_after: Option<usize>,
    }

    impl InputBackend for Recorder {
        fn move_to(&mut self, point: Point) {
            self.events.push(Event::Move(point));
        }
        fn click(&mut self, button: MouseButton, kind: ClickType) {
            self.events.push(Event::Click(button, kind));
        }
        fn post_click(
            &mut self,
            hwnd: Hwnd,
            client: Point,
            _: MouseButton,
            _: ClickType,
        ) -> Result<(), String> {
            let posted = self.events.iter().filter(|e| matches!(e, Event::Post(..))).count();
            if self.fail_after.is_some_and(|n| posted >= n) {
                return Err("closed".into());
            }
            self.events.push(Event::Post(hwnd, client));
            Ok(())
        }
    }

    const A: Point = Point { x: 10, y: 20 };
    const B: Point = Point { x: 30, y: 40 };
    const C: Point = Point { x: 5, y: 6 };
    const W1: Hwnd = 0x100;
    const W2: Hwnd = 0x200;

    fn rec(hwnd: Hwnd, client: Point) -> Record {
        Record { screen: Point { x: client.x + 1000, y: client.y + 1000 }, hwnd, client }
    }

    fn plan(limit: Option<u64>, targets: Targets) -> RunPlan {
        RunPlan {
            button: MouseButton::Left,
            click_type: ClickType::Single,
            interval: Duration::from_millis(1),
            limit,
            targets,
        }
    }

    fn fast_config() -> ClickConfig {
        ClickConfig {
            interval: Interval { tenths: 0, thousandths: 1, ..Interval::default() },
            ..ClickConfig::default()
        }
    }

    fn window_config(smart_click: bool) -> ClickConfig {
        ClickConfig { mode: ClickMode::Window, smart_click, ..fast_config() }
    }

    fn moves(rec: &Recorder) -> Vec<Point> {
        rec.events
            .iter()
            .filter_map(|e| match e {
                Event::Move(p) => Some(*p),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn counter_stops_after_the_limit() {
        let mut rec = Recorder::default();
        let mut seen = Vec::new();
        let out = run_loop(&plan(Some(3), Targets::Current), &StopSignal::default(), &mut rec, |c| {
            seen.push(c)
        });
        assert_eq!(out, Outcome { clicks: 3, error: None });
        assert_eq!(seen, [1, 2, 3]);
        assert_eq!(rec.events.len(), 3);
        assert!(rec.events.iter().all(|e| matches!(e, Event::Click(..))));
    }

    #[test]
    fn freeze_pointer_moves_back_before_every_click() {
        let mut rec = Recorder::default();
        run_loop(&plan(Some(2), Targets::Fixed(A)), &StopSignal::default(), &mut rec, |_| {});
        let click = || Event::Click(MouseButton::Left, ClickType::Single);
        assert_eq!(rec.events, [Event::Move(A), click(), Event::Move(A), click()]);
    }

    #[test]
    fn smart_click_cycles_through_the_records() {
        let mut rec = Recorder::default();
        run_loop(&plan(Some(5), Targets::Cycle(vec![A, B])), &StopSignal::default(), &mut rec, |_| {});
        assert_eq!(moves(&rec), [A, B, A, B, A]);
    }

    #[test]
    fn window_mode_never_touches_the_pointer() {
        let mut rec = Recorder::default();
        let targets = Targets::Window { hwnd: W1, points: vec![A, B] };
        run_loop(&plan(Some(3), targets), &StopSignal::default(), &mut rec, |_| {});
        assert_eq!(rec.events, [Event::Post(W1, A), Event::Post(W1, B), Event::Post(W1, A)]);
    }

    #[test]
    fn window_mode_stops_with_the_error_when_the_window_is_gone() {
        let mut rec = Recorder { fail_after: Some(2), ..Recorder::default() };
        let targets = Targets::Window { hwnd: W1, points: vec![A] };
        let out = run_loop(&plan(None, targets), &StopSignal::default(), &mut rec, |_| {});
        assert_eq!(out, Outcome { clicks: 2, error: Some("closed".into()) });
    }

    #[test]
    fn stopped_signal_prevents_any_click() {
        let stop = StopSignal::default();
        stop.stop();
        let mut rec = Recorder::default();
        assert_eq!(run_loop(&plan(None, Targets::Current), &stop, &mut rec, |_| {}).clicks, 0);
        assert!(rec.events.is_empty());
    }

    #[test]
    fn stop_wakes_a_long_wait_at_once() {
        let stop = Arc::new(StopSignal::default());
        let waiter = {
            let stop = stop.clone();
            thread::spawn(move || {
                let started = Instant::now();
                let stopped = stop.wait(Duration::from_secs(60));
                (stopped, started.elapsed())
            })
        };
        thread::sleep(Duration::from_millis(50));
        stop.stop();
        let (stopped, elapsed) = waiter.join().unwrap();
        assert!(stopped);
        assert!(elapsed < Duration::from_secs(5));
    }

    #[test]
    fn unlimited_run_stops_on_signal() {
        let stop = Arc::new(StopSignal::default());
        let worker = {
            let stop = stop.clone();
            thread::spawn(move || {
                let mut rec = Recorder::default();
                run_loop(&plan(None, Targets::Current), &stop, &mut rec, |_| {})
            })
        };
        thread::sleep(Duration::from_millis(30));
        stop.stop();
        assert!(worker.join().unwrap().clicks >= 1);
    }

    #[test]
    fn screen_plan_prefers_smart_click_then_freeze_then_pointer() {
        let mut cfg = fast_config();
        cfg.smart_click = true;
        cfg.freeze_pointer = true;
        let records = [rec(W1, A)];
        let screen_a = records[0].screen;
        let p = |cfg: &ClickConfig, records: &[Record]| {
            RunPlan::from_config(cfg, records, Some(B), None).unwrap().targets
        };
        assert_eq!(p(&cfg, &records), Targets::Cycle(vec![screen_a]));
        // Smart Click without records falls back to Freeze Pointer.
        assert_eq!(p(&cfg, &[]), Targets::Fixed(B));
        cfg.freeze_pointer = false;
        assert_eq!(p(&cfg, &[]), Targets::Current);
    }

    #[test]
    fn window_plan_needs_a_window() {
        assert!(RunPlan::from_config(&window_config(false), &[], Some(A), None).is_err());
    }

    #[test]
    fn window_plan_clicks_the_center_without_picked_points() {
        let window = WindowTarget { hwnd: W1, center: C };
        let records = [rec(W2, A)]; // picked in another window: ignored
        let plan = RunPlan::from_config(&window_config(true), &records, None, Some(window)).unwrap();
        assert_eq!(plan.targets, Targets::Window { hwnd: W1, points: vec![C] });
    }

    #[test]
    fn window_plan_uses_the_last_pick_or_all_picks_with_smart_click() {
        let window = Some(WindowTarget { hwnd: W1, center: C });
        let records = [rec(W1, A), rec(W2, C), rec(W1, B)];
        let plain = RunPlan::from_config(&window_config(false), &records, None, window).unwrap();
        assert_eq!(plain.targets, Targets::Window { hwnd: W1, points: vec![B] });
        let smart = RunPlan::from_config(&window_config(true), &records, None, window).unwrap();
        assert_eq!(smart.targets, Targets::Window { hwnd: W1, points: vec![A, B] });
    }

    #[test]
    fn plan_limit_follows_the_counter() {
        let mut cfg = fast_config();
        let limit = |cfg: &ClickConfig| RunPlan::from_config(cfg, &[], None, None).unwrap().limit;
        assert_eq!(limit(&cfg), None);
        cfg.counter_enabled = true;
        cfg.counter_limit = 0;
        assert_eq!(limit(&cfg), Some(1));
        cfg.counter_limit = 42;
        assert_eq!(limit(&cfg), Some(42));
    }

    #[test]
    fn clicker_tracks_the_live_run() {
        let clicker = Clicker::default();
        assert!(!clicker.is_running());
        assert!(!clicker.stop());

        let first = clicker.begin();
        assert!(clicker.is_running() && clicker.is_current(&first));

        let second = clicker.begin();
        assert!(first.is_stopped(), "a new run stops the old one");
        assert!(!clicker.is_current(&first) && clicker.is_current(&second));

        assert!(clicker.stop());
        assert!(!clicker.is_running());
        assert!(clicker.is_current(&second), "a stopped run stays current until replaced");
    }
}
