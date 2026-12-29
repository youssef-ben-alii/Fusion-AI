//! Who does a job when an AI is full, and how many tokens may be used.
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use rusqlite::params;
use serde_json::{json, Map, Value};

use crate::agents::{Choice, Left};
use crate::{now, text, Engine, Fail, Res};

const DAY: f64 = 86400.0;

/// Does this error mean that the account reached its limit?
pub fn is_full(why: &str) -> bool {
    static FULL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)usage limit|session limit|weekly limit|limit reached|(hit|reached) your .{0,20}limit|rate.?limit|quota|too many requests|resource.exhausted|\b429\b|out of (extra )?(usage|credits)").unwrap()
    });
    FULL.is_match(why)
}

pub(crate) fn short(n: i64) -> String {
    if n >= 1_000_000 { format!("{:.1} million", n as f64 / 1e6) } else { format!("{} thousand", n / 1000) }
}

impl Engine {
    /// What to call an AI.
    pub(crate) fn name(&self, ai: &str) -> String {
        self.ai(ai).ok().and_then(|a| a.name()).unwrap_or_else(|| {
            let mut c = ai.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
    }

    fn tokens(&self, filter: &str, args: impl rusqlite::Params) -> Res<i64> {
        let r = self.q(&format!("SELECT coalesce(sum(coalesce(tokens_in,0)+coalesce(tokens_out,0)),0) n FROM calls WHERE {filter}"), args)?;
        Ok(r[0]["n"].as_i64().unwrap_or(0))
    }

    pub(crate) fn tokens_of_run(&self, run: i64) -> Res<i64> {
        self.tokens("run=?", [run])
    }

    fn tokens_today(&self, ai: &str) -> Res<i64> {
        self.tokens("ai=? AND ts>?", params![ai, now() - DAY])
    }

    /// Why this AI cannot take a job now, or "".
    fn blocked(&self, c: &Value, ai: &str) -> Res<String> {
        let mut problem = self.ai(ai)?.problem();
        if !problem.is_empty() && self.here.lock().iter().any(|h| h.id == ai) {
            self.look_here(); // it may have been opened since
            problem = self.ai(ai)?.problem();
        }
        if !problem.is_empty() {
            return Ok(problem);
        }
        if let Some((until, why)) = self.full.lock().get(ai) {
            if *until > now() {
                return Ok(format!("{} is full: {why}", self.name(ai)));
            }
        }
        let limit = c["limits"]["day"][ai].as_i64().unwrap_or(0);
        if limit > 0 && self.tokens_today(ai)? >= limit {
            return Ok(format!("{} reached your limit of {} tokens in 24 hours.", self.name(ai), short(limit)));
        }
        Ok(String::new())
    }

    /// The AI for this job: the one you chose, or another one when it cannot work now.
    pub(crate) fn who(&self, c: &Value, run: i64, task: Option<&str>, role: &str) -> Res<Choice> {
        let mine = self.choice(c, role)?;
        let ai_of = |r: &str| text(&c["roles"][r]["ai"]);
        // Whoever built a part should not be the one who checks it, unless you chose it that way.
        let (builder, checker) = (ai_of("developer"), ai_of("reviewer"));
        let avoid = if builder == checker {
            None
        } else if role == "reviewer" {
            let last = self.q("SELECT ai FROM calls WHERE run=? AND task=? AND role IN ('developer','designer') AND result='ok'
                ORDER BY id DESC LIMIT 1", params![run, task])?;
            last.first().map(|r| text(&r["ai"]))
        } else {
            (role == "developer").then_some(checker)
        };
        let mut order = vec![mine.ai.clone()];
        if c["switch_when_full"] != false {
            order.extend(self.ais().into_iter().filter(|a| a.0 != mine.ai && a.1.backup()).map(|a| a.0));
        }
        order.sort_by_key(|a| Some(a) == avoid.as_ref());
        let mut why = String::new();
        for ai in order {
            let problem = self.blocked(c, &ai)?;
            if problem.is_empty() {
                if ai == mine.ai {
                    return Ok(mine);
                }
                let model = self.ai(&ai)?.everyday().to_string();
                return Ok(Choice { ai, model, effort: mine.effort });
            }
            if ai == mine.ai {
                why = problem;
            }
        }
        let others = if c["switch_when_full"] != false { " No other AI is free either." } else { "" };
        Err(Fail::msg(format!("{why}{others} Continue later, or choose another AI.")))
    }

    /// Remember that an AI is full, and until when.
    pub(crate) fn mark_full(&self, ai: &str, why: &str) {
        let resets = self.left.lock().get(ai).and_then(|l: &Left| l.resets.filter(|_| l.percent < 1.0));
        self.full.lock().insert(ai.into(), (resets.unwrap_or(now() + 1800.0), why.into()));
    }

    /// Stops new work at the limit of this idea. Work that is going on may finish first.
    pub(crate) fn within_limits(&self, c: &Value, run: i64) -> Res<()> {
        loop {
            let calls = self.q("SELECT count(*) n FROM calls WHERE run=? AND role NOT IN ('command','launcher')", [run])?;
            let (most, limit) = (c["max_calls_per_run"].as_i64().unwrap_or(60), c["limits"]["idea"].as_i64().unwrap_or(0));
            let why = if calls[0]["n"].as_i64() >= Some(most) {
                format!("This idea reached {most} AI calls. Raise that limit in Settings, then continue.")
            } else if limit > 0 && self.tokens_of_run(run)? >= limit {
                format!("This idea used the {} tokens you allow. Raise it in Settings, then continue.", short(limit))
            } else {
                return Ok(());
            };
            if self.q("SELECT 1 FROM calls WHERE run=? AND result='running'", [run])?.is_empty() {
                return Err(Fail::msg(why));
            }
            self.check(run)?;
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Say once when 80 % of a limit is used.
    pub(crate) fn warn(&self, c: &Value, run: i64, ai: &str, used: i64) -> Res<()> {
        let tell = |what: String, limit: i64, total: i64| {
            let mark = limit * 8 / 10;
            if limit > 0 && total >= mark && total - used < mark {
                self.notify("80 % of a limit is used", &what);
                return self.event(run, None, "bad", &what);
            }
            Ok(())
        };
        let (idea, day) = (c["limits"]["idea"].as_i64().unwrap_or(0), c["limits"]["day"][ai].as_i64().unwrap_or(0));
        tell(format!("This idea used 80 % of its {} tokens", short(idea)), idea, self.tokens_of_run(run)?)?;
        tell(format!("{} used 80 % of its {} tokens for 24 hours", self.name(ai), short(day)), day, self.tokens_today(ai)?)
    }

    /// Ask each AI how much is left. Slow, so only when the owner looks at it.
    pub fn refresh_usage(&self) {
        self.look_here();
        let ais = self.ais();
        std::thread::scope(|s| {
            for (name, ai) in &ais {
                s.spawn(move || {
                    let left = if ai.problem().is_empty() { ai.left() } else { None };
                    let mut all = self.left.lock();
                    match left {
                        Some(l) => {
                            if l.percent >= 1.0 {
                                self.full.lock().remove(name);
                            }
                            all.insert(name.clone(), l)
                        }
                        None => all.remove(name),
                    };
                });
            }
        });
        self.touch();
    }

    pub(crate) fn usage_json(&self, c: &Value) -> Res<Value> {
        let mut all = Map::new();
        for (ai, _) in &self.ais() {
            let week = self.tokens("ai=? AND ts>?", params![ai, now() - 7.0 * DAY])?;
            let full = self.full.lock().get(ai).filter(|f| f.0 > now()).cloned();
            let left = self.left.lock().get(ai).cloned();
            all.insert(ai.clone(), json!({"day": self.tokens_today(ai)?, "week": week, "limit": c["limits"]["day"][ai],
                "full": full.map(|f| json!({"until": f.0, "why": f.1})),
                "left": left.map(|l| json!({"percent": l.percent.round(), "resets": l.resets}))}));
        }
        Ok(Value::Object(all))
    }
}
