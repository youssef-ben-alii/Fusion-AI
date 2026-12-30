//! One adapter per AI: how to start it, and how to read its answer.
//! AIs that only answer messages (Ollama, online services) all go through `connect.rs`.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::winproc::which;
use crate::{Fail, Res};

pub const EFFORTS: [&str; 3] = ["low", "medium", "high"];

/// The instructions of a role that is part of the app.
pub fn instructions(role: &str) -> &'static str {
    match role {
        "orchestrator" => include_str!("../../roles/orchestrator.md"),
        "developer" => include_str!("../../roles/developer.md"),
        "tester" => include_str!("../../roles/tester.md"),
        "reviewer" => include_str!("../../roles/reviewer.md"),
        "designer" => include_str!("../../roles/designer.md"),
        "auditor" => include_str!("../../roles/auditor.md"),
        "launcher" => include_str!("../../roles/launcher.md"),
        _ => include_str!("../../roles/helper.md"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub ai: String,
    pub model: String,
    pub effort: String,
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub value: Value,
    pub tokens_in: i64,
    pub tokens_out: i64,
}

/// What one call of an AI needs.
pub struct Ask<'a> {
    pub instructions: &'a str,
    pub choice: &'a Choice,
    pub schema: &'a Value,
    pub can_write: bool,
    /// Start of the path for the files of this call.
    pub base: &'a str,
    /// Pictures to look at. They are also inside the working folder.
    pub images: &'a [PathBuf],
}

/// What an AI says about its own limit.
#[derive(Debug, Clone, PartialEq)]
pub struct Left {
    pub percent: f64,
    /// When it is full again, in seconds since 1970.
    pub resets: Option<f64>,
}

pub trait Ai: Send + Sync {
    fn models(&self) -> Vec<String>;
    /// Why this AI cannot be used now, or "".
    fn problem(&self) -> String;
    fn prompt(&self, instructions: &str, text: &str) -> String;
    fn command(&self, a: &Ask) -> Res<Vec<String>>;
    fn parse(&self, text: &str) -> Res<Answer>;
    /// How much of the account's limit is left, if this AI can tell. Slow: it asks the provider.
    fn left(&self) -> Option<Left> {
        None
    }
    /// Is somebody signed in? None when it cannot tell. Slow: it starts the program.
    fn signed_in(&self) -> Option<bool> {
        None
    }
    /// The command where the owner signs in, in a window of its own.
    fn sign_in(&self) -> Option<Vec<String>> {
        None
    }
    /// What to call it, when that is more than its id.
    fn name(&self) -> Option<String> {
        None
    }
    /// May it take over by itself when another AI is full?
    fn backup(&self) -> bool {
        true
    }
    /// The model to use when it replaces another AI.
    fn everyday(&self) -> &'static str {
        "default"
    }
}

pub fn all() -> Vec<(String, Box<dyn Ai>)> {
    vec![
        ("claude".into(), Box::new(Claude)),
        ("codex".into(), Box::new(Codex)),
        ("antigravity".into(), Box::new(Antigravity)),
    ]
}

/// The environment without secrets, and without settings of a Claude session around us.
/// `temp`: a private folder to use instead of the shared one of Windows.
pub fn clean_env(temp: Option<&Path>) -> Vec<(OsString, OsString)> {
    static BAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)TOKEN|SECRET|PASSW|CREDENTIAL|API_?KEY|PRIVATE_KEY|^ANTHROPIC|^CLAUDE").unwrap());
    let mut env: Vec<_> = std::env::vars_os()
        .filter(|(k, _)| {
            let k = k.to_string_lossy();
            k == "CLAUDE_CONFIG_DIR" || !BAD.is_match(&k)
        })
        .filter(|(k, _)| temp.is_none() || !["TEMP", "TMP"].iter().any(|t| k.eq_ignore_ascii_case(t)))
        .collect();
    env.push(("PYTHONDONTWRITEBYTECODE".into(), "1".into()));
    if let Some(t) = temp {
        env.push(("TEMP".into(), t.into()));
        env.push(("TMP".into(), t.into()));
    }
    env
}

