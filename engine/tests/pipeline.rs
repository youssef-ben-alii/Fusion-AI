//! The whole pipeline with a simulated AI and a simulated Docker: quick, free, and the same each time.
//! Needs Python and Git on this PC (the app itself does not need Python).
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fusion_engine::agents::{Ai, Answer, Ask};
use fusion_engine::connect::{self, Connection};
use fusion_engine::places::{self, World};
use fusion_engine::{winproc, Engine, Fail, New, Res};
use parking_lot::Mutex;
use rusqlite::params;
use serde_json::{json, Map, Value};

const GOOD: &str = "def add(a, b):\n    return a + b\n";
const BAD: &str = "def add(a, b):\n    return a - b\n";
/// Stands in for Docker, which these tests do not need: runs the command in the copied folder.
const BOX: &str = "import os,subprocess,sys; print(sorted(os.listdir('.')),flush=True); c=subprocess.run(sys.argv[1],shell=True).returncode;\
open('leftover','w'); print(); print('fusion-peak-bytes 104857600'); sys.exit(c)";

fn python() -> String {
    winproc::which("python").expect("these tests need Python").to_string_lossy().into_owned()
}

fn dev() -> Value {
    json!({"summary": "done", "test_problem": "", "importance": 50})
}
fn tst() -> Value {
    json!({"summary": "tests", "importance": 50})
}
fn yes() -> Value {
    json!({"approved": true, "summary": "good", "fixes": [], "risks": ["none"], "importance": 50})
}
fn test_of(m: &str) -> String {
    format!("import unittest\nfrom {m} import add\nclass T(unittest.TestCase):\n    def test_add(self):\n        self.assertEqual(add(2, 3), 5)\n")
}
fn task(id: &str, deps: &[&str]) -> Value {
    json!({"id": id, "title": format!("title {id}"), "goal": "add numbers", "files": [format!("{id}.py")],
        "depends_on": deps, "done_when": "2+3=5", "importance": 50})
}
fn writes(file: &str, text: &str, answer: Value) -> Value {
    json!({"write": {file: text}, "answer": answer})
}

struct Shared {
    free: Mutex<f64>,
    docker: Mutex<String>,
    runs: Mutex<Vec<(String, bool)>>,
    calls: Mutex<Vec<String>>,
    notes: Mutex<Vec<String>>,
    shown: Mutex<Vec<String>>,
    github: Mutex<Vec<&'static str>>,
    alive: Mutex<bool>,
    local: Mutex<Vec<Connection>>,
}

struct FakeWorld(Arc<Shared>);
impl World for FakeWorld {
    fn memory(&self) -> (f64, f64) {
        (*self.0.free.lock(), 16.0)
    }
    fn docker_problem(&self) -> String {
        self.0.docker.lock().clone()
    }
    fn github_problem(&self, _: &Path) -> String {
        String::new()
    }
    fn call(&self, cmd: &[&str], cwd: Option<&Path>, seconds: u64) -> (i32, String) {
        match cmd {
            ["docker", rest @ ..] => {
                self.0.calls.lock().push(rest.join(" "));
                let said = match rest[0] {
                    "port" => "127.0.0.1:5555",
                    "inspect" => return (0, self.0.alive.lock().to_string()),
                    "logs" => "no module named shop",
                    _ => "",
                };
                (0, said.into())
            }
            ["gh", "--version"] => (0, "gh version 2".into()),
            ["gh", "api", ..] => (0, "octo".into()),
            ["gh", "repo", "list", ..] => (0, json!([{"nameWithOwner": "octo/shop", "visibility": "PUBLIC", "isEmpty": false}]).to_string()),
            ["gh", "repo", ..] => {
                self.0.calls.lock().push(cmd.join(" "));
                (0, format!("https://github.com/octo/{}", cmd[3]))
            }
            // GitHub is a folder here: octo/shop becomes shop.git
            ["git", .., "push", url, target] => {
                self.0.calls.lock().push(format!("push {url} {target}"));
                let there = cwd.unwrap().parent().unwrap().join(url.rsplit('/').next().unwrap());
                places::call(&["git", "push", &there.to_string_lossy(), target], cwd, seconds)
            }
            ["gh", _, "view", ..] => (0, "it breaks on Linux".into()),
            ["gh", ..] => {
                let c = self.0.github.lock().remove(0);
                (0, json!([{"databaseId": 1, "status": "completed", "conclusion": c}]).to_string())
            }
            _ => places::call(cmd, cwd, seconds),
        }
    }
    fn docker_command(&self, _: &str, _: &Path, image: &str, cmd: &str, _: f64, network: bool) -> Res<Vec<String>> {
        self.0.runs.lock().push((image.into(), network));
        Ok([&python(), "-B", "-c", BOX, cmd].map(String::from).to_vec())
    }
    fn local_ais(&self) -> Vec<Connection> {
        self.0.local.lock().clone()
    }
    fn notify(&self, title: &str, _: &str) {
        self.0.notes.lock().push(title.into());
    }
    fn show(&self, target: &str) {
        self.0.shown.lock().push(target.into());
    }
    fn picture(&self, url: &str, width: u32, _: u32, out: &Path) -> Res<()> {
        self.0.shown.lock().push(format!("{width} {url}"));
        Ok(fs::write(out, "png")?)
    }
    fn console(&self, cmd: &[&str]) -> Res<()> {
        self.0.calls.lock().push(cmd.join(" "));
        Ok(())
    }
    fn answers(&self, port: u16) -> bool {
        port == 5555 && *self.0.alive.lock()
    }
}

struct Fake(PathBuf);
impl Ai for Fake {
    fn models(&self) -> Vec<String> {
        vec!["m".into()]
    }
    fn problem(&self) -> String {
        String::new()
    }
    fn prompt(&self, _: &str, text: &str) -> String {
        text.into()
    }
    fn command(&self, a: &Ask) -> Res<Vec<String>> {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fake_agent.py");
        Ok(vec![python(), script.to_string_lossy().into(), self.0.to_string_lossy().into(),
            a.base.rsplit('-').next().unwrap().into()])
    }
    fn parse(&self, text: &str) -> Res<Answer> {
        let value = text.trim().lines().last().and_then(|l| serde_json::from_str(l).ok());
        value.map(|value| Answer { value, tokens_in: 10, tokens_out: 5 }).ok_or_else(|| Fail::msg(text.trim()))
    }
}

struct Missing;
impl Ai for Missing {
    fn models(&self) -> Vec<String> {
        vec!["default".into()]
    }
    fn problem(&self) -> String {
        "Codex is not installed.".into()
    }
    fn prompt(&self, _: &str, _: &str) -> String {
        unreachable!()
    }
    fn command(&self, _: &Ask) -> Res<Vec<String>> {
        unreachable!()
    }
    fn parse(&self, _: &str) -> Res<Answer> {
        unreachable!()
    }
}

struct Lab {
    folder: PathBuf,
    project: PathBuf,
    world: Arc<Shared>,
    engine: Arc<Engine>,
    _temp: tempfile::TempDir,
}

