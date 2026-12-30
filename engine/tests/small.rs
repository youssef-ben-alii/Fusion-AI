//! Single pieces, without the pipeline.
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use fusion_engine::agents::{antigravity_left, clean_env, codex_left, instructions, Ai, Antigravity, Ask, Choice, Claude, Codex, Left};
use fusion_engine::connect::{address, fit, inside};
use fusion_engine::limits::is_full;
use fusion_engine::line::{Entry, RamGuard};
use fusion_engine::winproc::{self, End, Job_};
use fusion_engine::{check_plan, is_test, places, Res};
use serde_json::{json, Value};

fn task(id: &str, deps: &[&str]) -> Value {
    json!({"id": id, "depends_on": deps})
}

fn problem<T>(r: Res<T>) -> String {
    r.err().expect("this should have failed").to_string()
}

fn after<'a>(c: &'a [String], option: &str) -> &'a str {
    &c[c.iter().position(|x| x == option).unwrap_or_else(|| panic!("no {option}")) + 1]
}

fn choice(model: &str, effort: &str) -> Choice {
    Choice { ai: "x".into(), model: model.into(), effort: effort.into() }
}

#[test]
fn plans() {
    assert_eq!(check_plan(&[task("a", &[]), task("b", &["a"])]), "");
    for bad in [vec![], vec![task("a", &[]), task("a", &[])], vec![task("a", &[]), task("A", &[])], vec![task("../x", &[])],
        vec![task("a", &["b"]), task("b", &["a"])], vec![task("a", &["z"])]] {
        assert_ne!(check_plan(&bad), "", "{bad:?}");
    }
}

#[test]
fn test_files() {
    for f in ["tests/x.py", "test_a.py", "src/a.test.ts", "a_test.go", "conftest.py"] {
        assert!(is_test(f), "{f}");
    }
    for f in ["contest.py", "src/latest/a.py", "testing.py", "attest_x.py"] {
        assert!(!is_test(f), "{f}");
    }
}

#[test]
fn secrets_stay_out_of_agents() {
    for k in ["MY_API_KEY", "GH_TOKEN", "CLAUDECODE", "KEEP"] {
        std::env::set_var(k, "x");
    }
    let env = clean_env(Some(Path::new("C:\\own")));
    let has = |k: &str| env.iter().any(|e| e.0 == k);
    assert!(!has("MY_API_KEY") && !has("GH_TOKEN") && !has("CLAUDECODE") && has("KEEP"));
    let temps: Vec<_> = env.iter().filter(|e| e.0.eq_ignore_ascii_case("temp") || e.0.eq_ignore_ascii_case("tmp")).collect();
    assert!(temps.len() == 2 && temps.iter().all(|e| e.1 == "C:\\own"));
}

fn lines(d: &[Value]) -> String {
    format!("warning: something\n{}", d.iter().map(Value::to_string).collect::<Vec<_>>().join("\n"))
}

#[test]
fn claude_answers_and_errors() {
    let good = json!({"type": "result", "structured_output": {"summary": "x"}, "usage": {"input_tokens": 1,
        "cache_creation_input_tokens": 2, "cache_read_input_tokens": 4, "output_tokens": 3}});
    let a = Claude.parse(&lines(&[good])).unwrap();
    assert_eq!((a.value, a.tokens_in, a.tokens_out), (json!({"summary": "x"}), 7, 3));
    for (bad, said) in [(lines(&[json!({"type": "result", "is_error": true, "result": "usage limit"})]), "usage limit"),
        (lines(&[json!({"type": "result", "subtype": "error_max_turns"})]), "error_max_turns"),
        ("boom".into(), "boom"), (String::new(), "no answer")] {
        assert!(problem(Claude.parse(&bad)).contains(said));
    }
}

#[test]
fn codex_answers_and_errors() {
    let say = |t: &str| json!({"type": "item.completed", "item": {"type": "agent_message", "text": t}});
    let answer = json!({"summary": "tests"});
    let (msg, end) = (say(&answer.to_string()), json!({"type": "turn.completed", "usage": {"input_tokens": 7, "output_tokens": 2}}));
    let a = Codex.parse(&lines(&[json!({"type": "thread.started"}), msg.clone(), end.clone()])).unwrap();
    assert_eq!((&a.value, a.tokens_in, a.tokens_out), (&answer, 7, 2));
    assert_eq!(Codex.parse(&lines(&[json!({"type": "error", "message": "reconnecting"}), msg.clone(), end.clone()])).unwrap().value, answer);
    for (bad, said) in [
        (lines(&[msg, json!({"type": "turn.failed", "error": {"message": "usage limit"}})]), "usage limit"),
        (lines(&[json!({"type": "error", "message": "not signed in"})]), "not signed in"),
        ("boom".into(), "boom"),
        (String::new(), "no answer"),
        (lines(&[say("hello"), end]), "wrong format"),
    ] {
        assert!(problem(Codex.parse(&bad)).contains(said), "{said}");
    }
}

