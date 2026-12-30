//! The pipeline: plan -> (you) -> code -> tests -> review -> (you) -> merge.
//!
//! Plain code makes every decision here. Agents only return answers and edit files in
//! their own Git worktree. All state is in SQLite, so a restart resumes where it stopped.
pub mod agents;
pub mod connect;
mod finish;
pub mod limits;
pub mod line;
mod manage;
mod open;
pub mod places;
mod steps;
pub mod winproc;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex, ReentrantMutex, RwLock};
use regex::Regex;
use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, Params};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use agents::{Ai, Choice, EFFORTS};
use line::{RamGuard, TestLine};
use places::World;

/// Why a step ended early.
#[derive(Debug)]
pub enum Fail {
    /// The run was paused or stopped, or Fusion is closing.
    Halt,
    Problem(String),
}

pub type Res<T> = Result<T, Fail>;

impl Fail {
    pub fn msg(text: impl Into<String>) -> Fail {
        Fail::Problem(text.into())
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fail::Halt => f.write_str("Paused or stopped."),
            Fail::Problem(p) => f.write_str(p),
        }
    }
}

macro_rules! from {
    ($($t:ty),*) => { $(impl From<$t> for Fail { fn from(e: $t) -> Fail { Fail::Problem(e.to_string()) } })* };
}
from!(std::io::Error, rusqlite::Error, serde_json::Error);

const STEPS: [&str; 7] = ["setup", "code", "write_tests", "test", "review", "github", "merge"]; // work the engine can do now
pub const DEFAULT_CONFIG: &str = include_str!("../default_config.json");

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS runs(id INTEGER PRIMARY KEY, project TEXT, base TEXT, request TEXT, test_cmd TEXT,
  setup_cmd TEXT, status TEXT, note TEXT DEFAULT '', wish TEXT DEFAULT '', prev TEXT DEFAULT '', created REAL);
CREATE TABLE IF NOT EXISTS tasks(run INTEGER, id TEXT, pos INTEGER, title TEXT, goal TEXT, files TEXT, deps TEXT,
  done_when TEXT, status TEXT DEFAULT 'todo', attempt INTEGER DEFAULT 0, feedback TEXT DEFAULT '',
  tests_ready INTEGER DEFAULT 0, review TEXT DEFAULT '{}', PRIMARY KEY(run, id));
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, run INTEGER, task TEXT, kind TEXT, text TEXT, ts REAL);
CREATE TABLE IF NOT EXISTS calls(id INTEGER PRIMARY KEY, run INTEGER, task TEXT, role TEXT, ai TEXT, model TEXT,
  effort TEXT, ts REAL, seconds REAL, peak_mb INTEGER, tokens_in INTEGER, tokens_out INTEGER, result TEXT);
CREATE TABLE IF NOT EXISTS projects(path TEXT PRIMARY KEY COLLATE NOCASE, added REAL, hidden INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS ideas(id INTEGER PRIMARY KEY, text TEXT, ts REAL);
";

/// Added after the first version: existing data gets these columns at the next start.
const COLUMNS: [(&str, &str, &str); 12] = [
    ("projects", "about", "TEXT DEFAULT ''"),
    ("runs", "image", "TEXT DEFAULT ''"),
    ("runs", "github", "INTEGER DEFAULT 0"),
    ("runs", "launch", "TEXT DEFAULT ''"),
    ("runs", "plan_mode", "TEXT DEFAULT 'ask'"),
    ("runs", "style", "TEXT DEFAULT ''"),
    ("runs", "plan_audit", "TEXT DEFAULT ''"),
    ("runs", "audit", "TEXT DEFAULT ''"),
    ("runs", "looked", "INTEGER DEFAULT 0"),
    ("runs", "audited", "INTEGER DEFAULT 0"),
    ("tasks", "scores", "TEXT DEFAULT '{}'"),
    ("tasks", "role", "TEXT DEFAULT 'developer'"),
];

#[derive(Deserialize, Clone, Debug)]
pub struct Run {
    pub id: i64,
    pub project: String,
    pub base: String,
    pub request: String,
    pub test_cmd: String,
    pub setup_cmd: String,
    pub status: String,
    pub note: String,
    pub wish: String,
    pub prev: String,
    pub created: f64,
    pub image: String,
    pub github: i64,
    pub launch: String,
    pub plan_mode: String,
    pub style: String,
    pub audit: String,
    pub looked: i64,
    pub audited: i64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Task {
    pub run: i64,
    pub id: String,
    pub title: String,
    pub goal: String,
    pub files: String,
    pub deps: String,
    pub done_when: String,
    pub status: String,
    pub attempt: i64,
    pub feedback: String,
    pub tests_ready: i64,
    pub scores: String,
    pub role: String,
}

/// What the owner fills in to start. An empty image means the one in the settings, an empty mode too.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct New {
    pub project: String,
    pub request: String,
    pub test_cmd: String,
    pub setup_cmd: String,
    pub image: String,
    pub github: bool,
    pub plan_mode: String,
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

pub fn is_test(path: &str) -> bool {
    static TEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(^|/)(tests?|__tests__|specs?)/|(^|/)(test_[^/]*|conftest\.py|[^/]*(_test|\.test|\.spec)\.[^/]+)$").unwrap()
    });
    TEST.is_match(&path.to_lowercase())
}