fn tail(text: &str, n: usize) -> String {
    let t: Vec<char> = text.trim().chars().collect();
    t[t.len().saturating_sub(n)..].iter().collect()
}

pub(crate) fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

fn or(a: String, b: &str) -> String {
    if a.is_empty() { b.into() } else { a }
}

/// Text of a JSON value, without quotes when it is a string.
fn say(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        v => Some(v.to_string()),
    }
}

fn json_lines(text: &str) -> impl DoubleEndedIterator<Item = Value> + '_ {
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(Value::is_object)
}

fn n(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

/// The schema without number limits, which not every model accepts. The engine checks them anyway.
fn plain(schema: &Value) -> Value {
    match schema {
        Value::Object(m) => {
            m.iter().filter(|(k, _)| *k != "minimum" && *k != "maximum").map(|(k, v)| (k.clone(), plain(v))).collect()
        }
        Value::Array(a) => a.iter().map(plain).collect(),
        v => v.clone(),
    }
}

fn full(path: String) -> Res<String> {
    Ok(std::path::absolute(path)?.to_string_lossy().into_owned())
}

fn text_of(p: PathBuf) -> String {
    p.to_string_lossy().into_owned()
}

fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

pub struct Claude;

impl Ai for Claude {
    fn models(&self) -> Vec<String> {
        list(&["opus", "sonnet", "haiku"])
    }

    fn everyday(&self) -> &'static str {
        "sonnet"
    }

    fn problem(&self) -> String {
        if which("claude").is_some() { String::new() } else { "Claude Code is not installed.".into() }
    }

    fn signed_in(&self) -> Option<bool> {
        let (_, out) = crate::places::call(&[&text_of(which("claude")?), "auth", "status"], None, 20);
        serde_json::from_str::<Value>(&out).ok()?["loggedIn"].as_bool()
    }

    fn sign_in(&self) -> Option<Vec<String>> {
        Some([&text_of(which("claude")?), "auth", "login"].map(String::from).to_vec())
    }

    fn prompt(&self, _: &str, text: &str) -> String {
        text.into()
    }

    fn command(&self, a: &Ask) -> Res<Vec<String>> {
        let exe = which("claude").ok_or_else(|| Fail::msg(self.problem()))?;
        let mut c = vec![text_of(exe)];
        c.extend(list(&["-p", "--restricted", "--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence"]));
        c.extend(list(&["--output-format", "json", "--tools"]));
        c.push(format!("Read,Glob,Grep{}", if a.can_write { ",Edit,Write" } else { "" }));
        c.extend(list(&["--permission-mode", if a.can_write { "acceptEdits" } else { "dontAsk" }]));
        c.extend(list(&["--permission-prompts", "none", "--model", &a.choice.model, "--effort", &a.choice.effort]));
        c.extend(list(&["--append-system-prompt", a.instructions, "--json-schema"]));
        c.push(a.schema.to_string());
        Ok(c)
    }

    fn parse(&self, text: &str) -> Res<Answer> {
        let d = json_lines(text)
            .rev()
            .find(|d| d["type"] == "result")
            .ok_or_else(|| Fail::msg(or(tail(text, 400), "The agent gave no answer.")))?;
        if d["is_error"] == true || !d["structured_output"].is_object() {
            let why = say(&d["result"]).or(say(&d["errors"])).or(say(&d["subtype"])).unwrap_or_default();
            return Err(Fail::msg(head(&or(why, "The agent gave no answer."), 400)));
        }
        let u = &d["usage"];
        Ok(Answer {
            value: d["structured_output"].clone(),
            tokens_in: n(&u["input_tokens"]) + n(&u["cache_creation_input_tokens"]) + n(&u["cache_read_input_tokens"]),
            tokens_out: n(&u["output_tokens"]),
        })
    }
}