#[test]
fn codex_command() {
    let d = tempfile::tempdir().unwrap();
    let schema = json!({"properties": {"importance": {"type": "integer", "minimum": 0, "maximum": 100}}});
    let base = d.path().join("1").to_string_lossy().into_owned();
    let images = [std::path::PathBuf::from("C:\\p.png")];
    let ask = |role, choice: Choice, can_write| Codex::arguments(&Ask { instructions: role, choice: &choice, schema: &schema, can_write, base: &base, images: &images }, "codex.exe".into());
    let read = ask("reviewer", choice("default", "high"), false).unwrap();
    let write = ask("developer", choice("gpt-6-luna", "high"), true).unwrap();
    assert_eq!(after(&read, "--sandbox"), "read-only");
    assert_eq!(after(&write, "--sandbox"), "workspace-write");
    assert!(write.contains(&"sandbox_workspace_write.exclude_tmpdir_env_var=true".to_string()));
    assert!(!read.contains(&"-m".to_string()));
    assert_eq!(after(&write, "-m"), "gpt-6-luna");
    let saved = fs::read_to_string(after(&read, "--output-schema")).unwrap();
    assert_eq!(saved, r#"{"properties":{"importance":{"type":"integer"}}}"#);
    assert!(read.contains(&"--image=C:\\p.png".to_string()) && read.last().unwrap() == "-");
    assert!(Codex.prompt(instructions("reviewer"), "x").contains("You are the reviewer"));
}

#[test]
fn antigravity() {
    let answer = json!({"summary": "x"});
    let done = json!({"event": "result", "result": {"status": "SUCCESS", "structured_output": answer,
        "usage": {"input_tokens": 5, "output_tokens": 2}}});
    let a = Antigravity.parse(&lines(&[json!({"event": "init", "init": {}}), done])).unwrap();
    assert_eq!((a.value, a.tokens_in, a.tokens_out), (answer, 5, 2));
    for (bad, said) in [
        ("authentication required".to_string(), "authentication"),
        (String::new(), "no answer"),
        (json!({"result": {"status": "ERROR", "error": "quota"}}).to_string(), "quota"),
        (json!({"result": {"status": "SUCCESS", "response": "", "denied_actions": [{"action": "write_file"}]}}).to_string(),
            "may not do here (write_file)"),
        (json!({"result": {"status": "SUCCESS", "response": "hi"}}).to_string(), "wrong format"),
    ] {
        assert!(problem(Antigravity.parse(&bad)).contains(said), "{said}");
    }
    let said = Antigravity.prompt("reviewer", "line 1\nline 2");
    assert_eq!(said.matches('\n').count(), 1);
    let sent: Value = serde_json::from_str(&said).unwrap();
    assert!(sent["message"]["content"].as_str().unwrap().contains("line 1\nline 2"));
    let d = tempfile::tempdir().unwrap();
    let base = d.path().join("1").to_string_lossy().into_owned();
    for can_write in [false, true] {
        let c = Antigravity::arguments(&Ask { instructions: "", choice: &choice("default", "low"), schema: &json!({}), can_write,
            base: &base, images: &[] }, "agy.exe".into()).unwrap();
        let settings: Value = serde_json::from_str(&fs::read_to_string(after(&c, "--settings")).unwrap()).unwrap();
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        assert!(deny.contains(&json!("command(*)")));
        assert_eq!(deny.contains(&json!("write_file(*)")), !can_write);
        assert!(!c.iter().any(|x| x.contains("dangerously")));
    }
}

#[test]
fn peak_memory_is_found_anywhere_in_the_output() {
    let line = "fusion-peak-bytes 104857600";
    let is = |text: &str, mb, rest: &str| assert_eq!(places::peak_mb(text), (mb, rest.to_string()));
    is(&format!("ok\n\n{line}\n"), Some(100), "ok\n");
    is(&format!("a\n{line}\nRan 7 tests\nOK\n"), Some(100), "a\nRan 7 tests\nOK\n");
    is("nothing", None, "nothing");
    is("x\nfusion-peak-bytes \n", None, "x");
}

#[test]
fn docker_command_is_locked_down() {
    if winproc::which("docker").is_none() {
        panic!("this check needs Docker to be installed (it does not have to run)");
    }
    let folder = Path::new("C:\\box");
    let c = places::docker_command("n", folder, "node:22-slim", "npm test", 2.0, false).unwrap();
    for image in ["--privileged", "a b", "", "x,y", "x\ny"] {
        problem(places::docker_command("n", folder, image, "x", 2.0, false));
    }
    for (option, value) in [("--network", "none"), ("--memory", "2g"), ("--memory-swap", "2g"), ("--cap-drop", "ALL"),
        ("--mount", "type=bind,src=C:\\box,dst=/app"), ("--security-opt", "no-new-privileges")] {
        assert_eq!(after(&c, option), value);
    }
    assert_eq!(c.iter().filter(|x| x.contains("type=bind") || *x == "-v").count(), 1);
    assert!(!c.contains(&"--publish".to_string()));
    assert_eq!(c.last().unwrap(), "npm test");
}

#[test]
fn wrapper_keeps_the_exit_code() {
    let git = winproc::which("git").unwrap();
    let sh = git.ancestors().map(|d| d.join("bin").join("sh.exe")).find(|p| p.is_file()).expect("sh comes with Git");
    let r = Command::new(sh).args(["-c", places::WRAP, "sh", "echo 'hi \"you\"'; exit 3"]).output().unwrap();
    assert_eq!(r.status.code(), Some(3));
    assert_eq!(places::peak_mb(&String::from_utf8_lossy(&r.stdout)).1.trim(), "hi \"you\"");
}

#[test]
fn a_copy_of_the_code_has_no_links_and_no_git() {
    let d = tempfile::tempdir().unwrap();
    let (repo, copy) = (d.path().join("repo"), d.path().join("copy"));
    fs::create_dir_all(repo.join("sub")).unwrap();
    fs::write(repo.join("sub/a.txt"), "a").unwrap();
    fs::write(repo.join("target"), "../../secret").unwrap();
    let git = |a: &[&str]| fusion_engine::git(&repo, a).unwrap();
    git(&["init", "-q"]);
    git(&["add", "sub"]);
    let blob = git(&["hash-object", "-w", "target"]);
    git(&["update-index", "--add", "--cacheinfo", &format!("120000,{blob},link")]);
    git(&["commit", "-q", "-m", "x"]);
    fs::create_dir_all(&copy).unwrap();
    fs::write(copy.join("old"), "from an earlier test").unwrap();
    places::fresh_copy(&repo, "HEAD", &copy).unwrap();
    assert_eq!(fs::read_to_string(copy.join("sub/a.txt")).unwrap(), "a");
    assert!(!fs::symlink_metadata(copy.join("link")).unwrap().file_type().is_symlink());
    assert!(!copy.join("old").exists() && !copy.join(".git").exists());
}

#[test]
fn guard_ignores_a_spike_and_does_not_flicker() {
    let g = RamGuard::default();
    let limits = [2.0, 1.0, 0.5];
    for (free, level) in [(0.3, 0), (8.0, 0), (0.3, 0), (0.3, 0), (0.3, 3), (0.8, 3), (0.8, 3), (0.8, 3), (0.8, 3), (0.8, 3)] {
        g.reading(free, limits);
        assert_eq!(g.level(), level, "{free}");
    }
    (0..5).for_each(|_| _ = g.reading(1.2, limits));
    assert_eq!(g.level(), 2); // out of the emergency, not yet clear of the next limit
    (0..5).for_each(|_| _ = g.reading(3.0, limits));
    assert_eq!(g.level(), 0);
}

#[test]
fn waiting_raises_a_low_score() {
    let at = 1_000_000.0;
    let e = |score, since| Entry { id: 0, run: 1, task: "a".into(), score, since, now: false };
    assert!(e(20, at - 40.0 * 60.0).rank(at) > e(50, at).rank(at));
}

#[test]
fn timeout_kills_children_and_memory_is_capped() {
    let d = tempfile::tempdir().unwrap();
    let (out, python) = (d.path().join("o"), winproc::which("python").unwrap().to_string_lossy().into_owned());
    let run = |code: &str, seconds: f64, memory_gb| {
        winproc::run(Job_ { cmd: &[python.clone(), "-c".into(), code.into()], cwd: d.path(), env: None, out: &out, input: None,
            timeout: Duration::from_secs_f64(seconds), memory_gb }, &|| false).unwrap()
    };
    let child = "import subprocess,sys; print('up',flush=True); subprocess.run([sys.executable,'-c','import time; time.sleep(3); open(\"alive\",\"w\")'])";
    let r = run(child, 1.0, None);
    assert_eq!(r.end, End::Timeout);
    assert!(r.seconds < 3.0);
    std::thread::sleep(Duration::from_secs(3));
    assert!(!d.path().join("alive").exists()); // its child died too
    assert_ne!(run("x = bytearray(600 * 2**20)", 60.0, Some(0.3)).end, End::Exit(0));
    let r = run("import time; x = b'1' * (100 * 2**20); time.sleep(1.5)", 60.0, None);
    assert_eq!(r.end, End::Exit(0));
    assert!(r.peak_mb > 90, "{}", r.peak_mb);
}

#[test]
fn a_stuck_program_does_not_block_fusion() {
    let (code, said) = places::call(&["python", "-c", "import time; time.sleep(20)"], None, 1);
    assert_eq!((code, said.as_str()), (124, "python did not answer in 1 s"));
    assert_eq!(places::call(&["no-such-program"], None, 1).0, 127);
    assert_eq!(places::call(&["python", "-c", "print('x' * 300000)"], None, 20).1.len(), 300000);
}

#[test]
fn what_is_left_is_read_from_real_answers() {
    let bucket = |f: f64| json!({"remaining_fraction": f, "reset_time": "2027-01-04T18:06:03Z"});
    let d = json!({"command": {"data": {"groups": [{"buckets": [bucket(0.9)]}, {"buckets": [bucket(0.25)]}]}}});
    assert_eq!(antigravity_left(&d), Some(Left { percent: 25.0, resets: Some(1799085963.0) }));
    let d = json!({"rateLimits": {"primary": {"usedPercent": 8, "resetsAt": 1801066588}, "secondary": null}});
    assert_eq!(codex_left(&d), Some(Left { percent: 92.0, resets: Some(1801066588.0) }));
    assert_eq!((antigravity_left(&json!({})), codex_left(&json!({}))), (None, None));
}

#[test]
fn only_real_limits_count_as_full() {
    for yes in ["You've hit your session limit · resets 3pm", "usage limit reached", "Quota exceeded", "HTTP 429 Too Many Requests",
        "RESOURCE_EXHAUSTED"] {
        assert!(is_full(yes), "{yes}");
    }
    for no in ["Not signed in", "The developer took more than 20 minutes.", "error at line 4291", "This idea used the 2 million tokens you allow."] {
        assert!(!is_full(no), "{no}");
    }
}

#[test]
fn a_connected_ai_stays_inside_the_project() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(t.path().join("other")).unwrap();
    for good in ["src/app.py", "./src/new/deep.py", "src\\app.py", ".", "", &format!("{}/src/app.py", root.display())] {
        assert!(inside(&root, good).unwrap().starts_with(&root), "{good}");
    }
    for bad in ["../other/x", "src/../../x", "C:/Windows/x", "//server/share/x", ".git/config", ".GIT/hooks/x", "GIT~1/config", ".git./config",
        "a.py:stream", ".env", "src/.env.local", "server.key"] {
        assert!(inside(&root, bad).is_err(), "{bad}");
    }
    // A link that leads out. Windows makes this kind without an administrator.
    let made = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join("link")).arg(t.path().join("other")).output().unwrap();
    assert!(made.status.success());
    assert!(inside(&root, "link/x").is_err());
}

