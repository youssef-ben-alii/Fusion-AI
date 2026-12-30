//! The universal connector: any AI that speaks the usual web format (OpenAI's, or Ollama's own), on this PC or online.
//! Such an AI only answers messages. So Fusion gives it a few file tools and runs the conversation, in a small
//! program of its own (`worker`) that ends with the job like every other AI.
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::agents::{head, Ai, Answer, Ask};
use crate::manage::holds_secrets;
use crate::winproc::which;
use crate::{Fail, Res};

pub const OLLAMA: &str = "http://127.0.0.1:11434";
pub const LMSTUDIO: &str = "http://127.0.0.1:1234/v1";
/// Ollama cuts long texts without a word unless it is told how much to keep. This fits a common graphics card.
const OLLAMA_ROOM: usize = 16384;
const TURNS: usize = 60;
/// The program that runs the conversation: Fusion itself. The tests use another one.
pub static WORKER: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Connection {
    pub id: String,
    pub name: String,
    pub address: String,
    /// "ollama" or "openai"
    pub kind: String,
    pub models: Vec<String>,
    /// Found on this PC by Fusion itself.
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub key: bool,
    /// Why it cannot be used now, or "".
    #[serde(skip)]
    pub problem: String,
}

#[derive(Serialize, Deserialize)]
struct Work {
    address: String,
    kind: String,
    model: String,
    key: bool,
    instructions: String,
    schema: Value,
    can_write: bool,
}

impl Ai for Connection {
    fn name(&self) -> Option<String> {
        Some(self.name.clone())
    }

    fn models(&self) -> Vec<String> {
        self.models.clone()
    }

    fn problem(&self) -> String {
        self.problem.clone()
    }

    /// The owner chooses its jobs. It never takes over by itself: it may be weaker, cost money, or send code elsewhere.
    fn backup(&self) -> bool {
        false
    }

    fn prompt(&self, _: &str, text: &str) -> String {
        text.into()
    }

    fn command(&self, a: &Ask) -> Res<Vec<String>> {
        let work = Work {
            address: self.address.clone(),
            kind: self.kind.clone(),
            model: a.choice.model.clone(),
            key: self.key,
            instructions: a.instructions.into(),
            schema: a.schema.clone(),
            can_write: a.can_write,
        };
        let file = std::path::absolute(format!("{}.work.json", a.base))?;
        fs::write(&file, serde_json::to_string(&work)?)?;
        let me = WORKER.get().cloned().map_or_else(std::env::current_exe, Ok)?;
        Ok([me, "--work".into(), file].iter().map(|p| p.to_string_lossy().into_owned()).collect())
    }

    fn parse(&self, text: &str) -> Res<Answer> {
        let d = text.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok().filter(|d| d["fusion"].is_string()))
            .ok_or_else(|| Fail::msg(format!("{} gave no answer. {}", self.name, head(text.trim(), 300))))?;
        if d["fusion"] != "ok" {
            return Err(Fail::msg(format!("{}: {}", self.name, head(d["why"].as_str().unwrap_or("no answer"), 400))));
        }
        let n = |k: &str| d[k].as_i64().unwrap_or(0);
        Ok(Answer { value: d["value"].clone(), tokens_in: n("in"), tokens_out: n("out") })
    }
}

// --- talking to the AI ---------------------------------------------------------------------
fn http(url: &str, key: Option<&str>, body: Option<&Value>, wait: Duration) -> Result<(u16, String), String> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    // No redirects: the key and the code go to the address the owner gave, and nowhere else.
    let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).http_status_as_error(false).max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(10).min(wait))).timeout_global(Some(wait)).build().into();
    let bearer = key.map(|k| format!("Bearer {k}"));
    let answer = match body {
        Some(b) => {
            let mut r = agent.post(url).header("Content-Type", "application/json");
            if let Some(b) = &bearer {
                r = r.header("Authorization", b);
            }
            r.send(b.to_string())
        }
        None => {
            let mut r = agent.get(url);
            if let Some(b) = &bearer {
                r = r.header("Authorization", b);
            }
            r.call()
        }
    };
    let mut answer = answer.map_err(|e| format!("It could not be reached ({e})."))?;
    let status = answer.status().as_u16();
    let text = answer.body_mut().with_config().limit(30_000_000).read_to_string().map_err(|e| format!("Its answer was cut ({e})."))?;
    Ok((status, text))
}