/// The Codex that comes with the ChatGPT app. Its folder changes with every update of the app.
fn codex_in_chatgpt_app() -> Option<PathBuf> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let key = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    let packages = RegKey::predef(HKEY_CURRENT_USER).open_subkey(key).ok()?;
    let mut found: Vec<(Vec<u64>, PathBuf)> = vec![];
    for name in packages.enum_keys().flatten().filter(|n| n.starts_with("OpenAI.Codex_")) {
        let Ok(root) = packages.open_subkey(&name).and_then(|p| p.get_value::<String, _>("PackageRootFolder")) else { continue };
        let exe = Path::new(&root).join("app").join("resources").join("codex.exe");
        if exe.exists() {
            let version = name.split('_').nth(1).unwrap_or("").split('.').filter_map(|x| x.parse().ok()).collect();
            found.push((version, exe));
        }
    }
    found.into_iter().max().map(|f| f.1)
}

pub struct Codex;

impl Codex {
    fn exe() -> Option<PathBuf> {
        which("codex").filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))).or_else(codex_in_chatgpt_app)
    }

    pub fn arguments(a: &Ask, exe: String) -> Res<Vec<String>> {
        // Codex reads files through its own terminal. Its sandbox limits that: no network, and writing
        // only inside the working copy, or nowhere for the roles that only read.
        let path = full(format!("{}.schema.json", a.base))?;
        std::fs::write(&path, plain(a.schema).to_string())?;
        let mut c = vec![exe];
        c.extend(list(&["exec", "--json", "--ephemeral", "--ignore-user-config", "--ignore-rules", "--sandbox"]));
        c.extend(list(&[if a.can_write { "workspace-write" } else { "read-only" }]));
        for setting in [
            "approval_policy=never",
            "windows.sandbox=unelevated", // needs no administrator
            "sandbox_workspace_write.network_access=false",
            "sandbox_workspace_write.exclude_tmpdir_env_var=true", // else all of %TEMP% is writable
            "sandbox_workspace_write.exclude_slash_tmp=true",
        ] {
            c.extend(list(&["-c", setting]));
        }
        c.extend(list(&["--web-search", "disabled", "--no-subagents", "--no-read-memories", "--effort", &a.choice.effort]));
        if a.choice.model != "default" {
            c.extend(list(&["-m", &a.choice.model]));
        }
        c.extend(a.images.iter().map(|i| format!("--image={}", i.display()))); // it cannot open pictures by itself
        c.extend(list(&["--output-schema", &path, "-"]));
        Ok(c)
    }
}

impl Ai for Codex {
    /// "default" lets Codex choose its recommended model.
    fn models(&self) -> Vec<String> {
        list(&["default", "gpt-6-luna", "gpt-5.6-luna"])
    }

    fn problem(&self) -> String {
        if Codex::exe().is_some() { String::new() } else { "Codex is not installed.".into() }
    }

    fn signed_in(&self) -> Option<bool> {
        let (code, out) = crate::places::call(&[&text_of(Codex::exe()?), "login", "status"], None, 20);
        let out = out.to_lowercase();
        if out.contains("not logged in") { Some(false) } else { (code == 0 && out.contains("logged in")).then_some(true) }
    }

    fn sign_in(&self) -> Option<Vec<String>> {
        Some([&text_of(Codex::exe()?), "login"].map(String::from).to_vec())
    }

    /// Codex has no option for role instructions, so they open the prompt.
    fn prompt(&self, instructions: &str, text: &str) -> String {
        format!("{instructions}\nDo not use Git, and do not run the tests.\n\n{text}")
    }

    fn left(&self) -> Option<Left> {
        codex_left(&codex_limits(&Codex::exe()?)?)
    }

    fn command(&self, a: &Ask) -> Res<Vec<String>> {
        Codex::arguments(a, text_of(Codex::exe().ok_or_else(|| Fail::msg(self.problem()))?))
    }

