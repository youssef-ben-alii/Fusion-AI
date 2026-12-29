//! Who may use this PC's memory now: the test line, and the guard that watches free RAM.
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use serde_json::{json, Value};

use crate::{now, Engine, Res};

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u64,
    pub run: i64,
    pub task: String,
    pub score: i64,
    pub since: f64,
    pub now: bool,
}

impl Entry {
    /// One point per minute of waiting, so that a low score is never stuck for good.
    pub fn rank(&self, at: f64) -> f64 {
        self.score as f64 + (at - self.since) / 60.0
    }
}

/// Project commands run one at a time. The highest score goes first; agents never wait here.
#[derive(Default)]
pub struct TestLine {
    line: Mutex<Vec<Entry>>,
    moved: Condvar,
    last: AtomicU64,
}

fn sort(line: &mut [Entry]) {
    let at = now();
    line.sort_by(|a, b| {
        b.now.cmp(&a.now).then(b.rank(at).total_cmp(&a.rank(at))).then(a.since.total_cmp(&b.since))
    });
}

impl TestLine {
    pub fn waiting(&self) -> Vec<Entry> {
        let mut line = self.line.lock().clone();
        sort(&mut line);
        line
    }

    pub fn is_empty(&self) -> bool {
        self.line.lock().is_empty()
    }

    pub fn json(&self) -> Value {
        self.waiting()
            .iter()
            .map(|e| json!({"run": e.run, "task": e.task, "score": e.score, "since": e.since, "now": e.now}))
            .collect()
    }

    /// Wait for a turn. The place must be given back with `leave`.
    pub fn enter(&self, engine: &Engine, run: i64, task: &str, score: i64, since: f64) -> Res<u64> {
        let id = self.last.fetch_add(1, SeqCst);
        let busy = {
            let mut line = self.line.lock();
            line.push(Entry { id, run, task: task.into(), score, since, now: false });
            line.len() > 1
        };
        let r = self.wait_turn(engine, run, task, score, id, busy);
        if r.is_err() {
            self.leave(engine, id);
        }
        r.map(|_| id)
    }

    fn wait_turn(&self, engine: &Engine, run: i64, task: &str, score: i64, id: u64, busy: bool) -> Res<()> {
        if busy {
            engine.event(run, Some(task), "wait", &format!("Waiting to test, score {score} of 100"))?;
        }
        let mut told = false;
        loop {
            engine.check(run)?;
            let blocked = {
                let mut line = self.line.lock();
                sort(&mut line);
                let first = line.first().is_some_and(|e| e.id == id && !e.now);
                let full = engine.guard.level() > 0;
                if first && !full {
                    line[0].now = true;
                    break;
                }
                self.moved.wait_for(&mut line, Duration::from_secs(1)); // looks up each second, in case the run was stopped
                first && full
            };
            if blocked && !told {
                told = true;
                engine.event(run, Some(task), "wait", "This PC is almost out of memory: the test waits")?;
            }
        }
        engine.touch();
        Ok(())
    }

    pub fn leave(&self, engine: &Engine, id: u64) {
        self.line.lock().retain(|e| e.id != id);
        self.moved.notify_all();
        engine.touch();
    }
}

/// Watches free memory while work is going on, and acts in stages. It only stops what Fusion started.
///
/// Level 1: no new test starts. Level 2: the running test stops and goes back in line.
/// Level 3: everything stops and the runs are paused.
#[derive(Default)]
pub struct RamGuard {
    level: AtomicU32,
    counts: Mutex<(u32, u32)>,
}

const RISE: u32 = 3; // readings in a row before acting
const FALL: u32 = 5; // before relaxing
const MARGIN: f64 = 0.5; // GB above the limit before relaxing

impl RamGuard {
    pub fn level(&self) -> u32 {
        self.level.load(SeqCst)
    }

    /// Take one reading; a short spike changes nothing. Returns whether the level changed.
    pub fn reading(&self, free: f64, limits: [f64; 3]) -> bool {
        let level = self.level();
        let bad = limits.iter().filter(|x| free < **x).count() as u32;
        let calm = limits.iter().filter(|x| free < **x + MARGIN).count() as u32;
        let mut c = self.counts.lock();
        c.0 = if bad > level { c.0 + 1 } else { 0 };
        c.1 = if calm < level { c.1 + 1 } else { 0 };
        let new = if c.0 >= RISE {
            bad
        } else if c.1 >= FALL {
            calm
        } else {
            return false;
        };
        *c = (0, 0);
        self.level.store(new, SeqCst);
        true
    }
}