/// Git without the project's hooks: agents could otherwise make them run.
/// Returns (worked, output, errors).
pub fn try_git(cwd: &Path, args: &[&str]) -> Res<(bool, String, String)> {
    let or = |a: &str, b: &str| if a.is_empty() { b.to_string() } else { a.to_string() };
    let (name, email) = manage::SIGNATURE.read().clone();
    let (name, email) = (format!("user.name={}", or(&name, "Fusion engine")), format!("user.email={}", or(&email, "fusion@localhost")));
    let safe = ["core.longpaths=true", "core.hooksPath=/dev/null", "commit.gpgsign=false", &name, &email];
    let r = Command::new("git").arg("--literal-pathspecs").args(safe.iter().flat_map(|s| ["-c", s])).args(args)
        .current_dir(cwd).stdin(Stdio::null()).creation_flags(winproc::NO_WINDOW).output()
        .map_err(|e| Fail::msg(format!("Git could not start: {e}")))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n").trim().to_string();
    Ok((r.status.success(), text(&r.stdout), text(&r.stderr)))
}

pub fn git(cwd: &Path, args: &[&str]) -> Res<String> {
    let (ok, out, err) = try_git(cwd, args)?;
    if ok { Ok(out) } else { Err(Fail::msg(format!("git {}: {}", args[0], last(if err.is_empty() { &out } else { &err }, 400)))) }
}

/// The last n characters.
fn last(text: &str, n: usize) -> &str {
    let skip = text.chars().count().saturating_sub(n);
    text.char_indices().nth(skip).map_or("", |(i, _)| &text[i..])
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn capped(v: &Value) -> i64 {
    v.as_i64().or(v.as_f64().map(|f| f as i64)).unwrap_or(50).clamp(0, 100)
}

/// What is wrong with a plan, or "".
pub fn check_plan(tasks: &[Value]) -> &'static str {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,20}$").unwrap());
    let ids: Vec<String> = tasks.iter().map(|t| text(&t["id"])).collect();
    if !(1..=8).contains(&tasks.len()) {
        return "A plan needs 1 to 8 tasks.";
    }
    // Windows does not tell A from a in file names, and each task has files of its own.
    if ids.iter().map(|i| i.to_lowercase()).collect::<HashSet<_>>().len() != ids.len() || !ids.iter().all(|i| ID.is_match(i)) {
        return "Task ids must be unique and short: letters, digits, - and _ only.";
    }
    let mut done: HashSet<String> = HashSet::new();
    while done.len() < ids.len() {
        let ready: Vec<String> = tasks
            .iter()
            .filter(|t| !done.contains(&text(&t["id"])) && strings(&t["depends_on"]).iter().all(|d| done.contains(d)))
            .map(|t| text(&t["id"]))
            .collect();
        if ready.is_empty() {
            return "Tasks depend on each other in a circle, or on a task that does not exist.";
        }
        done.extend(ready);
    }
    ""
}

/// The settings of one agent: a role of the team, or an agent the owner added.
fn agent<'a>(config: &'a Value, role: &str) -> Option<&'a Value> {
    let helper = config["helpers"].as_array().into_iter().flatten().find(|h| h["id"] == role);
    helper.or(Some(&config["roles"][role]).filter(|r| r.is_object()))
}