fn fetch(url: &str, key: Option<&str>, body: Option<&Value>, wait: Duration) -> Result<Value, String> {
    let (status, text) = http(url, key, body, wait)?;
    let d: Value = serde_json::from_str(&text).unwrap_or_default();
    if status == 200 {
        return if d.is_null() { Err("There is no AI at this address.".into()) } else { Ok(d) };
    }
    let e = &d["error"];
    let said = e["message"].as_str().or(e.as_str()).or(d["message"].as_str()).unwrap_or(&text).trim().to_string();
    // The key must not come back in a message.
    let said = head(&key.map_or(said.clone(), |k| said.replace(k, "(key)")), 300);
    Err(match status {
        401 | 403 => format!("The key was refused. {said}"),
        402 => format!("This account is out of credits. {said}"),
        404 => format!("Nothing was found there. Check the address and the model. {said}"),
        429 => format!("Too many requests or no quota left (429). {said}"),
        _ => format!("Error {status}. {said}"),
    })
}

struct Said {
    message: Value,
    calls: Vec<(String, String, Value)>, // id, tool, arguments
    text: String,
    tokens: (i64, i64),
}

fn talk(address: &str, kind: &str, model: &str, key: Option<&str>, messages: &[Value], tools: &Value, wait: Duration) -> Result<Said, String> {
    let ollama = kind == "ollama";
    let mut body = json!({"model": model, "messages": messages, "tools": tools, "stream": false});
    if ollama {
        body["options"] = json!({"num_ctx": OLLAMA_ROOM, "temperature": 0.2});
    }
    let d = fetch(&format!("{address}{}", if ollama { "/api/chat" } else { "/chat/completions" }), key, Some(&body), wait)?;
    let m = if ollama { &d["message"] } else { &d["choices"][0]["message"] };
    if !m.is_object() {
        return Err("It answered in a format that Fusion does not know.".into());
    }
    // Only what the format allows: some services refuse their own extra fields.
    let mut message = json!({"role": "assistant", "content": m["content"].as_str().unwrap_or("")});
    for k in ["tool_calls", "reasoning_content"] {
        if m[k].as_array().is_some_and(|a| !a.is_empty()) || m[k].is_string() {
            message[k] = m[k].clone();
        }
    }
    let calls = m["tool_calls"].as_array().into_iter().flatten().map(|c| {
        let a = &c["function"]["arguments"];
        let a = a.as_str().map_or(a.clone(), |s| serde_json::from_str(s).unwrap_or_default());
        (c["id"].as_str().unwrap_or("").into(), c["function"]["name"].as_str().unwrap_or("").into(), a)
    }).collect();
    let u = |k: &str| if ollama { &d[k] } else { &d["usage"][k] }.as_i64().unwrap_or(0);
    let tokens = if ollama { (u("prompt_eval_count"), u("eval_count")) } else { (u("prompt_tokens"), u("completion_tokens")) };
    Ok(Said { text: m["content"].as_str().unwrap_or("").into(), message, calls, tokens })
}

