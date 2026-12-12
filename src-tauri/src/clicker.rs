//! The click loop and the start/stop bookkeeping around it.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::config::{ClickConfig, ClickMode, ClickType, MouseButton};
use crate::input::{InputBackend, Point};
use crate::scenario::Scenario;
use crate::window::Hwnd;

/// What receives the clicks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// Real mouse input on the screen.
    Screen,
    /// Background clicks into one window; step points are inside its client area.
    Window(Hwnd),
}

/// One click and the wait after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanStep {
    /// `None` in Screen mode clicks wherever the pointer is.
    pub point: Option<Point>,
    pub button: MouseButton,
    pub click_type: ClickType,
    pub delay: Duration,
}

/// The window chosen for Window mode, with the middle of its client area (where it is clicked
/// when there is no scenario point).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowTarget {
    pub hwnd: Hwnd,
    pub center: Point,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPlan {
    pub surface: Surface,
    /// Clicked in order, round after round.
    pub steps: Vec<PlanStep>,
    pub limit: Option<u64>,
}

impl RunPlan {
    /// `cursor` is the pointer position when clicking starts; `window` is the chosen target
    /// window, needed in Window mode only. With Smart Click on, the scenario's steps are played
    /// with their own waits; otherwise one point is clicked at the Click Interval.
    pub fn from_config(
        cfg: &ClickConfig,
        scenario: &Scenario,
        cursor: Option<Point>,
        window: Option<WindowTarget>,
    ) -> Result<Self, String> {
        let surface = match cfg.mode {
            ClickMode::Screen => Surface::Screen,
            ClickMode::Window => {
                Surface::Window(window.ok_or("Choose a target window first.")?.hwnd)
            }
        };
        let use_scenario = cfg.smart_click && !scenario.steps.is_empty();
        if use_scenario && scenario.mode != cfg.mode {
            return Err("This scenario was made for the other Target mode.".into());
        }

        let steps = if use_scenario {
            scenario
                .steps
                .iter()
                .map(|s| PlanStep {
                    point: Some(Point { x: s.x, y: s.y }),
                    button: s.button,
                    click_type: s.click_type,
                    delay: Duration::from_millis(s.delay_ms.max(1)),
                })
                .collect()
        } else {
            let point = match (cfg.mode, window) {
                (ClickMode::Screen, _) => cursor.filter(|_| cfg.freeze_pointer),
                // The last scenario point when there is one, else the middle of the window.
                (ClickMode::Window, Some(window)) => Some(
                    scenario
                        .steps
                        .last()
                        .filter(|_| scenario.mode == ClickMode::Window)
                        .map_or(window.center, |s| Point { x: s.x, y: s.y }),
                ),
                (ClickMode::Window, None) => unreachable!("checked above"),
            };
            vec![PlanStep {
                point,
                button: cfg.button,
                click_type: cfg.click_type,
                delay: cfg.interval.to_duration(),
            }]
        };

        let counter = cfg.counter_enabled.then_some(cfg.counter_limit.max(1));
        let rounds = (use_scenario && scenario.loops > 0)
            .then(|| u64::from(scenario.loops) * steps.len() as u64);
        let limit = match (counter, rounds) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Ok(Self { surface, steps, limit })
    }

    /// Time for one round through all steps.
    #[cfg(test)]
    pub fn round_time(&self) -> Duration {
        self.steps.iter().map(|s| s.delay).sum()
    }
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
    /// Why clicking stopped by itself, when it was not a stop request or a limit.
    pub error: Option<String>,
}