/// Put `new` over `old`, object by object.
fn merge_json(old: &mut Value, new: Value) {
    match (old, new) {
        (Value::Object(o), Value::Object(n)) => n.into_iter().for_each(|(k, v)| merge_json(o.entry(k).or_insert(Value::Null), v)),
        (o, n) => *o = n,
    }
}

type Team = Vec<(String, Arc<dyn Ai>)>;
type Key = (i64, Option<String>);
const FINISH: &str = "@finish"; // the work after the last part

pub struct Engine {
    data: PathBuf,
    config_path: PathBuf,
    /// Claude, Codex and Antigravity.
    fixed: Team,
    /// All of them, with the AIs that are connected through their address.
    ais: RwLock<Team>,
    /// What the last look at this PC found.
    here: Mutex<Vec<connect::Connection>>,
    pub world: Box<dyn World>,
    db: ReentrantMutex<Connection>,
    config_lock: Mutex<()>,
    merge_lock: Mutex<()>,
    tree_lock: Mutex<()>,
    version: Mutex<u64>,
    changed: Condvar,
    busy: Mutex<HashSet<Key>>,
    closing: AtomicBool,
    agents: AtomicUsize,
    pub tests: TestLine,
    pub guard: RamGuard,
    /// Projects the owner opened to try them.
    apps: Mutex<HashMap<i64, open::App>>,
    /// AIs that reached their limit: until when, and what they said.
    full: Mutex<HashMap<String, (f64, String)>>,
    left: Mutex<HashMap<String, agents::Left>>,
    pub guard_every: Duration,
    pub github_every: Duration,
}

impl Engine {
    /// Opens the data folder. Work starts with `start`.
    pub fn open(data: &Path, ais: Vec<(String, Box<dyn Ai>)>, world: Box<dyn World>) -> Res<Engine> {
        let data = std::path::absolute(data)?;
        fs::create_dir_all(&data)?;
        let config_path = data.join("config.json");
        if !config_path.exists() {
            fs::write(&config_path, DEFAULT_CONFIG)?;
        }
        let db = Connection::open(data.join("fusion.db"))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(&format!("PRAGMA journal_mode=WAL;{SCHEMA}"))?;
        for (table, name, kind) in COLUMNS {
            let have: i64 =
                db.query_row("SELECT count(*) FROM pragma_table_info(?) WHERE name=?", [table, name], |r| r.get(0))?;
            if have == 0 {
                let old = data.join("fusion-before-app.db"); // data of the first version: keep a copy, once
                let used: i64 = db.query_row("SELECT count(*) FROM runs", [], |r| r.get(0))?;
                if used > 0 && !old.exists() {
                    db.execute("VACUUM INTO ?", [old.to_string_lossy()])?;
                }
                db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {kind}"))?;
            }
        }
        let engine = Engine {
            data,
            config_path,
            fixed: ais.into_iter().map(|(n, a)| (n, Arc::from(a))).collect(),
            ais: RwLock::default(),
            here: Mutex::default(),
            world,
            db: ReentrantMutex::new(db),
            config_lock: Mutex::default(),
            merge_lock: Mutex::default(),
            tree_lock: Mutex::default(),
            version: Mutex::new(0),
            changed: Condvar::new(),
            busy: Mutex::default(),
            closing: AtomicBool::new(false),
            agents: AtomicUsize::new(0),
            tests: TestLine::default(),
            guard: RamGuard::default(),
            apps: Mutex::default(),
            full: Mutex::default(),
            left: Mutex::default(),
            guard_every: Duration::from_secs(1),
            github_every: Duration::from_secs(10),
        };
        let config = engine.config()?;
        engine.team_up(&config);
        engine.sign(&config); // a damaged file is reported now, not in the middle of a run
        engine.q("UPDATE calls SET result='stopped' WHERE result='running'", [])?;
        engine.q("INSERT OR IGNORE INTO projects(path,added) SELECT project, min(created) FROM runs GROUP BY project", [])?;
        Ok(engine)
    }

    pub fn start(self: &Arc<Self>) {
        let (a, b, c, d) = (self.clone(), self.clone(), self.clone(), self.clone());
        std::thread::spawn(move || a.watch_memory());
        std::thread::spawn(move || b.schedule());
        std::thread::spawn(move || c.remove_old_apps());
        std::thread::spawn(move || d.look_here());
    }