/// The AIs behind an address, the ones that can talk only.
pub fn models(address: &str, kind: &str, key: Option<&str>, wait: Duration) -> Result<Vec<String>, String> {
    let list = |d: &Value, all: &str, one: &str| -> Vec<String> {
        d[all].as_array().into_iter().flatten().filter_map(|m| m[one].as_str().map(str::to_string)).collect()
    };
    if kind == "ollama" {
        let d = fetch(&format!("{address}/api/tags"), None, None, wait)?;
        let able = |m: &Value| m["capabilities"].as_array().is_none_or(|c| c.iter().any(|c| c == "tools"));
        let some: Vec<Value> = d["models"].as_array().into_iter().flatten().filter(|m| able(m)).cloned().collect();
        return Ok(list(&json!({"models": some}), "models", "name"));
    }
    let d = fetch(&format!("{address}/models"), key, None, wait)?;
    let mut all = list(&d, "data", "id");
    all.retain(|m| !["embed", "whisper", "tts", "moderation", "dall-e", "image"].iter().any(|w| m.to_lowercase().contains(w)));
    all.sort();
    if all.is_empty() { Err("It has no model to offer.".into()) } else { Ok(all) }
}

/// One tiny real job, to know that the key, the model and its use of tools all work.
pub fn test(address: &str, kind: &str, model: &str, key: Option<&str>) -> Result<(), String> {
    let ask = [json!({"role": "user", "content": "This is a test. Call the tool \"ready\" now, with word = \"yes\"."})];
    let tools = json!([tool("ready", "Say that you are ready.", json!({"word": {"type": "string"}}), &["word"])]);
    let said = talk(address, kind, model, key, &ask, &tools, Duration::from_secs(120))?;
    if said.calls.iter().any(|c| c.1 == "ready") {
        return Ok(());
    }
    Err("This model answers, but it cannot use tools, so it could not work with your files. Choose another model.".into())
}

/// `https`, or this PC or home network. Returns the address without its end.
pub fn address(given: &str) -> Res<String> {
    let a = given.trim().trim_end_matches('/');
    let a = a.strip_suffix("/chat/completions").unwrap_or(a);
    let refuse = |why: &str| Err(Fail::msg(why));
    let Some((scheme, rest)) = a.split_once("://") else { return refuse("The address must start with https://") };
    if a.len() > 200 || a.contains(['?', '#', '@', '\\', '"', '<', '>', ' ']) || a.chars().any(char::is_control) {
        return refuse("That address cannot be used. Write only the address, without a key.");
    }
    let host = rest.split('/').next().unwrap_or("");
    let host = host.split_once(':').map_or(host, |h| h.0);
    let near = host == "localhost" || host.parse::<std::net::Ipv4Addr>().is_ok_and(|i| i.is_loopback() || i.is_private());
    match scheme {
        "https" if !host.is_empty() => Ok(a.into()),
        "http" if near => Ok(a.into()),
        "http" => refuse("Online, only https:// is safe: with http://, others could read your key and your code."),
        _ => refuse("The address must start with https://"),
    }
}

/// Is there a program behind this address of this PC? Quick, also when there is none.
fn open(address: &str) -> bool {
    let place = address.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("");
    place.parse().is_ok_and(|p| std::net::TcpStream::connect_timeout(&p, Duration::from_millis(300)).is_ok())
}

/// The AIs on this PC that work without an account.
pub fn on_this_pc() -> Vec<Connection> {
    crate::winproc::refresh_path(); // something may have been installed since
    let local = |id: &str, name: &str, address: &str, kind: &str, installed: bool| {
        let mut c = Connection { id: id.into(), name: name.into(), address: address.into(), kind: kind.into(), local: true, ..Default::default() };
        if !open(address) {
            c.problem = format!("{name} is {}.", if installed { "not open" } else { "not installed" });
            return c;
        }
        match models(address, kind, None, Duration::from_secs(5)) {
            Ok(m) => c.models = m,
            Err(_) => c.problem = format!("{name} does not answer."),
        }
        if c.models.is_empty() && c.problem.is_empty() {
            c.problem = format!("{name} has no model that can work with files yet.");
        }
        c
    };
    let user = |v: &str| PathBuf::from(std::env::var_os(v).unwrap_or_default());
    let studio = user("LOCALAPPDATA").join("Programs/LM Studio").is_dir() || user("USERPROFILE").join(".lmstudio").is_dir();
    vec![local("ollama", "Ollama", OLLAMA, "ollama", which("ollama").is_some()), local("lmstudio", "LM Studio", LMSTUDIO, "openai", studio)]
}