    fn parse(&self, text: &str) -> Res<Answer> {
        let (mut answer, mut usage, mut error) = (None, Value::Null, String::new());
        for d in json_lines(text) {
            match d["type"].as_str().unwrap_or("") {
                "item.completed" if d["item"]["type"] == "agent_message" => {
                    answer = d["item"]["text"].as_str().map(str::to_string)
                }
                "turn.completed" => (usage, error) = (d["usage"].clone(), String::new()),
                "turn.failed" | "error" => {
                    error = say(&d["error"]["message"])
                        .or(say(&d["error"]))
                        .or(say(&d["message"]))
                        .unwrap_or_else(|| d.to_string())
                }
                _ => {}
            }
        }
        let Some(answer) = answer.filter(|_| error.is_empty()) else {
            return Err(Fail::msg(head(&or(or(error, &tail(text, 400)), "Codex gave no answer."), 400)));
        };
        match serde_json::from_str::<Value>(&answer) {
            Ok(value) if value.is_object() => {
                Ok(Answer { value, tokens_in: n(&usage["input_tokens"]), tokens_out: n(&usage["output_tokens"]) })
            }
            _ => Err(Fail::msg(format!("Codex answered in the wrong format: {}", head(&answer, 300)))),
        }
    }
}

/// Google's command-line tool, agy. The desktop app does not include it, but shares its sign-in.
pub struct Antigravity;

impl Antigravity {
    fn exe() -> Option<PathBuf> {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
        let packages = std::fs::read_dir(local.join("Microsoft/WinGet/Packages")).into_iter().flatten().flatten();
        which("agy")
            .into_iter()
            .chain([local.join("agy/bin/agy.exe"), local.join("Microsoft/WinGet/Links/agy.exe")])
            .chain(
                packages
                    .filter(|d| d.file_name().to_string_lossy().starts_with("Google.AntigravityCLI_"))
                    .map(|d| d.path().join("agy.exe")),
            )
            .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && p.exists())
    }

    pub fn arguments(a: &Ask, exe: String) -> Res<Vec<String>> {
        // File tools only. What is neither allowed nor denied would need a question, and is refused here.
        let mut deny = list(&["command(*)", "read_url(*)", "execute_url(*)", "mcp(*)"]);
        if !a.can_write {
            deny.push("write_file(*)".into());
        }
        let schema = full(format!("{}.schema.json", a.base))?;
        let settings = full(format!("{}.settings.json", a.base))?;
        std::fs::write(&schema, plain(a.schema).to_string())?;
        std::fs::write(&settings, json!({"permissions": {"deny": deny}, "allowNonWorkspaceAccess": false}).to_string())?;
        let mut c = vec![exe];
        // --no-server: a shared server would outlive the engine's limits.
        c.extend(list(&["-p=", "--no-server", "--input-format", "stream-json", "--output-format", "stream-json"]));
        c.extend(list(&["--mode", "accept-edits", "--sandbox", "--disable-slash-commands", "--settings", &settings]));
        if a.choice.model == "default" {
            c.extend(list(&["--effort", &a.choice.effort]));
        } else {
            c.extend(list(&["--model", &format!("{}-{}", a.choice.model, a.choice.effort)])); // its names end with the effort
        }
        c.extend(list(&["--json-schema", &schema]));
        Ok(c)
    }
}

impl Ai for Antigravity {
    fn models(&self) -> Vec<String> {
        list(&["default", "gemini-helium", "gemini-4-hydrogen"])
    }

    fn problem(&self) -> String {
        if Antigravity::exe().is_some() {
            String::new()
        } else {
            "Antigravity's command-line tool (agy) is not installed.".into()
        }
    }

    /// It has no question for this, but it can only tell what is left to somebody who is signed in.
    fn signed_in(&self) -> Option<bool> {
        self.left().map(|_| true)
    }

    fn sign_in(&self) -> Option<Vec<String>> {
        Some(vec![text_of(Antigravity::exe()?)]) // it asks by itself when it opens
    }

    /// One line of JSON: a change can be longer than a Windows command line allows.
    fn prompt(&self, instructions: &str, text: &str) -> String {
        let text =
            format!("{instructions}\nUse only your file tools, and only inside the current folder.\n\n{text}");
        format!("{}\n", json!({"event": "user", "message": {"content": text}}))
    }

    fn left(&self) -> Option<Left> {
        let (code, out) = crate::places::call(&[&text_of(Antigravity::exe()?), "usage", "--json"], None, 30);
        antigravity_left(&serde_json::from_str(&out).ok().filter(|_| code == 0)?)
    }