#[test]
fn only_safe_addresses_are_accepted() {
    for good in ["https://api.mistral.ai/v1/", "http://127.0.0.1:1234/v1", "http://localhost:8080/v1", "http://192.168.1.20:11434/v1"] {
        assert_eq!(address(good).unwrap(), good.trim_end_matches('/'));
    }
    assert_eq!(address("https://x.ai/v1/chat/completions").unwrap(), "https://x.ai/v1");
    for bad in ["http://api.mistral.ai/v1", "http://127.0.0.1.evil.com/v1", "http://127.0.0.1@evil.com", "ftp://x", "api.x.ai", "https://", "https://x.ai/v1?key=1", ""] {
        assert!(address(bad).is_err(), "{bad}");
    }
}

#[test]
fn answers_get_the_right_shape() {
    let shape = json!({"type": "object", "properties": {"tasks": {"type": "array", "items": {"type": "object", "properties": {
        "id": {"type": "string"}, "title": {"type": "string"}, "goal": {"type": "string"}, "files": {"type": "array", "items": {"type": "string"}},
        "depends_on": {"type": "array", "items": {"type": "string"}}, "done_when": {"type": "string"}, "importance": {"type": "integer"}}}}}});
    let good = fit(&shape, &json!({"tasks": "[{\"id\":\"a\",\"title\":\"t\",\"goal\":\"g\",\"files\":[],\"depends_on\":[],\"done_when\":\"d\",\"importance\":\"80\",\"more\":1}]"})).unwrap();
    assert_eq!(good["tasks"][0]["importance"], 80);
    assert_eq!(good["tasks"][0]["more"], Value::Null);
    assert!(fit(&shape, &json!({"tasks": [{"id": "a"}]})).unwrap_err().contains("title"));
    assert!(fit(&shape, &json!({})).is_err());
}

#[test]
fn names_in_the_path_of_windows_are_filled_in() {
    let root = std::env::var("SystemRoot").unwrap();
    assert_eq!(winproc::expand("%SystemRoot%\\system32;C:\\100%;%NoSuchName%\\x"), format!("{root}\\system32;C:\\100%;%NoSuchName%\\x"));
}