// --- keys, in the Windows Credential Manager ------------------------------------------------
/// Each key belongs to one address, so it can never be sent to another one.
pub mod keys {
    use std::ptr::null_mut;
    use windows_sys::Win32::Security::Credentials::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn name(address: &str) -> Vec<u16> {
        wide(&format!("Fusion AI key {address}"))
    }

    pub fn save(address: &str, key: &str) -> bool {
        let (mut target, mut user, mut blob) = (name(address), wide("Fusion"), key.as_bytes().to_vec());
        unsafe {
            let mut c: CREDENTIALW = std::mem::zeroed();
            c.Type = CRED_TYPE_GENERIC;
            c.TargetName = target.as_mut_ptr();
            c.UserName = user.as_mut_ptr();
            c.CredentialBlobSize = blob.len() as u32;
            c.CredentialBlob = blob.as_mut_ptr();
            c.Persist = CRED_PERSIST_LOCAL_MACHINE;
            CredWriteW(&c, 0) != 0
        }
    }

    pub fn read(address: &str) -> Option<String> {
        unsafe {
            let mut c: *mut CREDENTIALW = null_mut();
            if CredReadW(name(address).as_ptr(), CRED_TYPE_GENERIC, 0, &mut c) == 0 {
                return None;
            }
            let bytes = std::slice::from_raw_parts((*c).CredentialBlob, (*c).CredentialBlobSize as usize).to_vec();
            CredFree(c as _);
            String::from_utf8(bytes).ok()
        }
    }

    pub fn forget(address: &str) {
        unsafe { CredDeleteW(name(address).as_ptr(), CRED_TYPE_GENERIC, 0) };
    }
}

// --- the file tools ------------------------------------------------------------------------
fn tool(name: &str, what: &str, props: Value, required: &[&str]) -> Value {
    json!({"type": "function", "function": {"name": name, "description": what,
        "parameters": {"type": "object", "properties": props, "required": required}}})
}

fn tools(schema: &Value, can_write: bool) -> Value {
    let s = |d: &str| json!({"type": "string", "description": d});
    let mut all = vec![
        tool("list_files", "List the files of the project.", json!({"path": s("Folder, \".\" for all")}), &[]),
        tool("read_file", "Read a text file, with 400 lines at most.", json!({"path": s("File"),
            "from_line": {"type": "integer", "description": "First line, 1 if left out"}}), &["path"]),
        tool("search", "Find the lines that contain a text, in all files.", json!({"text": s("Exact text, not a pattern")}), &["text"]),
    ];
    if can_write {
        all.push(tool("write_file", "Create a file, or replace all of it.", json!({"path": s("File"), "content": s("The whole new content")}), &["path", "content"]));
        all.push(tool("edit_file", "Replace one piece of a file. The old text must be in the file exactly once.",
            json!({"path": s("File"), "old": s("Exact text to replace"), "new": s("New text")}), &["path", "old", "new"]));
    }
    all.push(json!({"type": "function", "function": {"name": "answer", "description": "Give your final answer. Call it once, when all the work is done.",
        "parameters": schema}}));
    all.into()
}