/// Clicks the plan's steps in turn until stopped, until the limit, or until the target window
/// cannot be clicked. `on_click` gets the running total after every click.
pub fn run_loop(
    plan: &RunPlan,
    stop: &StopSignal,
    input: &mut impl InputBackend,
    mut on_click: impl FnMut(u64),
) -> Outcome {
    let mut clicks: u64 = 0;
    while !stop.is_stopped() && plan.limit.is_none_or(|limit| clicks < limit) {
        let step = &plan.steps[(clicks % plan.steps.len() as u64) as usize];
        match plan.surface {
            Surface::Window(hwnd) => {
                let point = step.point.unwrap_or(Point { x: 0, y: 0 });
                if let Err(error) = input.post_click(hwnd, point, step.button, step.click_type) {
                    return Outcome { clicks, error: Some(error) };
                }
            }
            Surface::Screen => {
                if let Some(point) = step.point {
                    input.move_to(point);
                }
                input.click(step.button, step.click_type);
            }
        }
        clicks += 1;
        on_click(clicks);
        if plan.limit == Some(clicks) || stop.wait(step.delay) {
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
    use crate::scenario::Step;

    #[derive(Debug, PartialEq, Eq)]
    enum Event {
        Move(Point),
        Click(MouseButton, ClickType),
        Post(Hwnd, Point, MouseButton, ClickType),
    }

    /// Records input with the time of each event; window clicks fail once `fail_after` of them
    /// were made.
    #[derive(Default)]
    struct Recorder {
        events: Vec<Event>,
        times: Vec<Instant>,
        fail_after: Option<usize>,
    }

    impl Recorder {
        fn push(&mut self, event: Event) {
            self.events.push(event);
            self.times.push(Instant::now());
        }
    }

    impl InputBackend for Recorder {
        fn move_to(&mut self, point: Point) {
            self.push(Event::Move(point));
        }
        fn click(&mut self, button: MouseButton, kind: ClickType) {
            self.push(Event::Click(button, kind));
        }
        fn post_click(
            &mut self,
            hwnd: Hwnd,
            client: Point,
            button: MouseButton,
            kind: ClickType,
        ) -> Result<(), String> {
            let posted = self.events.iter().filter(|e| matches!(e, Event::Post(..))).count();
            if self.fail_after.is_some_and(|n| posted >= n) {
                return Err("closed".into());
            }
            self.push(Event::Post(hwnd, client, button, kind));
            Ok(())
        }
    }

    const A: Point = Point { x: 10, y: 20 };
    const B: Point = Point { x: 30, y: 40 };
    const C: Point = Point { x: 5, y: 6 };
    const W1: Hwnd = 0x100;
    const LEFT: MouseButton = MouseButton::Left;
    const SINGLE: ClickType = ClickType::Single;

    fn step(point: Option<Point>, delay_ms: u64) -> PlanStep {
        PlanStep { point, button: LEFT, click_type: SINGLE, delay: Duration::from_millis(delay_ms) }
    }

    fn plan(surface: Surface, steps: Vec<PlanStep>, limit: Option<u64>) -> RunPlan {
        RunPlan { surface, steps, limit }
    }

    fn fast_config() -> ClickConfig {
        ClickConfig {
            interval: Interval { tenths: 0, thousandths: 1, ..Interval::default() },
            ..ClickConfig::default()
        }
    }

    fn scenario(mode: ClickMode, points: &[(Point, u64)], loops: u32) -> Scenario {
        Scenario {
            mode,
            loops,
            steps: points
                .iter()
                .map(|(p, delay_ms)| Step { x: p.x, y: p.y, delay_ms: *delay_ms, ..Step::default() })
                .collect(),
            ..Scenario::default()
        }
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
        let p = plan(Surface::Screen, vec![step(None, 1)], Some(3));
        let out = run_loop(&p, &StopSignal::default(), &mut rec, |c| seen.push(c));
        assert_eq!(out, Outcome { clicks: 3, error: None });
        assert_eq!(seen, [1, 2, 3]);
        assert!(rec.events.iter().all(|e| *e == Event::Click(LEFT, SINGLE)));
    }

    #[test]
    fn fixed_point_moves_back_before_every_click() {
        let mut rec = Recorder::default();
        let p = plan(Surface::Screen, vec![step(Some(A), 1)], Some(2));
        run_loop(&p, &StopSignal::default(), &mut rec, |_| {});
        let click = || Event::Click(LEFT, SINGLE);
        assert_eq!(rec.events, [Event::Move(A), click(), Event::Move(A), click()]);
    }

    #[test]
    fn steps_play_in_order_round_after_round() {
        let mut rec = Recorder::default();
        let p = plan(Surface::Screen, vec![step(Some(A), 1), step(Some(B), 1)], Some(5));
        run_loop(&p, &StopSignal::default(), &mut rec, |_| {});
        assert_eq!(moves(&rec), [A, B, A, B, A]);
    }

    #[test]
    fn each_step_waits_its_own_delay() {
        let mut rec = Recorder::default();
        let p = plan(Surface::Screen, vec![step(Some(A), 120), step(Some(B), 10)], Some(3));
        run_loop(&p, &StopSignal::default(), &mut rec, |_| {});
        let clicks: Vec<Instant> = rec
            .events
            .iter()
            .zip(&rec.times)
            .filter(|(e, _)| matches!(e, Event::Click(..)))
            .map(|(_, t)| *t)
            .collect();
        let after_a = clicks[1] - clicks[0];
        let after_b = clicks[2] - clicks[1];
        assert!(after_a >= Duration::from_millis(120), "{after_a:?}");
        assert!(after_b < after_a, "the short wait follows B: {after_b:?} vs {after_a:?}");
    }

    #[test]
    fn step_buttons_are_used() {
        let mut rec = Recorder::default();
        let mut s = step(Some(A), 1);
        s.button = MouseButton::Right;
        s.click_type = ClickType::Double;
        run_loop(&plan(Surface::Window(W1), vec![s], Some(1)), &StopSignal::default(), &mut rec, |_| {});
        assert_eq!(rec.events, [Event::Post(W1, A, MouseButton::Right, ClickType::Double)]);
    }

    #[test]
    fn window_mode_never_touches_the_pointer() {
        let mut rec = Recorder::default();
        let p = plan(Surface::Window(W1), vec![step(Some(A), 1), step(Some(B), 1)], Some(3));
        run_loop(&p, &StopSignal::default(), &mut rec, |_| {});
        let post = |p| Event::Post(W1, p, LEFT, SINGLE);
        assert_eq!(rec.events, [post(A), post(B), post(A)]);
    }

    #[test]
    fn window_mode_stops_with_the_error_when_the_window_is_gone() {
        let mut rec = Recorder { fail_after: Some(2), ..Recorder::default() };
        let p = plan(Surface::Window(W1), vec![step(Some(A), 1)], None);
        let out = run_loop(&p, &StopSignal::default(), &mut rec, |_| {});
        assert_eq!(out, Outcome { clicks: 2, error: Some("closed".into()) });
    }

    #[test]
    fn stopped_signal_prevents_any_click() {
        let stop = StopSignal::default();
        stop.stop();
        let mut rec = Recorder::default();
        let p = plan(Surface::Screen, vec![step(None, 1)], None);
        assert_eq!(run_loop(&p, &stop, &mut rec, |_| {}).clicks, 0);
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
                let p = plan(Surface::Screen, vec![step(None, 1)], None);
                run_loop(&p, &stop, &mut rec, |_| {})
            })
        };
        thread::sleep(Duration::from_millis(30));
        stop.stop();
        assert!(worker.join().unwrap().clicks >= 1);
    }

    #[test]
    fn screen_plan_uses_the_scenario_with_smart_click() {
        let cfg = ClickConfig { smart_click: true, ..fast_config() };
        let s = scenario(ClickMode::Screen, &[(A, 300), (B, 0)], 0);
        let p = RunPlan::from_config(&cfg, &s, Some(C), None).unwrap();
        assert_eq!(p.surface, Surface::Screen);
        assert_eq!(p.steps, [step(Some(A), 300), step(Some(B), 1)], "a 0 ms wait becomes 1 ms");
        assert_eq!(p.round_time(), Duration::from_millis(301));
        assert_eq!(p.limit, None);
    }

    #[test]
    fn screen_plan_without_smart_click_uses_freeze_and_interval() {
        let s = scenario(ClickMode::Screen, &[(A, 300)], 0);
        let mut cfg = ClickConfig { freeze_pointer: true, ..fast_config() };
        let p = RunPlan::from_config(&cfg, &s, Some(C), None).unwrap();
        assert_eq!(p.steps, [step(Some(C), 1)]);
        cfg.freeze_pointer = false;
        let p = RunPlan::from_config(&cfg, &s, Some(C), None).unwrap();
        assert_eq!(p.steps, [step(None, 1)]);
    }

    #[test]
    fn window_plan_needs_a_window() {
        let cfg = ClickConfig { mode: ClickMode::Window, ..fast_config() };
        assert!(RunPlan::from_config(&cfg, &Scenario::default(), None, None).is_err());
    }

    #[test]
    fn window_plan_clicks_last_point_or_center() {
        let cfg = ClickConfig { mode: ClickMode::Window, ..fast_config() };
        let window = Some(WindowTarget { hwnd: W1, center: C });
        let empty = Scenario::empty(ClickMode::Window);
        let p = RunPlan::from_config(&cfg, &empty, None, window).unwrap();
        assert_eq!((p.surface, p.steps[0].point), (Surface::Window(W1), Some(C)));
        let s = scenario(ClickMode::Window, &[(A, 5), (B, 5)], 0);
        let p = RunPlan::from_config(&cfg, &s, None, window).unwrap();
        assert_eq!(p.steps[0].point, Some(B));
    }

    #[test]
    fn scenario_mode_must_match() {
        let cfg = ClickConfig { smart_click: true, ..fast_config() };
        let s = scenario(ClickMode::Window, &[(A, 5)], 0);
        assert!(RunPlan::from_config(&cfg, &s, None, None).is_err());
    }

    #[test]
    fn loops_and_counter_limit_the_run() {
        let s = scenario(ClickMode::Screen, &[(A, 5), (B, 5), (C, 5)], 2);
        let mut cfg = ClickConfig { smart_click: true, ..fast_config() };
        let limit = |cfg: &ClickConfig| RunPlan::from_config(cfg, &s, None, None).unwrap().limit;
        assert_eq!(limit(&cfg), Some(6), "2 rounds of 3 steps");
        cfg.counter_enabled = true;
        cfg.counter_limit = 4;
        assert_eq!(limit(&cfg), Some(4), "the counter is lower");
        cfg.counter_limit = 0;
        assert_eq!(limit(&cfg), Some(1));
        cfg.smart_click = false;
        cfg.counter_limit = 42;
        assert_eq!(limit(&cfg), Some(42), "loops only count for scenarios");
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