    fn command(&self, a: &Ask) -> Res<Vec<String>> {
        Antigravity::arguments(a, text_of(Antigravity::exe().ok_or_else(|| Fail::msg(self.problem()))?))
    }

    fn parse(&self, text: &str) -> Res<Answer> {
        let d = json_lines(text)
            .rev()
            .find(|e| e["result"].is_object())
            .map(|e| e["result"].clone())
            .ok_or_else(|| Fail::msg(or(tail(text, 400), "Antigravity gave no answer.")))?;
        let ok = d["structured_output"].is_object();
        if let Some(denied) = d["denied_actions"].as_array().filter(|a| !a.is_empty() && !ok) {
            let mut names: Vec<_> = denied.iter().filter_map(|x| say(&x["action"])).collect();
            names.sort();
            names.dedup();
            return Err(Fail::msg(format!(
                "Antigravity tried something it may not do here ({}) and stopped. Continue to try again.",
                names.join(", ")
            )));
        }
        if d["status"] != "SUCCESS" {
            let why = say(&d["error"]).or(say(&d["status"])).unwrap_or_default();
            return Err(Fail::msg(head(&or(why, "Antigravity gave no answer."), 400)));
        }
        if !ok {
            let said = say(&d["response"]).unwrap_or_default();
            return Err(Fail::msg(format!("Antigravity answered in the wrong format: {}", head(&said, 300))));
        }
        let u = &d["usage"];
        Ok(Answer { value: d["structured_output"].clone(), tokens_in: n(&u["input_tokens"]), tokens_out: n(&u["output_tokens"]) })
    }
}

/// The limit that is closest to its end counts.
fn tightest(all: impl Iterator<Item = Left>) -> Option<Left> {
    all.min_by(|a, b| a.percent.total_cmp(&b.percent))
}

pub fn antigravity_left(d: &Value) -> Option<Left> {
    let groups = d["command"]["data"]["groups"].as_array()?;
    tightest(groups.iter().flat_map(|g| g["buckets"].as_array().into_iter().flatten()).filter_map(|b| {
        Some(Left { percent: b["remaining_fraction"].as_f64()? * 100.0, resets: b["reset_time"].as_str().and_then(seconds) })
    }))
}

pub fn codex_left(d: &Value) -> Option<Left> {
    let l = &d["rateLimits"];
    tightest([&l["primary"], &l["secondary"]].into_iter().filter_map(|w| {
        Some(Left { percent: 100.0 - w["usedPercent"].as_f64()?, resets: w["resetsAt"].as_f64() })
    }))
}

/// Seconds since 1970 of a time like 2027-01-04T18:06:03Z.
fn seconds(t: &str) -> Option<f64> {
    let n: Vec<i64> = t.trim_end_matches('Z').split(['-', 'T', ':', '.']).take(6).map_while(|x| x.parse().ok()).collect();
    let [y, m, d, h, min, s] = n[..] else { return None };
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) }; // years that start in March end with the leap day
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719468;
    Some((days * 86400 + h * 3600 + min * 60 + s) as f64)
}

/// Codex tells its limits only through its app-server, a conversation in lines of JSON.
fn codex_limits(exe: &Path) -> Option<Value> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut child = Command::new(exe).arg("app-server").env_clear().envs(clean_env(None)).stdin(Stdio::piped())
        .stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(crate::winproc::NO_WINDOW).spawn().ok()?;
    let (mut to, from) = (child.stdin.take()?, child.stdout.take()?);
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            let Ok(d) = serde_json::from_str::<Value>(&line) else { continue };
            if send.send(d).is_err() {
                break;
            }
        }
    });
    let mut say = |v: Value| writeln!(to, "{v}").ok();
    say(json!({"id": 0, "method": "initialize", "params": {"clientInfo": {"name": "fusion", "title": "Fusion", "version": "0.2.0"}}}));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut found = None;
    while let Ok(d) = receive.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
        if d["id"] == 0 {
            say(json!({"method": "initialized"}));
            say(json!({"id": 1, "method": "account/rateLimits/read"}));
        } else if d["id"] == 1 {
            found = Some(d["result"].clone());
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    found
}