/// A path inside the project, or why not. Git's own data, links that lead outside and files with passwords stay closed.
pub fn inside(root: &Path, given: &str) -> Result<PathBuf, String> {
    let given = given.trim().replace('\\', "/");
    let relative = given.strip_prefix(&(root.to_string_lossy().replace('\\', "/") + "/")).unwrap_or(&given).trim_start_matches("./");
    let mut path = root.to_path_buf();
    for c in Path::new(relative.trim_end_matches('/')).components() {
        let name = match c {
            Component::Normal(n) => n.to_string_lossy().into_owned(),
            Component::CurDir => continue,
            _ => return Err("Use paths inside the project only, like src/app.py.".into()),
        };
        // Windows has other spellings for the same name: "GIT~1", ".git.", "file:stream".
        if name.eq_ignore_ascii_case(".git") || name.contains([':', '~']) || name.ends_with(['.', ' ']) || holds_secrets(&name) {
            return Err(format!("\"{name}\" is closed to you."));
        }
        path.push(name);
    }
    let real = |p: &Path| fs::canonicalize(p).map_err(|e| e.to_string());
    let there = path.ancestors().find(|p| p.symlink_metadata().is_ok()).unwrap_or(root);
    if !real(there)?.starts_with(real(root)?) {
        return Err("That leads out of the project.".into());
    }
    Ok(path)
}