fn engine(folder: &Path, world: &Arc<Shared>) -> Arc<Engine> {
    let ais: Vec<(String, Box<dyn Ai>)> =
        vec![("fake".into(), Box::new(Fake(folder.into()))), ("codex".into(), Box::new(Missing)),
            ("backup".into(), Box::new(Fake(folder.into()))), ("third".into(), Box::new(Fake(folder.into())))];
    let mut e = Engine::open(&folder.join("data"), ais, Box::new(FakeWorld(world.clone()))).unwrap();
    e.guard_every = Duration::from_millis(50);
    e.github_every = Duration::from_millis(100);
    let e = Arc::new(e);
    e.start();
    e
}

impl Lab {
    fn new(tasks: &[Value], roles: Value) -> Lab {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().to_path_buf();
        let project = folder.join("project");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(folder.join("data")).unwrap();
        let mut c: Value = serde_json::from_str(fusion_engine::DEFAULT_CONFIG).unwrap();
        for role in c["roles"].as_object_mut().unwrap().values_mut() {
            let extra = role["on"].is_boolean(); // the Designer and the Auditor join in their own tests
            *role = json!({"ai": "fake", "model": "m", "effort": "low", "on": !extra});
        }
        fs::write(folder.join("data/config.json"), c.to_string()).unwrap();
        let world = Arc::new(Shared {
            free: Mutex::new(8.0),
            docker: Mutex::default(),
            runs: Mutex::default(),
            calls: Mutex::default(),
            notes: Mutex::default(),
            shown: Mutex::default(),
            github: Mutex::default(),
            alive: Mutex::new(true),
            local: Mutex::default(),
        });
        let lab = Lab { engine: engine(&folder, &world), folder, project, world, _temp: temp };
        lab.git(&["init", "-q", "-b", "main"]);
        fs::write(lab.project.join("README.md"), "hello\n").unwrap();
        lab.git(&["add", "."]);
        lab.git(&["commit", "-q", "-m", "start"]);
        let mut s = Map::new();
        s.insert("orchestrator".into(), json!([{"answer": {"tasks": tasks}}]));
        s.insert("reviewer".into(), json!([{"answer": yes()}]));
        for t in tasks {
            let i = t["id"].as_str().unwrap();
            s.insert(format!("developer:title {i}"), json!([writes(&format!("{i}.py"), GOOD, dev())]));
            s.insert(format!("tester:title {i}"), json!([writes(&format!("test_{i}.py"), &test_of(i), tst())]));
        }
        for (k, v) in roles.as_object().unwrap() {
            s.insert(k.clone(), v.clone());
        }
        fs::write(lab.folder.join("script.json"), Value::Object(s).to_string()).unwrap();
        lab
    }

    fn one(roles: Value) -> Lab {
        Lab::new(&[task("a", &[])], roles)
    }

    fn reopen(&mut self) {
        self.engine.close();
        self.engine = engine(&self.folder, &self.world);
    }

    fn git(&self, args: &[&str]) -> String {
        let r = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@localhost"]).args(args)
            .current_dir(&self.project).output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        String::from_utf8_lossy(&r.stdout).into_owned()
    }

    fn create(&self, cmd: &str, github: bool) -> i64 {
        self.engine.create(&New { github, ..self.new_run(&self.project, cmd) }).unwrap()
    }

    fn new_run(&self, project: &Path, cmd: &str) -> New {
        New { project: project.to_string_lossy().into(), request: "build it".into(), test_cmd: cmd.into(), ..New::default() }
    }

    fn manage(&self, what: &str, d: Value) -> Value {
        self.engine.manage(what, &d).unwrap()
    }

    fn state(&self, run: i64) -> Value {
        self.engine.state(Some(run)).unwrap()
    }

    fn start(&self) -> i64 {
        self.create(&format!("\"{}\" -m unittest discover", python()), false)
    }

    fn begin(&self) -> i64 {
        let run = self.start();
        self.until(run, "plan_ready");
        self.act(run, "approve_plan", None);
        run
    }

    fn act(&self, run: i64, action: &str, task: Option<&str>) {
        self.engine.act(run, action, task, "").unwrap();
    }

