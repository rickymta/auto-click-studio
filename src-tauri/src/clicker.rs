//! The click loop and the start/stop bookkeeping around it.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::config::{ClickConfig, ClickType, MouseButton};
use crate::input::{InputBackend, Point};

/// Where each click lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Targets {
    /// Wherever the pointer is.
    Current,
    /// Always the same point (Freeze Pointer).
    Fixed(Point),
    /// The recorded points in turn (Smart Click).
    Cycle(Vec<Point>),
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
    /// `cursor` is the pointer position when clicking starts.
    pub fn from_config(cfg: &ClickConfig, records: &[Point], cursor: Option<Point>) -> Self {
        let targets = if cfg.smart_click && !records.is_empty() {
            Targets::Cycle(records.to_vec())
        } else if cfg.freeze_pointer {
            cursor.map_or(Targets::Current, Targets::Fixed)
        } else {
            Targets::Current
        };
        Self {
            button: cfg.button,
            click_type: cfg.click_type,
            interval: cfg.interval.to_duration(),
            limit: cfg.counter_enabled.then_some(cfg.counter_limit.max(1)),
            targets,
        }
    }

    fn target(&self, step: u64) -> Option<Point> {
        match &self.targets {
            Targets::Current => None,
            Targets::Fixed(p) => Some(*p),
            Targets::Cycle(points) => Some(points[(step % points.len() as u64) as usize]),
        }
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

/// Clicks until stopped or until the counter limit; returns how many clicks were made.
/// `on_click` gets the running total after every click.
pub fn run_loop(
    plan: &RunPlan,
    stop: &StopSignal,
    input: &mut impl InputBackend,
    mut on_click: impl FnMut(u64),
) -> u64 {
    let mut clicks = 0;
    while !stop.is_stopped() && plan.limit.is_none_or(|limit| clicks < limit) {
        if let Some(point) = plan.target(clicks) {
            input.move_to(point);
        }
        input.click(plan.button, plan.click_type);
        clicks += 1;
        on_click(clicks);
        if plan.limit == Some(clicks) || stop.wait(plan.interval) {
            break;
        }
    }
    clicks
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
    }

    #[derive(Default)]
    struct Recorder(Vec<Event>);

    impl InputBackend for Recorder {
        fn move_to(&mut self, point: Point) {
            self.0.push(Event::Move(point));
        }
        fn click(&mut self, button: MouseButton, kind: ClickType) {
            self.0.push(Event::Click(button, kind));
        }
    }

    const A: Point = Point { x: 10, y: 20 };
    const B: Point = Point { x: 30, y: 40 };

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

    #[test]
    fn counter_stops_after_the_limit() {
        let mut rec = Recorder::default();
        let mut seen = Vec::new();
        let n = run_loop(&plan(Some(3), Targets::Current), &StopSignal::default(), &mut rec, |c| {
            seen.push(c)
        });
        assert_eq!(n, 3);
        assert_eq!(seen, [1, 2, 3]);
        assert_eq!(rec.0.len(), 3);
        assert!(rec.0.iter().all(|e| matches!(e, Event::Click(..))));
    }

    #[test]
    fn freeze_pointer_moves_back_before_every_click() {
        let mut rec = Recorder::default();
        run_loop(&plan(Some(2), Targets::Fixed(A)), &StopSignal::default(), &mut rec, |_| {});
        let click = || Event::Click(MouseButton::Left, ClickType::Single);
        assert_eq!(rec.0, [Event::Move(A), click(), Event::Move(A), click()]);
    }

    #[test]
    fn smart_click_cycles_through_the_records() {
        let mut rec = Recorder::default();
        run_loop(&plan(Some(5), Targets::Cycle(vec![A, B])), &StopSignal::default(), &mut rec, |_| {});
        let moves: Vec<_> = rec
            .0
            .iter()
            .filter_map(|e| match e {
                Event::Move(p) => Some(*p),
                Event::Click(..) => None,
            })
            .collect();
        assert_eq!(moves, [A, B, A, B, A]);
    }

    #[test]
    fn stopped_signal_prevents_any_click() {
        let stop = StopSignal::default();
        stop.stop();
        let mut rec = Recorder::default();
        assert_eq!(run_loop(&plan(None, Targets::Current), &stop, &mut rec, |_| {}), 0);
        assert!(rec.0.is_empty());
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
        assert!(worker.join().unwrap() >= 1);
    }

    #[test]
    fn plan_prefers_smart_click_then_freeze_then_pointer() {
        let mut cfg = fast_config();
        cfg.smart_click = true;
        cfg.freeze_pointer = true;
        assert_eq!(RunPlan::from_config(&cfg, &[A], Some(B)).targets, Targets::Cycle(vec![A]));
        // Smart Click without records falls back to Freeze Pointer.
        assert_eq!(RunPlan::from_config(&cfg, &[], Some(B)).targets, Targets::Fixed(B));
        cfg.freeze_pointer = false;
        assert_eq!(RunPlan::from_config(&cfg, &[], Some(B)).targets, Targets::Current);
    }

    #[test]
    fn plan_limit_follows_the_counter() {
        let mut cfg = fast_config();
        assert_eq!(RunPlan::from_config(&cfg, &[], None).limit, None);
        cfg.counter_enabled = true;
        cfg.counter_limit = 0;
        assert_eq!(RunPlan::from_config(&cfg, &[], None).limit, Some(1));
        cfg.counter_limit = 42;
        assert_eq!(RunPlan::from_config(&cfg, &[], None).limit, Some(42));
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