fn walk(root: &Path, folder: &Path, all: &mut Vec<String>) {
    let mut here: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().collect();
    here.sort_by_key(|e| e.file_name());
    for e in here {
        let name = e.file_name().to_string_lossy().into_owned();
        let skip = [".git", "node_modules", "target", ".venv", "venv", "__pycache__", "dist", "build", ".packages"];
        let Ok(kind) = e.file_type() else { continue };
        if all.len() >= 2000 || kind.is_symlink() || skip.contains(&name.as_str()) || holds_secrets(&name) {
            continue;
        }
        if kind.is_dir() {
            walk(root, &e.path(), all);
        } else if let Ok(p) = e.path().strip_prefix(root) {
            all.push(p.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn text_file(path: &Path) -> Result<String, String> {
    let mut bytes = vec![];
    let file = fs::File::open(path).map_err(|_| "There is no such file.".to_string())?;
    file.take(2_000_000).read_to_end(&mut bytes).map_err(|_| "That is not a file.".to_string())?;
    String::from_utf8(bytes).map_err(|_| "This is not a text file, so you cannot read it.".into())
}

/// `known`: files it read or wrote. A small model may otherwise replace a file it never looked at, and lose what was in it.
fn use_tool(root: &Path, name: &str, a: &Value, can_write: bool, known: &mut HashSet<PathBuf>) -> Result<String, String> {
    let s = |k: &str| a[k].as_str().ok_or_else(|| format!("\"{k}\" is missing."));
    let number = |k: &str| a[k].as_u64().or(a[k].as_str().and_then(|s| s.parse().ok()));
    let save = |path: &Path, text: &str| {
        path.parent().map(fs::create_dir_all).transpose().and_then(|_| fs::write(path, text)).map_err(|e| e.to_string())
    };
    match name {
        "list_files" => {
            let mut all = vec![];
            walk(root, &inside(root, a["path"].as_str().unwrap_or("."))?, &mut all);
            let more = if all.len() > 400 { format!("\n… and {} more. Give a folder.", all.len() - 400) } else { String::new() };
            Ok(if all.is_empty() { "No files.".into() } else { all[..all.len().min(400)].join("\n") + &more })
        }
        "read_file" => {
            let path = inside(root, s("path")?)?;
            let text = text_file(&path)?;
            known.insert(path);
            let lines: Vec<&str> = text.lines().collect();
            let from = (number("from_line").unwrap_or(1).max(1) as usize - 1).min(lines.len());
            let to = (from + 400).min(lines.len());
            let part = head(&lines[from..to].join("\n"), 24_000);
            let more = if to < lines.len() { format!("\n(lines {} to {to} of {})", from + 1, lines.len()) } else { String::new() };
            Ok(if text.is_empty() { "(empty file)".into() } else { part + &more })
        }
        "search" => {
            let what = s("text")?.to_lowercase();
            let (mut files, mut found) = (vec![], vec![]);
            walk(root, root, &mut files);
            for f in files {
                let Ok(text) = text_file(&root.join(&f)) else { continue };
                found.extend(text.lines().enumerate().filter(|(_, l)| l.to_lowercase().contains(&what))
                    .map(|(i, l)| format!("{f}:{}: {}", i + 1, head(l.trim(), 200))));
                if found.len() >= 60 {
                    break;
                }
            }
            found.truncate(60);
            Ok(if found.is_empty() { "Nothing found.".into() } else { found.join("\n") })
        }
        "write_file" if can_write => {
            let (path, text) = (inside(root, s("path")?)?, s("content")?);
            if path.exists() && !known.contains(&path) {
                return Err("This file already exists. Read it first. To change a part of it, use edit_file; write_file replaces everything.".into());
            }
            save(&path, text)?;
            known.insert(path);
            Ok("Saved.".into())
        }
        "edit_file" if can_write => {
            let (path, old, new) = (inside(root, s("path")?)?, s("old")?, s("new")?);
            let text = text_file(&path)?;
            // Windows line ends stay, but the AI does not see them.
            let windows = text.contains("\r\n");
            let text = text.replace("\r\n", "\n");
            match if old.is_empty() { 0 } else { text.matches(old).count() } {
                1 => {
                    let done = text.replacen(old, new, 1);
                    save(&path, &if windows { done.replace('\n', "\r\n") } else { done })?;
                    Ok("Saved.".into())
                }
                0 => Err("The old text is not in the file. Read the file again and copy it exactly.".into()),
                n => Err(format!("The old text is in the file {n} times. Give a longer piece.")),
            }
        }
        _ => Err(format!("There is no tool \"{name}\" for you.")),
    }
}

/// The answer in the shape that was asked for, or what is wrong with it. Small models often write "50" for 50.
pub fn fit(schema: &Value, v: &Value) -> Result<Value, String> {
    let said = v.as_str().map(str::trim);
    match schema["type"].as_str().unwrap_or("") {
        "object" => {
            let from = if v.is_object() { v.clone() } else { said.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default() };
            if !from.is_object() {
                return Err("an object is needed".into());
            }
            let mut all = Map::new();
            for (k, s) in schema["properties"].as_object().into_iter().flatten() {
                all.insert(k.clone(), fit(s, &from[k]).map_err(|e| format!("{k}: {e}"))?);
            }
            Ok(all.into())
        }
        "array" => {
            let from = if v.is_array() { v.clone() } else { said.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default() };
            let items = from.as_array().ok_or("a list is needed")?;
            items.iter().map(|i| fit(&schema["items"], i)).collect::<Result<Vec<_>, _>>().map(Value::from)
        }
        "integer" => {
            v.as_i64().or(v.as_f64().map(|f| f as i64)).or(said.and_then(|s| s.parse().ok())).map(Value::from).ok_or("a whole number is needed".into())
        }
        "boolean" => match (v, said) {
            (Value::Bool(_), _) => Ok(v.clone()),
            (_, Some("true" | "True")) => Ok(json!(true)),
            (_, Some("false" | "False")) => Ok(json!(false)),
            _ => Err("true or false is needed".into()),
        },
        "string" => {
            let text = v.as_str().ok_or("a text is needed")?;
            let allowed = schema["enum"].as_array();
            if allowed.is_some_and(|e| !e.contains(v)) {
                return Err(format!("it must be one of {}", schema["enum"]));
            }
            Ok(json!(text))
        }
        _ => Ok(v.clone()),
    }
}

/// An answer written as text instead of a call of the tool.
fn written(text: &str) -> Value {
    let (Some(a), Some(b)) = (text.find('{'), text.rfind('}')) else { return Value::Null };
    let d: Value = text.get(a..=b).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
    // {"name": "answer", "arguments": {...}}
    if d["name"] == "answer" && d["arguments"].is_object() { d["arguments"].clone() } else { d }
}

/// Make room by forgetting the oldest things it read. Returns false when it still does not fit.
fn shorten(messages: &mut [Value], room: usize) -> bool {
    let size = |m: &[Value]| m.iter().map(|m| m.to_string().len()).sum::<usize>();
    let last = messages.len().saturating_sub(2);
    for i in 0..last {
        if size(messages) <= room {
            return true;
        }
        if messages[i]["role"] == "tool" && messages[i]["content"].as_str().is_some_and(|c| c.len() > 200) {
            messages[i]["content"] = json!("(removed to make room: use the tool again if you need it)");
        }
    }
    size(messages) <= room
}

fn converse(w: &Work, root: &Path, prompt: &str) -> Result<(Value, i64, i64), String> {
    let key = if w.key { Some(keys::read(&w.address).ok_or("Its key is gone from Windows. Remove this AI in Fusion and add it again.")?) } else { None };
    let tools = tools(&w.schema, w.can_write);
    let system = format!("{}\n\nYou work on the files of a project with your tools only. Paths are relative, like src/app.py. \
        Look at the files you need before you decide. {}Do the work yourself, never ask a question. When everything is done, \
        call the tool \"answer\" once.", w.instructions, if w.can_write { "Save your work with write_file or edit_file: text in your answer changes no file. " } else { "" });
    let mut messages = vec![json!({"role": "system", "content": system}), json!({"role": "user", "content": prompt})];
    // About 3 characters for each token, and a fifth of the room for its own words.
    let room = if w.kind == "ollama" { (OLLAMA_ROOM * 3 * 4 / 5).saturating_sub(tools.to_string().len()) } else { 400_000 };
    let (mut tin, mut tout, mut wrong, mut known) = (0, 0, 0, HashSet::new());
    for _ in 0..TURNS {
        if !shorten(&mut messages, room) {
            return Err("This job is too long for this model. Give the job to a bigger AI.".into());
        }
        let said = talk(&w.address, &w.kind, &w.model, key.as_deref(), &messages, &tools, Duration::from_secs(1800))?;
        (tin, tout) = (tin + said.tokens.0, tout + said.tokens.1);
        messages.push(said.message);
        if said.calls.is_empty() {
            match fit(&w.schema, &written(&said.text)) {
                Ok(v) => return Ok((v, tin, tout)),
                Err(e) => {
                    wrong += 1;
                    if wrong > 3 {
                        return Err(format!("It answered in the wrong format ({e}). This model may be too small for this job."));
                    }
                    messages.push(json!({"role": "user", "content": "Continue with your tools. If all the work is done, call the tool \"answer\" now."}));
                }
            }
            continue;
        }
        for (id, name, args) in said.calls {
            let result = if name == "answer" {
                match fit(&w.schema, &args) {
                    Ok(v) => return Ok((v, tin, tout)),
                    Err(e) => {
                        wrong += 1;
                        if wrong > 3 {
                            return Err(format!("It answered in the wrong format ({e}). This model may be too small for this job."));
                        }
                        format!("Not accepted, {e}. Call \"answer\" again with every field.")
                    }
                }
            } else {
                use_tool(root, &name, &args, w.can_write, &mut known).unwrap_or_else(|e| format!("Error: {e}"))
            };
            let mut m = json!({"role": "tool", "content": result});
            m[if w.kind == "ollama" { "tool_name" } else { "tool_call_id" }] = json!(if w.kind == "ollama" { name } else { id });
            messages.push(m);
        }
    }
    Err(format!("It did not finish in {TURNS} steps. This model may be too small for this job."))
}

/// When this program was started to run one conversation, do that and return true.
pub fn worker() -> bool {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 || args[1] != "--work" {
        return false;
    }
    let result = (|| {
        let w: Work = serde_json::from_slice(&fs::read(&args[2]).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let mut prompt = String::new();
        std::io::stdin().read_to_string(&mut prompt).map_err(|e| e.to_string())?;
        converse(&w, &std::env::current_dir().map_err(|e| e.to_string())?, &prompt)
    })();
    println!("{}", match result {
        Ok((value, tin, tout)) => json!({"fusion": "ok", "value": value, "in": tin, "out": tout}),
        Err(why) => json!({"fusion": "error", "why": why}),
    });
    true
}