    fn wait(&self, what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn events(&self, run: i64) -> Vec<String> {
        let s = self.engine.state(Some(run)).unwrap();
        s["events"].as_array().unwrap().iter().map(|e| e["text"].as_str().unwrap().to_string()).collect()
    }

    fn until(&self, run: i64, want: &str) {
        self.reach(run, want, || self.engine.run(run).unwrap().status);
    }

    fn until_task(&self, run: i64, task: &str, want: &str) {
        self.reach(run, want, || self.engine.task(run, task).unwrap().status);
    }

    /// For a task that does not exist yet.
    fn until_task_there(&self, run: i64, task: &str, want: &str) {
        self.reach(run, want, || self.engine.task(run, task).map(|t| t.status).unwrap_or_default());
    }

    fn reach(&self, run: i64, want: &str, get: impl Fn() -> String) {
        let end = Instant::now() + Duration::from_secs(60);
        while get() != want {
            assert!(Instant::now() < end, "wanted {want}, got {}: {:?}", get(), self.events(run));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn count(&self, key: &str) -> usize {
        fs::read_to_string(self.folder.join(format!("{key}.count"))).ok().and_then(|t| t.parse().ok()).unwrap_or(0)
    }

    fn prompt(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(format!("{name}.prompt"))).unwrap()
    }

    fn slow_test(&self, seconds: f32) -> i64 {
        let (script, log) = (self.folder.join("slow.py"), self.folder.join("log"));
        fs::write(&script, format!(
            "import time\nwith open(r'{}', 'a') as f: f.write('x')\ntime.sleep({seconds})\n", log.display())).unwrap();
        let run = self.create(&format!("\"{}\" \"{}\"", python(), script.display()), false);
        self.until(run, "plan_ready");
        run
    }

    fn started(&self) -> usize {
        fs::read_to_string(self.folder.join("log")).map_or(0, |t| t.len())
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.engine.close();
    }
}

fn problem<T>(r: Res<T>) -> String {
    match r {
        Err(e) => e.to_string(),
        Ok(_) => panic!("this should have been refused"),
    }
}

#[test]
fn failed_test_goes_back_then_merges_only_after_approval() {
    let l = Lab::one(json!({
        "developer:title a": [{"write": {"a.py": BAD, "test_cheat.py": "x"}, "answer": dev()}, writes("a.py", GOOD, dev())],
        "tester:title a": [{"write": {"test_a.py": test_of("a"), "a.py": GOOD}, "answer": tst()}]}));
    let run = l.begin();
    l.until_task(run, "a", "approval");
    assert_eq!(l.engine.task(run, "a").unwrap().attempt, 2);
    assert!(l.prompt("developer_title_a.1").contains("The tests failed"));
    assert!(!l.project.join("a.py").exists());
    l.act(run, "approve_merge", Some("a"));
    l.until(run, "done");
    assert_eq!(fs::read_to_string(l.project.join("a.py")).unwrap().replace("\r\n", "\n"), GOOD);
    assert!(l.project.join("test_a.py").exists());
    assert!(!l.project.join("test_cheat.py").exists());
    l.wait("the cleanup, just after the merge", || !l.git(&["branch"]).contains("fusion/"));
    assert_eq!(l.git(&["worktree", "list"]).trim().lines().count(), 1);
    let notes = l.world.notes.lock().clone();
    assert_eq!(notes, ["Your plan is ready", "A part is ready for you", "Your project is finished"]);
}

#[test]
fn reviewer_refusal_and_attempt_limit_then_retry() {
    let no = json!({"approved": true, "summary": "no", "fixes": ["handle text"], "risks": [], "importance": 50});
    let tries: Vec<Value> = (0..5).map(|i| writes("a.py", &format!("{GOOD}# {i}\n"), dev())).collect();
    let l = Lab::one(json!({"reviewer": [{"answer": no}, {"answer": no}, {"answer": no}, {"answer": yes()}], "developer:title a": tries}));
    let run = l.begin();
    l.until_task(run, "a", "failed");
    assert_eq!(l.count("developer_title_a"), 3);
    l.engine.act(run, "retry", Some("a"), "accept only numbers").unwrap();
    l.until_task(run, "a", "approval");
    assert!(l.prompt("developer_title_a.3").contains("accept only numbers"));
}

#[test]
fn two_tasks_are_combined_and_retested() {
    let l = Lab::new(&[task("a", &[]), task("b", &[]), task("c", &["a"])], json!({}));
    let run = l.begin();
    l.until_task(run, "a", "approval");
    l.until_task(run, "b", "approval");
    assert_eq!(l.engine.task(run, "c").unwrap().status, "todo"); // nothing starts before the owner approved what it needs
    l.act(run, "approve_merge", Some("a"));
    l.until_task(run, "a", "done");
    l.act(run, "approve_merge", Some("b"));
    l.until_task(run, "b", "done");
    l.until_task(run, "c", "approval");
    l.act(run, "approve_merge", Some("c"));
    l.until(run, "done");
    assert!(["a", "b", "c"].iter().all(|x| l.project.join(format!("{x}.py")).exists()));
}

#[test]
fn conflict_restarts_from_latest_code() {
    let l = Lab::one(json!({}));
    let run = l.begin();
    l.until_task(run, "a", "approval");
    fs::write(l.project.join("a.py"), "other = 1\n").unwrap();
    l.git(&["add", "."]);
    l.git(&["commit", "-q", "-m", "mine"]);
    l.act(run, "approve_merge", Some("a"));
    l.wait("a second try", || l.count("developer_title_a") == 2);
    l.until_task(run, "a", "approval");
    assert_eq!(fs::read_to_string(l.project.join("a.py")).unwrap().trim(), "other = 1");
}

#[test]
fn uncommitted_work_is_never_touched() {
    let l = Lab::one(json!({}));
    let run = l.begin();
    l.until_task(run, "a", "approval");
    fs::write(l.project.join("README.md"), "my edit\n").unwrap();
    l.act(run, "approve_merge", Some("a"));
    l.wait("the refusal", || l.events(run)[0].contains("not committed"));
    l.until_task(run, "a", "approval");
    assert_eq!(fs::read_to_string(l.project.join("README.md")).unwrap(), "my edit\n");
}

#[test]
fn agent_error_pauses_and_resume_continues() {
    let l = Lab::one(json!({"developer:title a": [{"crash": "the model is confused"}, writes("a.py", GOOD, dev())]}));
    let run = l.begin();
    l.until(run, "paused");
    assert!(l.engine.run(run).unwrap().note.contains("confused"));
    assert_eq!(l.count("developer_title_a"), 1);
    l.act(run, "resume", None);
    l.until_task(run, "a", "approval");
}

#[test]
fn an_ai_that_is_not_installed_cannot_be_chosen() {
    let l = Lab::one(json!({}));
    assert!(problem(l.engine.set_role("tester", "codex", "default", "low")).contains("not installed"));
    assert_eq!(l.engine.state(None).unwrap()["missing"], json!({"codex": "Codex is not installed."}));
    for (role, ai, model, effort) in [("boss", "fake", "m", "low"), ("tester", "fake", "x", "low"), ("tester", "fake", "m", "x")] {
        assert!(problem(l.engine.set_role(role, ai, model, effort)).contains("Unknown"));
    }
    assert_eq!(l.engine.config().unwrap()["roles"].as_object().unwrap().len(), 6);
    l.engine.set_role("tester", "fake", "m", "high").unwrap();
    assert_eq!(l.engine.config().unwrap()["roles"]["tester"]["effort"], "high");
}

#[test]
fn restart_resumes() {
    let mut l = Lab::one(json!({"developer:title a": [{"sleep": 30, "answer": dev()}, writes("a.py", GOOD, dev())]}));
    let run = l.begin();
    l.wait("the developer", || l.count("developer_title_a") == 1);
    l.reopen();
    l.until_task(run, "a", "approval");
}

#[test]
fn pausing_a_replan_never_skips_your_approval() {
    let plan = json!({"tasks": [task("a", &[])]});
    let l = Lab::one(json!({"orchestrator": [{"answer": plan}, {"sleep": 2, "answer": plan}]}));
    let run = l.start();
    l.until(run, "plan_ready");
    l.engine.act(run, "replan", None, "smaller").unwrap();
    l.act(run, "pause", None);
    l.act(run, "resume", None);
    l.until(run, "plan_ready");
    assert_eq!(l.count("developer_title_a"), 0);
    assert!(l.prompt(&format!("orchestrator.{}", l.count("orchestrator") - 1)).contains("smaller"));
}

#[test]
fn stop_kills_the_agent() {
    let l = Lab::one(json!({"developer:title a": [{"sleep": 60, "answer": dev()}]}));
    let run = l.begin();
    l.wait("the developer", || l.count("developer_title_a") == 1);
    l.act(run, "stop", None);
    let start = Instant::now();
    l.wait("the end of the agent", || l.engine.agents() == 0);
    assert!(start.elapsed() < Duration::from_secs(5));
    problem(l.engine.act(run, "resume", None, ""));
}

#[test]
fn agents_run_together_but_tests_take_turns() {
    let ids = ["a", "b", "c", "d"];
    let slow: Map<String, Value> = ids.iter().map(|i| (format!("developer:title {i}"),
        json!([{"together": 4, "sleep": 0.5, "write": {format!("{i}.py"): GOOD}, "answer": dev()}]))).collect();
    let l = Lab::new(&ids.map(|i| task(i, &[])), Value::Object(slow));
    let (log, script) = (l.folder.join("log.txt"), l.folder.join("cmd.py"));
    fs::write(&script, format!("import time, pathlib\nme = pathlib.Path.cwd().name[-1]\ndef say(x):\n    with open(r'{}', 'a') as f: f.write(x + me + ' ')\n\
        say('+')\ntime.sleep(0.8)\nsay('-')\n", log.display())).unwrap();
    let run = l.create(&format!("\"{}\" \"{}\"", python(), script.display()), false);
    l.until(run, "plan_ready");
    l.act(run, "approve_plan", None);
    let most = AtomicUsize::new(0);
    l.wait("all four", || {
        most.fetch_max(l.engine.agents(), SeqCst);
        l.engine.tasks(run).unwrap().iter().all(|t| t.status == "approval")
    });
    assert_eq!(most.load(SeqCst), 4);
    let log = fs::read_to_string(log).unwrap();
    let said: Vec<&str> = log.split_whitespace().collect();
    assert_eq!(said.len(), 8);
    for pair in said.chunks(2) {
        assert_eq!((&pair[0][..1], &pair[1][..1], &pair[0][1..]), ("+", "-", &pair[1][1..]), "{log}"); // never two at once
    }
    assert!(l.engine.tests.is_empty());
}

#[test]
fn highest_score_goes_first_even_if_it_came_last() {
    let l = Lab::one(json!({}));
    let (one, two) = (l.start(), l.start());
    for r in [one, two] {
        l.until(r, "plan_ready");
        l.engine.q("UPDATE runs SET status='paused' WHERE id=?", [r]).unwrap(); // no real work in the way
    }
    // The line only looks at the status, so the runs are marked as running without waking the scheduler.
    l.engine.q("DELETE FROM tasks", []).unwrap();
    l.engine.q("UPDATE runs SET status='running'", []).unwrap();
    let got = Arc::new(Mutex::new(Vec::<(String, Option<u64>)>::new()));
    let at = fusion_engine::now();
    let first = l.engine.tests.enter(&l.engine, one, "first", 1, at).unwrap();
    let jobs: Vec<_> = [(one, "low", 20), (two, "stopped", 99), (one, "high", 90), (one, "equal", 20)].into_iter().enumerate()
        .map(|(i, (run, name, score))| {
            let (e, got) = (l.engine.clone(), got.clone());
            let j = std::thread::spawn(move || {
                let place = e.tests.enter(&e, run, name, score, at + i as f64 / 100.0).ok();
                got.lock().push((name.to_string(), place));
            });
            l.wait("the line", || l.engine.tests.waiting().len() == i + 2);
            j
        }).collect();
    let order: Vec<String> = l.engine.tests.waiting().into_iter().map(|e| e.task).collect();
    assert_eq!(order, ["first", "stopped", "high", "low", "equal"]);
    l.act(two, "stop", None);
    l.wait("the stopped one leaving", || got.lock().len() == 1);
    assert_eq!(*got.lock(), [("stopped".to_string(), None)]);
    l.engine.tests.leave(&l.engine, first);
    for (n, name) in ["high", "low", "equal"].iter().enumerate() {
        l.wait(name, || got.lock().len() == n + 2);
        let (who, place) = got.lock().last().unwrap().clone();
        assert_eq!(who, *name);
        l.engine.tests.leave(&l.engine, place.unwrap());
    }
    jobs.into_iter().for_each(|j| j.join().unwrap());
}

#[test]
fn a_tester_who_writes_nothing_is_asked_once_more() {
    let l = Lab::one(json!({"tester:title a": [{"answer": tst()}, writes("test_a.py", &test_of("a"), tst())]}));
    let run = l.begin();
    l.until_task(run, "a", "approval");
    assert_eq!(l.engine.task(run, "a").unwrap().attempt, 1);
    assert_eq!(l.count("tester_title_a"), 2);
    assert!(l.prompt("tester_title_a.1").contains("without writing any test"));
}

#[test]
fn low_memory_holds_tests_but_not_agents() {
    let l = Lab::one(json!({}));
    let run = l.slow_test(0.0);
    *l.world.free.lock() = 1.5;
    l.act(run, "approve_plan", None);
    l.until_task(run, "a", "test");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(l.started(), 0);
    assert_eq!(l.engine.state(Some(run)).unwrap()["ram_level"], 1);
    *l.world.free.lock() = 8.0;
    l.until_task(run, "a", "approval");
}

#[test]
fn very_low_memory_stops_the_test_and_puts_it_back() {
    let l = Lab::one(json!({}));
    let run = l.slow_test(3.0);
    l.act(run, "approve_plan", None);
    l.wait("the test", || l.started() == 1);
    *l.world.free.lock() = 0.8;
    l.wait("the test to stop", || l.engine.guard.level() == 2 && !l.engine.tests.waiting().iter().any(|e| e.now));
    assert_eq!(l.engine.run(run).unwrap().status, "running");
    *l.world.free.lock() = 8.0;
    l.until_task(run, "a", "approval");
    assert_eq!(l.started(), 2);
}

#[test]
fn emergency_stops_everything_and_work_continues_later() {
    let l = Lab::one(json!({"developer:title a": [{"sleep": 60, "answer": dev()}, writes("a.py", GOOD, dev())]}));
    let run = l.begin();
    l.wait("the developer", || l.count("developer_title_a") == 1);
    *l.world.free.lock() = 0.3;
    l.until(run, "paused");
    l.wait("the end of the agent", || l.engine.agents() == 0);
    assert!(problem(l.engine.act(run, "resume", None, "")).contains("almost out of memory"));
    *l.world.free.lock() = 8.0;
    l.wait("the all-clear", || l.engine.guard.level() == 0);
    l.act(run, "resume", None);
    l.until_task(run, "a", "approval");
}

#[test]
fn every_ai_scores_and_the_average_counts() {
    let says = |n: i64, mut base: Value| {
        base["importance"] = json!(n);
        base
    };
    let mut t = task("a", &[]);
    t["importance"] = json!(90);
    let l = Lab::new(&[t], json!({"tester:title a": [writes("test_a.py", &test_of("a"), says(60, tst()))],
        "developer:title a": [writes("a.py", GOOD, says(500, dev()))]}));
    *l.world.free.lock() = 1.5; // holds the test, so that its place in line can be seen
    let run = l.begin();
    l.wait("the line", || !l.engine.tests.is_empty());
    assert_eq!(l.engine.tests.waiting()[0].score, 83); // 90, 100 (capped) and 60
    *l.world.free.lock() = 8.0;
    l.until_task(run, "a", "approval");
    assert_eq!(l.engine.state(Some(run)).unwrap()["tasks"][0]["scores"]["reviewer"], 50);
}

#[test]
fn docker_gets_only_a_copy_of_the_code_and_each_agent_its_own_temp_folder() {
    let l = Lab::one(json!({}));
    let run = l.begin();
    l.until_task(run, "a", "approval");
    let out = fs::read_to_string(l.folder.join(format!("data/runs/{run}/a-tests.txt"))).unwrap();
    assert!(out.contains("['README.md', 'a.py', 'test_a.py']"), "{out}");
    assert!(!out.contains("fusion-peak"));
    let s = l.engine.state(Some(run)).unwrap();
    let tests = s["usage"].as_array().unwrap().iter().find(|u| u["role"] == "command").unwrap();
    assert_eq!(tests["peak"], 100);
    assert_eq!(fs::read_dir(l.folder.join("data/boxes")).unwrap().count(), 0);
    assert_eq!(l.engine.run(run).unwrap().image, "python:3.12-slim"); // none was given
    assert_eq!(*l.world.runs.lock(), [("python:3.12-slim".to_string(), false)]);

    let temps = fs::read_to_string(l.folder.join("temps")).unwrap();
    assert!(temps.lines().all(|t| t.ends_with("|True")), "{temps}");
    let own: HashSet<&str> = temps.lines().map(|t| t.split('|').next().unwrap()).collect();
    assert_eq!(own.len(), 4);
    assert!(own.iter().all(|t| Path::new(t).starts_with(l.folder.join("data")) && !Path::new(t).exists()));
}

#[test]
fn nothing_starts_without_docker() {
    let l = Lab::one(json!({}));
    *l.world.docker.lock() = "Docker is not installed.".into();
    let new = l.folder.join("new");
    assert!(problem(l.engine.create(&l.new_run(&new, "exit 0"))).contains("not installed"));
    assert!(!new.exists());
}

#[test]
fn docker_stopping_pauses_before_any_ai_work() {
    let l = Lab::one(json!({}));
    let run = l.start();
    l.until(run, "plan_ready");
    *l.world.docker.lock() = "Docker is installed but not running.".into();
    l.act(run, "approve_plan", None);
    l.until(run, "paused");
    assert!(l.engine.run(run).unwrap().note.contains("not running"));
    assert_eq!(l.count("developer_title_a"), 0);
    l.world.docker.lock().clear();
    l.act(run, "resume", None);
    l.until_task(run, "a", "approval");
}

#[test]
fn an_old_run_without_an_image_still_uses_docker() {
    let l = Lab::one(json!({}));
    let run = l.start();
    l.until(run, "plan_ready");
    l.engine.q("UPDATE runs SET image='', setup_cmd='exit 0' WHERE id=?", [run]).unwrap();
    l.act(run, "approve_plan", None);
    l.until_task(run, "a", "approval");
    assert_eq!(*l.world.runs.lock(), [("python:3.12-slim".to_string(), true), ("python:3.12-slim".to_string(), false)]);
}

#[test]
fn github_failure_goes_back_then_success_is_merged() {
    let tries: Vec<Value> = (0..3).map(|i| writes("a.py", &format!("{GOOD}# {i}\n"), dev())).collect();
    let l = Lab::one(json!({"developer:title a": tries}));
    let remote = l.folder.join("remote.git").to_string_lossy().into_owned();
    l.git(&["init", "-q", "--bare", &remote]);
    l.git(&["remote", "add", "origin", &remote]);
    *l.world.github.lock() = vec!["failure", "success"];
    let run = l.create(&format!("\"{}\" -m unittest discover", python()), true);
    l.until(run, "plan_ready");
    l.act(run, "approve_plan", None);
    l.until_task(run, "a", "approval");
    assert!(l.prompt("developer_title_a.1").contains("it breaks on Linux"));
    let branches = l.git(&["ls-remote", "origin"]);
    assert!(branches.contains("refs/heads/fusion/") && branches.contains("-r1-a"), "{branches}");
    assert!(!branches.contains("refs/heads/main"));
    l.act(run, "approve_merge", Some("a"));
    l.until(run, "done");
    l.wait("the branch to be removed", || l.git(&["ls-remote", "origin"]).is_empty());
    assert!(l.project.join(".github/workflows/fusion.yml").exists());
}

#[test]
fn new_folder_becomes_a_project_and_old_data_still_opens() {
    let mut l = Lab::one(json!({}));
    let new = l.folder.join("ideas").join("My shop");
    let run = l.engine.create(&l.new_run(&new, "exit 0")).unwrap();
    assert!(new.join(".git").exists());
    l.until(run, "plan_ready");
    // A folder with files but no Git is left alone.
    problem(l.engine.create(&l.new_run(&l.folder, "exit 0")));
    assert!(!l.folder.join(".git").exists());
    l.engine.close();
    let db = rusqlite::Connection::open(l.folder.join("data/fusion.db")).unwrap();
    db.execute_batch("ALTER TABLE tasks DROP COLUMN scores; ALTER TABLE runs DROP COLUMN github; ALTER TABLE runs DROP COLUMN launch").unwrap();
    drop(db);
    l.reopen();
    assert_eq!(l.engine.state(Some(run)).unwrap()["tasks"][0]["scores"], json!({}));
    assert!(l.folder.join("data/fusion-before-app.db").exists());
}

#[test]
fn unfinished_work_cannot_be_opened_then_the_app_opens_once_per_version() {
    let how = json!({"kind": "web", "command": "python app.py", "port": 8000, "note": "Your shop."});
    let l = Lab::one(json!({"launcher": [{"answer": how}]}));
    let run = l.begin();
    l.until_task(run, "a", "approval");
    assert!(problem(l.engine.act(run, "open_app", None, "")).contains("Nothing is finished"));
    l.act(run, "approve_merge", Some("a"));
    l.until(run, "done");
    let status = || l.engine.state(Some(run)).unwrap()["app"]["status"].clone();
    for _ in 0..2 {
        l.act(run, "open_app", None);
        l.wait("the app", || status() == "ready");
        l.act(run, "close_app", None);
        l.wait("the app to close", || status().is_null());
    }
    assert_eq!(l.count("launcher"), 1); // the second time, the answer is known
    assert_eq!(*l.world.shown.lock(), ["http://127.0.0.1:5555/", "http://127.0.0.1:5555/"]);
    let calls = l.world.calls.lock().clone();
    let started = calls.iter().find(|c| c.starts_with("run ")).unwrap();
    for part in ["--publish 127.0.0.1::8000", "--cap-drop ALL", "--memory 2g", "-d "] {
        assert!(started.contains(part), "{started}");
    }
    assert!(started.ends_with("python app.py"));
    assert_eq!(calls.last().unwrap(), &format!("rm -f fusion-app-r{run}"));

    *l.world.alive.lock() = false;
    l.act(run, "open_app", None);
    l.wait("the failure", || status() == "failed");
    assert!(l.engine.state(Some(run)).unwrap()["app"]["text"].as_str().unwrap().contains("no module named shop"));
}

#[test]
fn a_project_with_nothing_to_open_says_so() {
    let l = Lab::one(json!({"launcher": [{"answer": {"kind": "none", "command": "", "port": 0, "note": "It is a library."}}]}));
    let run = l.begin();
    l.until_task(run, "a", "approval");
    l.act(run, "approve_merge", Some("a"));
    l.until(run, "done");
    l.act(run, "open_app", None);
    l.wait("the answer", || l.engine.state(Some(run)).unwrap()["app"]["status"] == "none");
    assert_eq!(l.engine.state(Some(run)).unwrap()["app"]["text"], "It is a library.");
    assert!(l.world.shown.lock().is_empty());
}

#[test]
fn a_damaged_settings_file_is_reported() {
    let l = Lab::one(json!({}));
    fs::write(l.folder.join("data/config.json"), "{").unwrap();
    assert!(problem(l.engine.state(None)).contains("damaged"));
    l.engine.q("SELECT 1 WHERE 1=?", params![1]).unwrap();
}

#[test]
fn a_full_ai_is_replaced_and_the_builder_does_not_check_its_own_work() {
    let l = Lab::one(json!({"developer:title a": [{"crash": "You've hit your session limit"}, writes("a.py", GOOD, dev())]}));
    l.engine.set_role("reviewer", "backup", "m", "low").unwrap();
    let run = l.begin();
    l.until_task(run, "a", "approval");
    let calls = l.engine.q("SELECT role, ai, result FROM calls WHERE task='a' AND role!='command' ORDER BY id", []).unwrap();
    let said: Vec<String> = calls.iter().map(|c| format!("{} {} {}", c["role"], c["ai"], c["result"]).replace('"', "")).collect();
    assert_eq!(said, ["developer fake error", "developer third ok", "tester backup ok", "reviewer backup ok"]);
    assert!(l.events(run).iter().any(|e| e == "Fake has no tokens left for now, so Third does this job"));
    assert!(l.state(run)["limits"]["fake"]["full"]["why"].as_str().unwrap().contains("session limit"));
}

#[test]
fn without_a_free_ai_the_work_pauses_and_says_why() {
    let l = Lab::one(json!({"developer:title a": [{"crash": "usage limit reached"}, writes("a.py", GOOD, dev())]}));
    l.manage("set", json!({"switch_when_full": false}));
    let run = l.begin();
    l.until(run, "paused");
    assert!(l.engine.run(run).unwrap().note.contains("usage limit reached"));
    assert_eq!(l.count("developer_title_a"), 1);
    l.act(run, "resume", None);
    l.until(run, "paused"); // it is still full: no useless call
    assert_eq!(l.count("developer_title_a"), 1);
    l.manage("set", json!({"switch_when_full": true}));
    l.act(run, "resume", None);
    l.until_task(run, "a", "approval");
}

#[test]
fn token_limits_warn_then_stop_new_work() {
    let l = Lab::one(json!({}));
    l.manage("set", json!({"limits": {"idea": 45, "day": {}}})); // each answer uses 15
    let run = l.begin();
    l.until(run, "paused");
    assert!(l.engine.run(run).unwrap().note.contains("Raise it in Settings"));
    assert_eq!((l.count("tester_title_a"), l.count("reviewer")), (1, 0));
    assert!(l.world.notes.lock().contains(&"80 % of a limit is used".to_string()));
    assert_eq!(l.state(run)["tokens"], 45);
    l.manage("set", json!({"limits": {"idea": 0, "day": {"fake": 45}}}));
    l.act(run, "resume", None);
    l.until_task(run, "a", "approval");
    let last = l.engine.q("SELECT ai FROM calls WHERE role='reviewer'", []).unwrap();
    assert_eq!(last[0]["ai"], "backup"); // the daily limit of the first one is used up
}

#[test]
fn an_accepted_plan_still_needs_you_for_each_part() {
    let l = Lab::one(json!({}));
    let run = l.engine.create(&New { plan_mode: "auto".into(), ..l.new_run(&l.project, "exit 0") }).unwrap();
    l.until_task_there(run, "a", "approval");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(l.engine.run(run).unwrap().status, "running");
    assert!(!l.project.join("a.py").exists());
}

#[test]
fn an_audited_plan_is_corrected_once_and_waits_for_you() {
    let plan = json!({"tasks": [task("a", &[])]});
    let audit = json!({"summary": "ok", "remarks": [{"level": "important", "title": "Text", "detail": "add('a') crashes", "fix": "refuse text"}]});
    let l = Lab::one(json!({"orchestrator": [{"answer": plan}], "auditor": [{"answer": audit}]}));
    l.manage("agent_on", json!({"role": "auditor", "on": true}));
    let run = l.engine.create(&New { plan_mode: "audit".into(), ..l.new_run(&l.project, "exit 0") }).unwrap();
    l.until(run, "plan_ready");
    assert_eq!((l.count("orchestrator"), l.count("auditor")), (2, 1));
    assert!(l.prompt("orchestrator.1").contains("add('a') crashes"));
    assert_eq!(l.state(run)["run"]["plan_audit"]["remarks"][0]["title"], "Text");
    assert_eq!(l.count("developer_title_a"), 0);
}

#[test]
fn the_designer_and_the_auditor_finish_the_project() {
    let how = json!({"kind": "web", "command": "python app.py", "port": 8000, "note": "Your shop.", "pages": ["/", "/shop", "x"]});
    let remark = |level: &str, title: &str| json!({"level": level, "title": title, "detail": format!("about {title}"), "fix": "do it"});
    let l = Lab::one(json!({
        "launcher": [{"answer": how}],
        "designer": [{"answer": {"has_interface": true, "style": "accent #ff0066"}}, {"answer": {"summary": "", "problems": ["The title is cut"]}}],
        "designer:Improve the look": [writes("look.css", "h1{}", dev())],
        "auditor": [{"answer": {"summary": "good", "remarks": [remark("blocking", "Prices"), remark("idea", "Colors")]}}],
        "developer:Fix the audit remarks": [writes("fix.py", "x = 1\n", dev())],
        "tester:Fix the audit remarks": [writes("test_fix.py", &test_of("a"), tst())]}));
    for role in ["designer", "auditor"] {
        l.manage("agent_on", json!({"role": role, "on": true}));
    }
    let run = l.begin();
    l.until_task(run, "a", "approval");
    assert!(l.prompt("developer_title_a.0").contains("accent #ff0066"));
    l.act(run, "approve_merge", Some("a"));
    l.until_task_there(run, "x-look", "approval"); // its changes wait for you like all others
    assert!(l.prompt("designer_Improve_the_look.0").contains("The title is cut"));
    assert!(l.prompt("designer.1").contains("fusion-picture-2-phone.png"));
    assert_eq!(*l.world.shown.lock(), ["1280 http://127.0.0.1:5555/", "390 http://127.0.0.1:5555/",
        "1280 http://127.0.0.1:5555/shop", "390 http://127.0.0.1:5555/shop"]);
    l.act(run, "approve_merge", Some("x-look"));
    l.until(run, "audit_ready");
    l.engine.act(run, "fix_audit", None, "[0]").unwrap();
    l.until_task_there(run, "x-audit", "approval");
    let asked = l.prompt("developer_Fix_the_audit_remarks.0");
    assert!(asked.contains("about Prices") && !asked.contains("about Colors"));
    l.act(run, "approve_merge", Some("x-audit"));
    l.until(run, "done"); // one look and one audit, not an endless circle
    assert_eq!((l.count("designer"), l.count("auditor"), l.count("launcher")), (2, 1, 2)); // the project changed in between
    assert!(l.project.join("look.css").exists() && l.project.join("fix.py").exists());
    assert_eq!(l.git(&["status", "--short"]), "");
    l.wait("the cleanup", || l.git(&["worktree", "list"]).trim().lines().count() == 1);
}

#[test]
fn an_app_that_cannot_start_does_not_block_the_end() {
    let how = json!({"kind": "web", "command": "python app.py", "port": 8000, "note": "", "pages": ["/"]});
    let l = Lab::one(json!({"launcher": [{"answer": how}], "designer": [{"answer": {"has_interface": true, "style": "x"}}]}));
    l.manage("agent_on", json!({"role": "designer", "on": true}));
    *l.world.alive.lock() = false;
    let run = l.begin();
    l.until_task(run, "a", "approval");
    l.act(run, "approve_merge", Some("a"));
    l.until(run, "done");
    assert!(l.events(run).iter().any(|e| e.contains("no module named shop")));
}

#[test]
fn an_agent_you_added_can_send_work_back() {
    let no = json!({"approved": false, "summary": "no", "fixes": ["password in the code"], "risks": [], "importance": 50});
    let tries: Vec<Value> = (0..2).map(|i| writes("a.py", &format!("{GOOD}# {i}\n"), dev())).collect();
    let l = Lab::one(json!({"helper1": [{"answer": no}, {"answer": yes()}], "developer:title a": tries}));
    l.manage("save_agent", json!({"name": "Security", "job": "Look for secrets."}));
    l.engine.set_role("helper1", "backup", "m", "high").unwrap();
    let run = l.begin();
    l.until_task(run, "a", "approval");
    assert!(l.prompt("developer_title_a.1").contains("Security: password in the code"));
    assert_eq!((l.count("helper1"), l.count("reviewer")), (2, 2));
    assert_eq!(l.state(run)["tasks"][0]["review"]["others"][0]["name"], "Security");
    assert_eq!(l.state(run)["helpers"][0]["ai"], "backup");
    l.manage("remove_agent", json!({"id": "helper1"}));
    assert_eq!(l.state(run)["helpers"], json!([]));
    problem(l.engine.manage("agent_on", &json!({"role": "reviewer", "on": false})));
}

#[test]
fn an_existing_folder_joins_the_projects_without_its_secrets() {
    let l = Lab::one(json!({}));
    let old = l.folder.join("old");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("app.js"), "1").unwrap();
    fs::write(old.join(".env"), "KEY=secret").unwrap();
    fs::write(old.join("package.json"), r#"{"scripts":{"test":"x"}}"#).unwrap();
    let path = old.to_string_lossy().into_owned();
    assert_eq!(l.manage("add_project", json!({"path": path}))["needs_git"], true);
    assert!(!old.join(".git").exists()); // asked first
    l.manage("add_project", json!({"path": path, "prepare": true}));
    let saved = fusion_engine::git(&old, &["ls-files"]).unwrap();
    assert_eq!(saved.lines().collect::<Vec<_>>(), [".gitignore", "app.js", "package.json"]);
    assert_eq!(l.manage("guess", json!({"path": path})), json!({"image": "node:22-slim", "test_cmd": "npm test", "setup_cmd": "npm install"}));
    let names = |l: &Lab| -> Vec<Value> { l.engine.state(None).unwrap()["projects"].as_array().unwrap().iter().map(|p| p["name"].clone()).collect() };
    assert_eq!(names(&l), ["old"]);
    let run = l.start();
    assert_eq!(names(&l), ["project", "old"]);
    problem(l.engine.manage("hide_project", &json!({"path": l.engine.run(run).unwrap().project}))); // still at work
    l.manage("hide_project", json!({"path": path}));
    assert_eq!(names(&l), ["project"]);
    assert!(old.join("app.js").exists());
    fs::create_dir_all(l.project.join("sub")).unwrap();
    let user = std::env::var("USERPROFILE").unwrap();
    for bad in [l.project.join("sub"), PathBuf::from(&user), PathBuf::from("C:\\"), Path::new(&user).join("Documents"), l.folder.join("none")] {
        problem(l.engine.manage("add_project", &json!({"path": bad.to_string_lossy(), "prepare": true})));
    }
}

#[test]
fn ideas_settings_and_github() {
    let l = Lab::one(json!({}));
    l.manage("add_idea", json!({"text": "A quiz"}));
    problem(l.engine.manage("add_idea", &json!({"text": " "})));
    let id = l.engine.state(None).unwrap()["ideas"][0]["id"].clone();
    l.manage("delete_idea", json!({"id": id}));
    assert_eq!(l.engine.state(None).unwrap()["ideas"], json!([]));

    for bad in [json!({"home": "relative"}), json!({"plan_mode": "x"}), json!({"roles": {}}), json!({"limits": {"idea": -1, "day": {}}}),
        json!({"git_name": "a\nb"}), json!({"notifications": true, "docker_image": "x"}), json!({})] {
        problem(l.engine.manage("set", &bad));
    }
    l.manage("set", json!({"home": "C:\\Work", "notifications": false}));
    let s = l.engine.state(None).unwrap();
    assert_eq!((&s["home"], &s["settings"]["notifications"]), (&json!("C:\\Work"), &json!(false)));

    let run = l.start();
    l.until(run, "plan_ready");
    assert!(l.world.notes.lock().is_empty()); // they were turned off
    assert_eq!(l.manage("github", json!({}))["account"], "octo");
    l.manage("github_connect", json!({}));
    let path = l.engine.run(run).unwrap().project;
    let calls = l.world.calls.lock().join("\n");
    assert!(calls.contains("gh auth login"), "{calls}");
    assert_eq!(l.manage("github_repos", json!({"path": path}))["linked"], Value::Null);
}

#[test]
fn a_project_goes_to_the_repository_you_choose_and_replaces_nothing() {
    let l = Lab::one(json!({}));
    let run = l.start();
    l.until(run, "plan_ready");
    let path = l.engine.run(run).unwrap().project;
    for name in ["shop.git", "tool.git"] {
        fusion_engine::git(&l.folder, &["init", "-q", "--bare", name]).unwrap();
    }
    let there = |repo: &str| fusion_engine::git(&l.folder.join(repo), &["rev-parse", "main"]).unwrap();
    // a repository that exists
    let push = |repo: &str| l.engine.manage("github_push", &json!({"path": path, "repo": repo}));
    assert_eq!(push("octo/shop").unwrap(), json!({"repo": "octo/shop", "branch": "main"}));
    assert_eq!(there("shop.git"), l.git(&["rev-parse", "HEAD"]).trim());
    assert_eq!(l.manage("github_repos", json!({"path": path}))["linked"], "octo/shop");
    // a new one: private unless you say so, and the first link stays
    push("tool").unwrap();
    assert!(l.world.calls.lock().iter().any(|c| c == "gh repo create tool --private"));
    assert_eq!(l.git(&["remote", "get-url", "origin"]).trim(), "https://github.com/octo/shop.git");
    // other work is never replaced
    let before = there("shop.git");
    l.git(&["commit", "-q", "--amend", "--allow-empty", "-m", "another story"]);
    problem(push("octo/shop"));
    assert_eq!(there("shop.git"), before);
    // neither strange names, unknown folders, nor files with passwords, even deleted ones
    for bad in ["--force", "a/b/c", "", "a b", "octo/../x"] {
        problem(push(bad));
    }
    problem(l.engine.manage("github_push", &json!({"path": "C:\\Windows", "repo": "tool"})));
    fs::write(Path::new(&path).join(".env"), "KEY=1").unwrap();
    l.git(&["add", "-f", ".env"]);
    l.git(&["commit", "-q", "-m", "oops"]);
    l.git(&["rm", "-q", ".env"]);
    l.git(&["commit", "-q", "-m", "gone"]);
    let sent = l.world.calls.lock().len();
    problem(push("octo/shop"));
    assert_eq!(l.world.calls.lock().len(), sent);
}

/// An AI behind an address. It writes the file the part needs, tries to leave the project, then answers with "50" for 50.
fn small_ai(key: &'static str) -> (String, Arc<Mutex<Vec<Value>>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/v1", door.local_addr().unwrap());
    let heard = Arc::new(Mutex::new(vec![]));
    let ears = heard.clone();
    std::thread::spawn(move || {
        for mut s in door.incoming().map_while(Result::ok) {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut first, mut size, mut allowed) = (String::new(), 0, key.is_empty());
            r.read_line(&mut first).unwrap();
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                let (name, value) = h.trim().split_once(": ").unwrap_or_default();
                match name.to_lowercase().as_str() {
                    "content-length" => size = value.parse().unwrap(),
                    "authorization" => allowed = value == format!("Bearer {key}"),
                    "" => break,
                    _ => {}
                }
            }
            let mut body = vec![0; size];
            r.read_exact(&mut body).unwrap();
            let ask: Value = serde_json::from_slice(&body).unwrap_or_default();
            let call = |name: &str, a: Value| json!({"id": name, "type": "function", "function": {"name": name, "arguments": a.to_string()}});
            let said = |calls: Value| json!({"choices": [{"message": {"role": "assistant", "content": null, "tool_calls": calls}}],
                "usage": {"prompt_tokens": 100, "completion_tokens": 10}});
            let turns = ask["messages"].as_array().map_or(0, Vec::len);
            let answer = if !allowed {
                json!({"error": {"message": "bad key"}})
            } else if first.contains("/models") {
                json!({"data": [{"id": "big"}, {"id": "small"}, {"id": "text-embedding"}]})
            } else if ask["model"] == "mute" {
                json!({"choices": [{"message": {"role": "assistant", "content": "yes"}}]})
            } else if ask["tools"][0]["function"]["name"] == "ready" {
                said(json!([call("ready", json!({"word": "yes"}))]))
            } else if turns == 2 {
                said(json!([call("write_file", json!({"path": "../out.py", "content": "x"})), call("write_file", json!({"path": "README.md", "content": "x"})),
                    call("write_file", json!({"path": "a.py", "content": GOOD}))]))
            } else {
                said(json!([call("answer", json!({"summary": "done", "test_problem": "", "importance": "70"}))]))
            };
            ears.lock().push(ask);
            let (text, code) = (answer.to_string(), if allowed { "200 OK" } else { "401 No" });
            let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
        }
    });
    let _ = connect::WORKER.set(env!("CARGO_BIN_EXE_fusion-worker").into());
    (address, heard)
}