    pub fn close(&self) {
        self.closing.store(true, SeqCst);
        self.touch();
        self.close_all_apps();
        let end = Instant::now() + Duration::from_secs(8);
        while !self.busy.lock().is_empty() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn is_closing(&self) -> bool {
        self.closing.load(SeqCst)
    }

    pub fn agents(&self) -> usize {
        self.agents.load(SeqCst)
    }

    // --- storage -------------------------------------------------------------------------
    pub fn config(&self) -> Res<Value> {
        let c: Value = serde_json::from_str(&fs::read_to_string(&self.config_path)?)
            .map_err(|e| Fail::msg(format!("The settings file {} is damaged: {e}", self.config_path.display())))?;
        let mut all: Value = serde_json::from_str(DEFAULT_CONFIG)?; // settings that are newer than the file
        merge_json(&mut all, c);
        Ok(all)
    }

    fn change_config(&self, change: impl FnOnce(&mut Value) -> Res<()>) -> Res<()> {
        let _one = self.config_lock.lock();
        let mut c = self.config()?;
        change(&mut c)?;
        let tmp = self.config_path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&c)?)?;
        fs::rename(tmp, &self.config_path)?;
        self.sign(&c);
        self.team_up(&c);
        self.touch();
        Ok(())
    }

    fn choice(&self, config: &Value, role: &str) -> Res<Choice> {
        let c = agent(config, role).ok_or_else(|| Fail::msg(format!("The settings have no AI for the role {role}.")))?;
        Ok(Choice { ai: text(&c["ai"]), model: text(&c["model"]), effort: text(&c["effort"]) })
    }

    fn ais(&self) -> Team {
        self.ais.read().clone()
    }

    fn ai(&self, name: &str) -> Res<Arc<dyn Ai>> {
        self.ais().into_iter().find(|a| a.0 == name).map(|a| a.1).ok_or_else(|| Fail::msg(format!("Unknown AI: {name}.")))
    }

    /// Who does a job. `role` is one of the team, or the id of an agent the owner added.
    pub fn set_role(&self, role: &str, ai: &str, model: &str, effort: &str) -> Res<()> {
        let known = self.ai(ai).is_ok_and(|a| a.models().iter().any(|m| m == model));
        if !known || !EFFORTS.contains(&effort) || agent(&self.config()?, role).is_none() {
            return Err(Fail::msg("Unknown role, AI, model or effort."));
        }
        let problem = self.ai(ai)?.problem();
        if !problem.is_empty() {
            return Err(Fail::msg(problem));
        }
        self.change_config(|c| {
            let helper = c["helpers"].as_array().and_then(|h| h.iter().position(|h| h["id"] == role));
            let place = match helper {
                Some(i) => &mut c["helpers"][i],
                None => &mut c["roles"][role],
            };
            merge_json(place, json!({"ai": ai, "model": model, "effort": effort}));
            Ok(())
        })
    }

    /// Any SQL; each row is a JSON object.
    pub fn q(&self, sql: &str, args: impl Params) -> Res<Vec<Value>> {
        let db = self.db.lock();
        let mut s = db.prepare_cached(sql)?;
        let names: Vec<String> = s.column_names().into_iter().map(|n| n.to_string()).collect();
        let mut rows = s.query(args)?;
        let mut all = vec![];
        while let Some(r) = rows.next()? {
            let mut o = Map::new();
            for (i, name) in names.iter().enumerate() {
                let v = match r.get_ref(i)? {
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(n) => json!(n),
                    ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                    _ => Value::Null,
                };
                o.insert(name.clone(), v);
            }
            all.push(Value::Object(o));
        }
        Ok(all)
    }

    /// Add a row and return its number.
    fn insert(&self, sql: &str, args: impl Params) -> Res<i64> {
        let db = self.db.lock();
        db.execute(sql, args)?;
        Ok(db.last_insert_rowid())
    }

    pub fn touch(&self) {
        *self.version.lock() += 1;
        self.changed.notify_all();
    }

    /// Returns when something changed since version `seen`, or after `limit`.
    pub fn wait_change(&self, seen: u64, limit: Duration) {
        let mut v = self.version.lock();
        self.changed.wait_while_for(&mut v, |v| *v == seen && !self.is_closing(), limit);
    }

    /// Call the owner, unless they turned that off.
    pub(crate) fn notify(&self, title: &str, text: &str) {
        if self.config().is_ok_and(|c| c["notifications"] != false) {
            self.world.notify(title, text);
        }
    }

    pub fn event(&self, run: i64, task: Option<&str>, kind: &str, text: &str) -> Res<()> {
        self.insert("INSERT INTO events(run,task,kind,text,ts) VALUES(?,?,?,?,?)", params![run, task, kind, text, now()])?;
        self.touch();
        Ok(())
    }

    pub fn run(&self, run: i64) -> Res<Run> {
        let row = self.q("SELECT * FROM runs WHERE id=?", [run])?.pop().ok_or_else(|| Fail::msg("No such run."))?;
        Ok(serde_json::from_value(row)?)
    }

    pub fn task(&self, run: i64, task: &str) -> Res<Task> {
        let row = self.q("SELECT * FROM tasks WHERE run=? AND id=?", params![run, task])?.pop();
        Ok(serde_json::from_value(row.ok_or_else(|| Fail::msg("No such task."))?)?)
    }

    pub fn tasks(&self, run: i64) -> Res<Vec<Task>> {
        let rows = self.q("SELECT * FROM tasks WHERE run=? ORDER BY pos", [run])?;
        Ok(rows.into_iter().map(serde_json::from_value).collect::<Result<_, _>>()?)
    }

    pub fn set_run(&self, run: i64, status: &str, note: &str) -> Res<()> {
        self.q("UPDATE runs SET status=?, note=? WHERE id=?", params![status, note, run])?;
        self.touch();
        Ok(())
    }

    /// Pause, remembering what to go back to.
    fn hold(&self, run: i64, note: &str) -> Res<()> {
        self.q("UPDATE runs SET prev=status, status='paused', note=? WHERE id=?", params![note, run])?;
        self.touch();
        Ok(())
    }

    /// Change columns of one task: `values` go in the order of `columns`.
    fn set_task(&self, run: i64, task: &str, columns: &str, values: &[&dyn rusqlite::ToSql]) -> Res<()> {
        let set: Vec<String> = columns.split(',').map(|c| format!("{c}=?")).collect();
        let mut all = values.to_vec();
        all.extend([&run as &dyn rusqlite::ToSql, &task]);
        self.q(&format!("UPDATE tasks SET {} WHERE run=? AND id=?", set.join(",")), &all[..])?;
        self.touch();
        Ok(())
    }

    /// Stops the current step when its run may not go on.
    pub fn check(&self, run: i64) -> Res<()> {
        if self.is_closing() || !["planning", "running"].contains(&self.run(run)?.status.as_str()) {
            return Err(Fail::Halt);
        }
        Ok(())
    }

    fn halted(&self, run: i64) -> bool {
        matches!(self.check(run), Err(Fail::Halt))
    }

    fn folder(&self, run: i64) -> Res<PathBuf> {
        let d = self.data.join("runs").join(run.to_string());
        fs::create_dir_all(&d)?;
        Ok(d)
    }

    fn tree(&self, run: i64, task: &str) -> PathBuf {
        self.data.join("worktrees").join(format!("r{run}-{task}"))
    }

    // --- what you can do -----------------------------------------------------------------
    /// Project code only ever runs in Docker.
    pub fn create(&self, new: &New) -> Res<i64> {
        let config = self.config()?;
        let New { project, request, test_cmd, setup_cmd, github, .. } = new;
        let image = if new.image.trim().is_empty() { text(&config["docker_image"]) } else { new.image.trim().to_string() };
        let mode = if new.plan_mode.is_empty() { text(&config["plan_mode"]) } else { new.plan_mode.clone() };
        let project = project.trim().trim_matches('"');
        let p = PathBuf::from(project);
        let refuse = |why: &str| if why.is_empty() { Ok(()) } else { Err(Fail::msg(why)) };
        if request.trim().is_empty() || test_cmd.trim().is_empty() {
            refuse("The request and the test command are required.")?;
        }
        if !["ask", "auto", "audit"].contains(&mode.as_str()) {
            refuse("Unknown way to accept the plan.")?;
        }
        if !p.is_absolute() || p.is_file() {
            refuse("Give the full path of the project folder.")?;
        }
        if !places::IMAGE.is_match(&image) {
            refuse("That is not a valid Docker image name.")?;
        }
        refuse(&self.world.docker_problem())?;
        if !p.exists() || fs::read_dir(&p)?.next().is_none() {
            // A new project: prepare it.
            fs::create_dir_all(&p)?;
            git(&p, &["init", "-q", "-b", "main"])?;
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            fs::write(p.join("README.md"), format!("# {name}\n"))?;
            git(&p, &["add", "README.md"])?;
            git(&p, &["commit", "-q", "-m", "Start"])?;
        }
        let (ok, top, _) = try_git(&p, &["rev-parse", "--show-toplevel"])?;
        if !ok || fs::canonicalize(top)? != fs::canonicalize(&p)? {
            refuse("That folder is not the top of a Git repository. Run git init there first.")?;
        }
        let base = git(&p, &["branch", "--show-current"])?;
        if base.is_empty() || !try_git(&p, &["rev-parse", "--verify", "HEAD"])?.0 {
            refuse("The project needs a branch with at least one commit.")?;
        }
        if *github {
            refuse(&self.world.github_problem(&p))?;
        }
        let full = std::path::absolute(&p)?.to_string_lossy().into_owned();
        self.remember_project(&full)?;
        let run = self.insert(
            "INSERT INTO runs(project,base,request,test_cmd,setup_cmd,status,created,image,github,plan_mode)
             VALUES(?,?,?,?,?,'planning',?,?,?,?)",
            params![full, base, request.trim(), test_cmd.trim(), setup_cmd.trim(), now(),
                image, *github as i64, mode],
        )?;
        self.event(run, None, "info", "Run created")?;
        Ok(run)
    }

    /// One button press. Refuses anything that does not fit the current state.
    pub fn act(self: &Arc<Self>, run: i64, action: &str, task: Option<&str>, note: &str) -> Res<()> {
        let _one = self.db.lock();
        let r = self.run(run)?;
        let t = task.map(|t| self.task(run, t)).transpose()?;
        let need = |ok: bool| if ok { Ok(()) } else { Err(Fail::msg("That is no longer possible: the state has changed.")) };
        let task_is = |s: &str| r.status == "running" && t.as_ref().is_some_and(|t| t.status == s);
        match action {
            "approve_plan" => {
                need(r.status == "plan_ready")?;
                self.set_run(run, "running", "")?;
                self.event(run, None, "you", "You approved the plan")
            }
            "replan" => {
                need(r.status == "plan_ready")?;
                self.q("UPDATE runs SET wish=? WHERE id=?", params![note, run])?;
                self.set_run(run, "planning", "")?;
                self.event(run, None, "you", &format!("You asked for a new plan: {note}"))
            }
            "pause" => {
                need(["planning", "running"].contains(&r.status.as_str()))?;
                self.hold(run, "Paused by you")?;
                self.event(run, None, "you", "You paused the run")
            }
            "resume" => {
                need(r.status == "paused")?;
                if self.guard.level() >= 2 {
                    return Err(Fail::msg("This PC is still almost out of memory. Close some programs first."));
                }
                self.set_run(run, &r.prev, "")?;
                self.event(run, None, "you", "You resumed the run")
            }
            "stop" => {
                need(!["done", "stopped"].contains(&r.status.as_str()))?;
                self.set_run(run, "stopped", "")?;
                self.event(run, None, "you", "You stopped the run. Unmerged work stays on its branches.")
            }
            "approve_merge" => {
                need(task_is("approval"))?;
                self.set_task(run, task.unwrap(), "status", &[&"merge"])?;
                self.event(run, task, "you", "You approved the merge")
            }
            "send_back" | "retry" => {
                let back = action == "send_back";
                need(task_is(if back { "approval" } else { "failed" }))?;
                let said = !note.trim().is_empty();
                if back && !said {
                    return Err(Fail::msg("Say what should change."));
                }
                let feedback = if said { format!("The owner of the project asks: {note}") } else { t.unwrap().feedback };
                self.set_task(run, task.unwrap(), "status,attempt,feedback", &[&"code", &0, &feedback])?;
                let text = if said { format!("You sent it back: {note}") } else { "You asked for another try".into() };
                self.event(run, task, "you", &text)
            }
            "fix_audit" => {
                need(r.status == "audit_ready")?;
                self.fix_audit(&r, note)
            }
            "open_app" => self.open_app(&r),
            "close_app" => {
                let me = self.clone();
                std::thread::spawn(move || me.close_app(run));
                Ok(())
            }
            "open_folder" => {
                need(Path::new(&r.project).is_dir())?;
                self.world.show(&r.project);
                Ok(())
            }
            _ => Err(Fail::msg("Unknown action.")),
        }
    }

    // --- scheduler -----------------------------------------------------------------------
    fn limits(&self) -> [f64; 3] {
        let g = self.config().map(|c| c["ram_guard"].clone()).unwrap_or_default();
        [("hold_tests_gb", 2.0), ("stop_tests_gb", 1.0), ("emergency_gb", 0.5)].map(|(k, d)| g[k].as_f64().unwrap_or(d))
    }

    fn watch_memory(&self) {
        while !self.is_closing() {
            if self.agents() == 0 && self.tests.is_empty() && self.guard.level() == 0 {
                let seen = *self.version.lock(); // nothing to protect: sleep until something happens
                if self.agents() == 0 && self.tests.is_empty() {
                    self.wait_change(seen, Duration::from_secs(60));
                }
                continue;
            }
            let free = self.world.memory().0;
            if self.guard.reading(free, self.limits()) {
                if self.guard.level() == 3 {
                    let _ = self.emergency(free);
                }
                self.touch();
            }
            std::thread::sleep(self.guard_every);
        }
    }

    fn emergency(&self, free: f64) -> Res<()> {
        let _one = self.db.lock();
        for r in self.q("SELECT id FROM runs WHERE status IN ('planning','running')", [])? {
            let run = r["id"].as_i64().unwrap_or(0);
            self.hold(run, &format!(
                "Emergency stop: only {free:.1} GB of memory was free. Finished steps are saved. Close some programs, then continue."
            ))?;
            self.event(run, None, "bad", "Emergency stop: this PC ran out of memory")?;
            self.notify("Fusion stopped to protect your PC", "Memory ran out. Your work is saved.");
        }
        Ok(())
    }

    fn schedule(self: &Arc<Self>) {
        while !self.is_closing() {
            let seen = *self.version.lock();
            if self.pass().is_err() {
                std::thread::sleep(Duration::from_secs(1)); // the data could not be read: try again
                continue;
            }
            self.wait_change(seen, Duration::MAX); // no polling: an idle engine uses no CPU
        }
    }

    /// Start everything that can start now.
    fn pass(self: &Arc<Self>) -> Res<()> {
        for r in self.q("SELECT id FROM runs WHERE status IN ('planning','running')", [])? {
            let run = r["id"].as_i64().unwrap_or(0);
            let _one = self.db.lock(); // a button pressed now waits for the end of this look
            let status = self.run(run)?.status;
            if status == "planning" {
                self.begin((run, None));
                continue;
            }
            if status != "running" {
                continue;
            }
            let mut tasks = self.tasks(run)?;
            if !tasks.is_empty() && tasks.iter().all(|t| t.status == "done") {
                self.begin((run, Some(FINISH.into())));
                continue;
            }
            for i in 0..tasks.len() {
                if tasks[i].status == "todo" {
                    let list = |s: &str| serde_json::from_str::<Value>(s).map(|v| strings(&v)).unwrap_or_default();
                    let deps = list(&tasks[i].deps);
                    let mine: HashSet<String> = list(&tasks[i].files).into_iter().collect();
                    let ready = deps.iter().all(|d| tasks.iter().any(|t| t.id == *d && t.status == "done"));
                    let shared = tasks.iter().any(|o| {
                        !["todo", "done"].contains(&o.status.as_str()) && list(&o.files).iter().any(|f| mine.contains(f))
                    });
                    if !ready || shared {
                        continue;
                    }
                    tasks[i].status = "setup".into();
                    self.set_task(run, &tasks[i].id, "status", &[&"setup"])?;
                }
                if STEPS.contains(&tasks[i].status.as_str()) {
                    self.begin((run, Some(tasks[i].id.clone())));
                }
            }
        }
        Ok(())
    }

    fn begin(self: &Arc<Self>, key: Key) {
        if self.is_closing() || !self.busy.lock().insert(key.clone()) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let work = std::panic::AssertUnwindSafe(|| match &key.1 {
                None => me.plan(key.0),
                Some(task) if task == FINISH => me.finish(key.0),
                Some(task) => me.work(key.0, task),
            });
            let result = std::panic::catch_unwind(work)
                .unwrap_or_else(|_| Err(Fail::msg("Fusion made a mistake in this step. Continue to try again.")));
            if let Err(Fail::Problem(why)) = result {
                // Never lose work or burn quota on an unknown problem: hold and say why.
                let _one = me.db.lock();
                if !me.halted(key.0) {
                    let why = agents::head(&why, 500);
                    let _ = me.hold(key.0, &why);
                    let _ = me.event(key.0, key.1.as_deref().filter(|t| *t != FINISH), "bad", &format!("Paused: {why}"));
                    me.notify("Fusion is paused", &why);
                }
            }
            me.busy.lock().remove(&key);
            me.touch();
        });
    }

    // --- for the screen --------------------------------------------------------------------
    pub fn diff(&self, run: i64, task: &str, limit: usize) -> Res<String> {
        let (r, t) = (self.run(run)?, self.task(run, task)?);
        let (project, branch) = (Path::new(&r.project), format!("fusion/r{run}-{}", t.id));
        if !try_git(project, &["rev-parse", "--verify", "-q", &branch])?.0 {
            return Ok("No open change for this task.".into());
        }
        let d = git(project, &["diff", "--no-ext-diff", "--no-textconv", &format!("{}...{branch}", r.base)])?;
        Ok(match d.char_indices().nth(limit) {
            Some((i, _)) => format!("{}\n(cut: the change is longer)", &d[..i]),
            None => d,
        })
    }

    pub fn state(&self, run: Option<i64>) -> Res<Value> {
        let version = *self.version.lock();
        let runs = self.q("SELECT id,request,status FROM runs ORDER BY id DESC LIMIT 30", [])?;
        let run = run.or(runs.first().and_then(|r| r["id"].as_i64()));
        let (free, total) = self.world.memory();
        let config = self.config()?;
        let round = |x: f64| (x * 10.0).round() / 10.0;
        let has = |tool: &str| winproc::which(tool).is_some();
        let ais = self.ais();
        let models: Map<String, Value> = ais.iter().map(|(n, a)| (n.clone(), json!(a.models()))).collect();
        let missing: Map<String, Value> =
            ais.iter().map(|(n, a)| (n.clone(), json!(a.problem()))).filter(|(_, p)| p != "").collect();
        let mut s = json!({
            "version": version, "runs": runs, "free": round(free), "total": round(total), "agents": self.agents(),
            "line": self.tests.json(), "image": config["docker_image"], "home": self.home(&config),
            "tools": {"docker": has("docker"), "github": has("gh")}, "ram_level": self.guard.level(),
            "roles": config["roles"], "ais": models, "efforts": EFFORTS, "connections": self.connections_json(&config), "missing": missing,
            "helpers": config["helpers"], "projects": self.projects_json()?, "ideas": self.q("SELECT * FROM ideas ORDER BY id DESC", [])?,
            "limits": self.usage_json(&config)?, "settings": {},
        });
        for k in ["welcomed", "home", "plan_mode", "notifications", "switch_when_full", "limits", "max_calls_per_run", "test_memory_gb", "git_name", "git_email"] {
            s["settings"][k] = config[k].clone();
        }
        let Some(run) = run else { return Ok(s) };
        s["run"] = self.q("SELECT * FROM runs WHERE id=?", [run])?.pop().ok_or_else(|| Fail::msg("No such run."))?;
        for k in ["plan_audit", "audit"] {
            s["run"][k] = serde_json::from_str(s["run"][k].as_str().unwrap_or("")).unwrap_or_default();
        }
        s["working"] = self.q("SELECT role,ai,task FROM calls WHERE run=? AND result='running'", [run])?.into();
        s["tokens"] = self.tokens_of_run(run)?.into();
        let mut tasks = self.q("SELECT * FROM tasks WHERE run=? ORDER BY pos", [run])?;
        for t in &mut tasks {
            for k in ["files", "deps", "review", "scores"] {
                t[k] = serde_json::from_str(t[k].as_str().unwrap_or("null"))?;
            }
        }
        s["tasks"] = tasks.into();
        s["events"] = self.q("SELECT * FROM events WHERE run=? ORDER BY id DESC LIMIT 40", [run])?.into();
        s["usage"] = self
            .q("SELECT role, count(*) calls, sum(tokens_in) tin, sum(tokens_out) tout, round(sum(seconds)) secs,
                max(peak_mb) peak FROM calls WHERE run=? GROUP BY role", [run])?
            .into();
        s["app"] = self.app_json(run);
        Ok(s)
    }
}