#[test]
fn an_ai_found_on_this_pc_can_build_a_part_and_waits_when_it_is_closed() {
    let l = Lab::one(json!({}));
    let (address, heard) = small_ai("");
    let found = Connection { id: "ollama".into(), name: "Ollama".into(), address, kind: "openai".into(), models: vec!["small".into()], local: true, ..Default::default() };
    *l.world.local.lock() = vec![found.clone()];
    l.manage("look_here", json!({}));
    let s = l.engine.state(None).unwrap();
    assert_eq!((&s["ais"]["ollama"], &s["missing"]["ollama"]), (&json!(["small"]), &Value::Null));
    l.engine.set_role("developer", "ollama", "small", "medium").unwrap();

    let run = l.begin();
    l.until_task(run, "a", "approval");
    let heard = heard.lock();
    assert!(heard[0]["messages"][1]["content"].as_str().unwrap().contains("title a"));
    let results: Vec<_> = heard[1]["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap()).collect();
    assert!(results[0].starts_with("Error") && results[1].contains("Read it first") && results[2] == "Saved.", "{results:?}");
    let s = l.state(run);
    assert_eq!(s["tasks"][0]["scores"]["developer"], 70);
    assert_eq!(s["limits"]["ollama"]["day"], 220);

    // Closed: its job goes to another AI, but it never takes one by itself.
    *l.world.local.lock() = vec![Connection { problem: "Ollama is not open.".into(), ..found }];
    l.manage("look_here", json!({}));
    assert_eq!(l.engine.state(None).unwrap()["missing"]["ollama"], "Ollama is not open.");
    assert!(problem(l.engine.set_role("tester", "ollama", "small", "medium")).contains("not open"));
    l.engine.act(run, "send_back", Some("a"), "shorter").unwrap();
    l.wait("another AI", || l.events(run).iter().any(|e| e.starts_with("Ollama cannot work now, so")));
}

#[test]
fn any_ai_can_be_added_by_its_address() {
    let l = Lab::one(json!({}));
    let (address, _) = small_ai("k-1");
    let new = |name: &str, key: &str, model: &str| json!({"name": name, "address": address, "key": key, "model": model});
    let refused = |d: Value| problem(l.engine.manage("add_ai", &d));
    assert!(refused(new("Mine", "k-2", "big")).contains("key was refused"));
    assert!(refused(new("Mine", "k-1", "mute")).contains("cannot use tools"));
    assert!(refused(new("Codex", "k-1", "big")).contains("already has this name"));
    assert_eq!(l.manage("ai_models", new("", "k-1", ""))["models"], json!(["big", "small"]));

    l.manage("add_ai", new("My AI", "k-1", "small"));
    let saved = fs::read_to_string(l.folder.join("data/config.json")).unwrap();
    assert!(saved.contains("My AI") && !saved.contains("k-1"));
    assert_eq!(connect::keys::read(&address).as_deref(), Some("k-1"));
    assert_eq!(l.engine.state(None).unwrap()["ais"]["my-ai"], json!(["small", "big"]));
    l.engine.set_role("developer", "my-ai", "small", "medium").unwrap();
    let run = l.begin();
    l.until_task(run, "a", "approval");

    assert!(problem(l.engine.manage("remove_ai", &json!({"id": "my-ai"}))).contains("still has a job"));
    l.engine.set_role("developer", "fake", "m", "low").unwrap();
    l.manage("remove_ai", json!({"id": "my-ai"}));
    assert_eq!(connect::keys::read(&address), None);
    assert_eq!(l.engine.state(None).unwrap()["ais"]["my-ai"], Value::Null);
}

#[test]
fn a_project_has_a_description() {
    let l = Lab::one(json!({}));
    let run = l.start();
    let path = l.engine.run(run).unwrap().project;
    let first = || l.engine.state(None).unwrap()["projects"][0].clone();
    assert_eq!((&first()["about"], &first()["first"]), (&json!(""), &json!("build it")));
    l.manage("describe", json!({"path": path, "text": "Adds numbers"}));
    assert_eq!(first()["about"], "Adds numbers");
    l.until(run, "plan_ready");
}

#[test]
fn the_first_start_says_what_is_missing() {
    let l = Lab::one(json!({}));
    assert_eq!(l.engine.state(None).unwrap()["settings"]["welcomed"], false);
    *l.world.docker.lock() = "Docker is not installed.".into();
    let found = l.manage("check", json!({}));
    assert_eq!((&found["git"], &found["docker"]), (&json!(true), &json!("Docker is not installed.")));
    assert_eq!(found["signed"]["codex"], Value::Null);
    for (id, name) in [("git", "Git.Git"), ("docker", "Docker.DockerDesktop")] {
        l.manage("install_ai", json!({"id": id}));
        assert!(l.world.calls.lock().last().unwrap().contains(&format!("winget install --id {name} ")));
    }
    problem(l.engine.manage("install_ai", &json!({"id": "x & calc"})));
    assert!(problem(l.engine.manage("sign_in", &json!({"id": "codex"}))).contains("not installed"));
    l.manage("set", json!({"welcomed": true}));
    assert_eq!(l.engine.state(None).unwrap()["settings"]["welcomed"], true);
}
