//! Projects, saved ideas, settings, the team, and the GitHub account.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::RwLock;
use rusqlite::params;
use serde_json::{json, Value};

use crate::connect::{self, keys, Connection};
use crate::{agents, git, last, now, text, try_git, Engine, Fail, Res};

/// Name and address written in the versions that Fusion saves.
pub(crate) static SIGNATURE: LazyLock<RwLock<(String, String)>> = LazyLock::new(|| RwLock::new(Default::default()));

const IGNORE: &str = "# Private or rebuilt files that stay out of the saved versions\n.env\n.env.*\n*.pem\n*.key\nnode_modules/\n.venv/\nvenv/\n__pycache__/\ndist/\nbuild/\n";

/// Settings the screen may change, and what each accepts.
fn accepts(key: &str, v: &Value) -> bool {
    let whole = |v: &Value, low: i64, high: i64| v.as_i64().is_some_and(|n| (low..=high).contains(&n));
    let line = |v: &Value| v.as_str().is_some_and(|s| s.len() < 300 && !s.contains(['\n', '\r', '<', '>', '\0']));
    match key {
        "home" => line(v) && v.as_str().is_some_and(|s| s.is_empty() || Path::new(s).is_absolute()),
        "git_name" => line(v),
        "git_email" => line(v) && v.as_str().is_some_and(|s| s.is_empty() || s.contains('@') && !s.contains(' ')),
        "plan_mode" => ["ask", "auto", "audit"].iter().any(|m| v == m),
        "welcomed" | "notifications" | "switch_when_full" => v.is_boolean(),
        "max_calls_per_run" => whole(v, 5, 1000),
        "test_memory_gb" => v.as_f64().is_some_and(|n| (0.5..=16.0).contains(&n)),
        "limits" => whole(&v["idea"], 0, 1_000_000_000) && v["day"].as_object().is_some_and(|d| d.values().all(|n| whole(n, 0, 1_000_000_000))),
        _ => false,
    }
}

/// Test settings that fit the files of a project.
fn guess(p: &Path) -> Value {
    if let Ok(package) = fs::read_to_string(p.join("package.json")) {
        let d: Value = serde_json::from_str(&package).unwrap_or_default();
        let test = if d["scripts"]["test"].is_string() { "npm test" } else { "node --test" };
        let setup = if p.join("package-lock.json").exists() { "npm ci" } else { "npm install" };
        return json!({"image": "node:22-slim", "test_cmd": test, "setup_cmd": setup});
    }
    let setup = if p.join("requirements.txt").exists() { "pip install --target /app/.packages -r requirements.txt" } else { "" };
    let test = if setup.is_empty() { "python -m unittest discover" } else { "PYTHONPATH=/app/.packages python -m unittest discover" };
    json!({"image": "", "test_cmd": test, "setup_cmd": setup})
}

/// `owner/name` in the address of a GitHub repository.
fn repo_of(address: &str) -> Option<String> {
    let (_, rest) = address.trim().split_once("github.com")?;
    let rest = rest.trim_start_matches([':', '/']);
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    (rest.split('/').count() == 2).then(|| rest.to_string())
}

pub(crate) fn holds_secrets(file: &str) -> bool {
    let name = file.trim_matches('"').rsplit('/').next().unwrap_or("").to_lowercase();
    let example = ["example", "sample", "template"].iter().any(|w| name.contains(w));
    !example && (name == ".env" || name.starts_with(".env.") || name.starts_with("id_rsa") || name.starts_with("id_ed25519")
        || [".pem", ".key", ".pfx", ".p12"].iter().any(|e| name.ends_with(e)))
}

fn connections(c: &Value) -> Vec<Connection> {
    c["connections"].as_array().into_iter().flatten().filter_map(|a| serde_json::from_value(a.clone()).ok()).collect()
}

/// Folders that hold far more than one project.
fn too_wide(p: &Path) -> bool {
    let user = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let lower = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let shared = ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos", "OneDrive", "AppData"];
    p.parent().is_none() || user.ancestors().any(|a| lower(a) == lower(p)) || shared.iter().any(|s| lower(&user.join(s)) == lower(p))
}

impl Engine {
    pub(crate) fn sign(&self, c: &Value) {
        *SIGNATURE.write() = (text(&c["git_name"]), text(&c["git_email"]));
    }

    pub(crate) fn home(&self, c: &Value) -> String {
        let chosen = text(&c["home"]);
        if !chosen.is_empty() {
            return chosen;
        }
        let user = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        user.join("Documents").join("Fusion").to_string_lossy().into_owned()
    }

    pub(crate) fn remember_project(&self, path: &str) -> Res<()> {
        self.q("INSERT INTO projects(path,added) VALUES(?,?) ON CONFLICT(path) DO UPDATE SET hidden=0", params![path, now()])?;
        Ok(())
    }

    pub(crate) fn projects_json(&self) -> Res<Vec<Value>> {
        let mut all = self.q("SELECT p.path, p.about, (SELECT request FROM runs WHERE project=p.path ORDER BY id LIMIT 1) first, (SELECT max(id) FROM runs WHERE project=p.path) run,
            (SELECT count(*) FROM runs WHERE project=p.path) ideas FROM projects p WHERE hidden=0 ORDER BY run DESC, added DESC", [])?;
        for p in &mut all {
            let path = PathBuf::from(text(&p["path"]));
            p["name"] = json!(path.file_name().map(|n| n.to_string_lossy().into_owned()));
            p["there"] = json!(path.is_dir());
            if let Some(run) = p["run"].as_i64() {
                p["last"] = self.q("SELECT request,status,note,test_cmd,setup_cmd,image,created FROM runs WHERE id=?", [run])?.pop().into();
            }
        }
        Ok(all)
    }

    /// Everything the menu and the settings can do.
    pub fn manage(&self, what: &str, d: &Value) -> Res<Value> {
        let s = |k: &str| text(&d[k]).trim().to_string();
        let done = || {
            self.touch();
            Ok(json!({}))
        };
        match what {
            "add_project" => self.add_project(s("path").trim_matches('"'), d["prepare"] == true),
            "guess" => Ok(guess(Path::new(&s("path")))),
            "hide_project" => {
                let busy = self.q("SELECT 1 FROM runs WHERE project=? AND status NOT IN ('done','stopped')", [s("path")])?;
                if !busy.is_empty() {
                    return Err(Fail::msg("Work on this project is not over. Stop it first."));
                }
                self.q("UPDATE projects SET hidden=1 WHERE path=?", [s("path")])?;
                done()
            }
            "describe" => {
                self.q("UPDATE projects SET about=? WHERE path=?", params![agents::head(&s("text"), 500), s("path")])?;
                done()
            }
            "add_idea" => {
                if s("text").is_empty() {
                    return Err(Fail::msg("Write the idea first."));
                }
                self.q("INSERT INTO ideas(text,ts) VALUES(?,?)", params![s("text"), now()])?;
                done()
            }
            "delete_idea" => {
                self.q("DELETE FROM ideas WHERE id=?", [d["id"].as_i64()])?;
                done()
            }
            "set" => {
                let changes = d.as_object().filter(|o| !o.is_empty()).ok_or_else(|| Fail::msg("Nothing to change."))?;
                if let Some((k, _)) = changes.iter().find(|(k, v)| !accepts(k, v)) {
                    return Err(Fail::msg(format!("That value is not possible for {}.", k.replace('_', " "))));
                }
                self.change_config(|c| {
                    changes.iter().for_each(|(k, v)| c[k] = v.clone());
                    Ok(())
                })?;
                Ok(json!({}))
            }
            "agent_on" => {
                let role = s("role");
                if !["designer", "auditor"].contains(&role.as_str()) {
                    return Err(Fail::msg("The team cannot work without this agent. You can give its job to another AI."));
                }
                self.change_config(|c| {
                    c["roles"][&role]["on"] = json!(d["on"] == true);
                    Ok(())
                })?;
                Ok(json!({}))
            }
            "save_agent" => self.save_agent(&s("id"), &s("name"), &s("job")),
            "remove_agent" => {
                self.change_config(|c| {
                    if let Some(h) = c["helpers"].as_array_mut() {
                        h.retain(|h| h["id"] != d["id"]);
                    }
                    Ok(())
                })?;
                Ok(json!({}))
            }
            "usage" => {
                self.refresh_usage();
                Ok(json!({}))
            }
            "look_here" => {
                self.look_here();
                Ok(json!({}))
            }
            "check" => Ok(self.what_is_missing()),
            "open_docker" => {
                // …/Docker/Docker/resources/bin/docker.exe
                let near = crate::winproc::which("docker").and_then(|p| p.ancestors().nth(3).map(|d| d.join("Docker Desktop.exe")));
                let usual = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Docker/Docker/Docker Desktop.exe"));
                let exe = near.into_iter().chain(usual).find(|p| p.is_file())
                    .ok_or_else(|| Fail::msg("Docker Desktop was not found. Open it from the Start menu."))?;
                self.world.show(&exe.to_string_lossy().replace('/', "\\"));
                Ok(json!({}))
            }
            "sign_in" => {
                let cmd = self.ai(&s("id"))?.sign_in().ok_or_else(|| Fail::msg("This AI is not installed."))?;
                self.world.console(&cmd.iter().map(String::as_str).collect::<Vec<_>>())?;
                Ok(json!({}))
            }
            "open_ollama" => {
                let exe = crate::winproc::which("ollama").map(|p| p.with_file_name("ollama app.exe")).filter(|p| p.is_file())
                    .ok_or_else(|| Fail::msg("Ollama was not found. Open it from the Start menu."))?;
                self.world.show(&exe.to_string_lossy());
                Ok(json!({}))
            }
            "get_model" => {
                if !["qwen3:4b", "qwen3:8b"].contains(&s("model").as_str()) {
                    return Err(Fail::msg("Unknown model."));
                }
                self.world.console(&["ollama", "pull", &s("model")])?;
                Ok(json!({}))
            }
            "install_ai" => {
                let id = match s("id").as_str() {
                    "git" => "Git.Git",
                    "docker" => "Docker.DockerDesktop",
                    "claude" => "Anthropic.ClaudeCode",
                    "codex" => "OpenAI.Codex",
                    "antigravity" => "Google.AntigravityCLI",
                    "ollama" => "Ollama.Ollama",
                    "lmstudio" => "ElementLabs.LMStudio",
                    _ => return Err(Fail::msg("Unknown AI.")),
                };
                self.world.console(&["winget", "install", "--id", id, "-e", "--source", "winget"])?;
                Ok(json!({}))
            }
            "ai_models" => {
                let key = s("key");
                let address = connect::address(&s("address"))?;
                let found = connect::models(&address, "openai", Some(key.as_str()).filter(|k| !k.is_empty()), Duration::from_secs(30));
                Ok(json!({"address": address, "models": found.map_err(Fail::msg)?}))
            }
            "add_ai" => self.add_ai(&s("name"), &s("address"), &s("key"), &s("model")),
            "remove_ai" => self.remove_ai(&s("id")),
            "github" => Ok(self.github_account()),
            "github_connect" => {
                if self.github_account()["tool"] == true {
                    self.world.console(&["gh", "auth", "login", "--hostname", "github.com", "--git-protocol", "https", "--web",
                        "--scopes", "workflow"])?;
                } else {
                    self.world.console(&["winget", "install", "--id", "GitHub.cli", "-e", "--source", "winget"])?;
                }
                Ok(json!({}))
            }
            "github_repos" => self.github_repos(&s("path")),
            "github_push" => self.github_push(&s("path"), &s("repo"), d["public"] == true),
            _ => Err(Fail::msg("Unknown action.")),
        }
    }

    fn add_project(&self, path: &str, prepare: bool) -> Res<Value> {
        let p = PathBuf::from(path);
        if !p.is_absolute() || !p.is_dir() {
            return Err(Fail::msg("That folder does not exist."));
        }
        if too_wide(&p) {
            return Err(Fail::msg("That folder holds much more than one project. Choose the folder of the project itself."));
        }
        let (inside, top, _) = try_git(&p, &["rev-parse", "--show-toplevel"])?;
        if inside && fs::canonicalize(&top)? != fs::canonicalize(&p)? {
            return Err(Fail::msg(format!("This folder is part of a bigger project. Choose {top} instead.")));
        }
        if !inside || !try_git(&p, &["rev-parse", "--verify", "HEAD"])?.0 {
            if !prepare {
                return Ok(json!({"needs_git": true}));
            }
            if !inside {
                git(&p, &["init", "-q", "-b", "main"])?;
            }
            if !p.join(".gitignore").exists() {
                fs::write(p.join(".gitignore"), IGNORE)?;
            }
            git(&p, &["add", "-A"])?;
            git(&p, &["commit", "-q", "--allow-empty", "-m", "Before Fusion"])?;
        }
        let full = std::path::absolute(&p)?.to_string_lossy().into_owned();
        self.remember_project(&full)?;
        self.touch();
        Ok(json!({"path": full}))
    }

    fn save_agent(&self, id: &str, name: &str, job: &str) -> Res<Value> {
        if name.is_empty() || name.chars().count() > 30 || job.is_empty() || job.len() > 4000 {
            return Err(Fail::msg("Give the agent a short name, and say what it must look at."));
        }
        self.change_config(|c| {
            let new = json!({"ai": "claude", "model": "sonnet", "effort": "medium"});
            let helpers = c["helpers"].as_array_mut().ok_or_else(|| Fail::msg("The settings are damaged."))?;
            if let Some(h) = helpers.iter_mut().find(|h| h["id"] == id) {
                h["name"] = json!(name);
                h["job"] = json!(job);
                return Ok(());
            }
            if helpers.len() >= 4 {
                return Err(Fail::msg("Four extra agents are the most. Each one reads every part, which uses tokens."));
            }
            let next = helpers.iter().filter_map(|h| text(&h["id"]).strip_prefix("helper").and_then(|n| n.parse::<u32>().ok())).max();
            let mut h = new;
            h["id"] = json!(format!("helper{}", next.unwrap_or(0) + 1));
            h["name"] = json!(name);
            h["job"] = json!(job);
            helpers.push(h);
            Ok(())
        })?;
        Ok(json!({}))
    }

    /// Everything Fusion needs on this PC, for the first start. Slow: it starts each program.
    fn what_is_missing(&self) -> Value {
        self.look_here();
        std::thread::scope(|t| {
            let git = t.spawn(|| self.world.call(&["git", "--version"], None, 20).0 == 0);
            let docker = t.spawn(|| self.world.docker_problem());
            let ais: Vec<_> = self.fixed.iter()
                .map(|(id, ai)| (id, t.spawn(move || if ai.problem().is_empty() { ai.signed_in() } else { None }))).collect();
            let signed: serde_json::Map<String, Value> = ais.into_iter().map(|(id, a)| (id.clone(), json!(a.join().ok().flatten()))).collect();
            json!({"git": git.join().unwrap_or(false), "docker": docker.join().unwrap_or_default(), "signed": signed})
        })
    }

    // --- AIs with an address -----------------------------------------------------------------
    /// The built-in AIs, and the connected ones as they are now.
    pub(crate) fn team_up(&self, c: &Value) {
        let here = self.here.lock();
        let mut all = self.fixed.clone();
        for mut ai in connections(c) {
            if ai.local {
                match here.iter().find(|h| h.id == ai.id) {
                    Some(now) => ai.problem = now.problem.clone(),
                    None => ai.problem = format!("{} was not looked for yet.", ai.name),
                }
            }
            all.push((ai.id.clone(), std::sync::Arc::new(ai)));
        }
        *self.ais.write() = all;
    }

    /// Look for AIs on this PC. The ones that are ready join the list by themselves.
    pub(crate) fn look_here(&self) {
        let found = self.world.local_ais();
        let ready: Vec<Connection> = found.iter().filter(|f| f.problem.is_empty()).cloned().collect();
        *self.here.lock() = found;
        let Ok(c) = self.config() else { return };
        let mut all = connections(&c);
        for r in ready {
            match all.iter_mut().find(|a| a.id == r.id) {
                Some(old) => *old = r,
                None => all.push(r),
            }
        }
        if json!(all) == c["connections"] {
            self.team_up(&c);
            self.touch();
        } else {
            let _ = self.change_config(|c| {
                c["connections"] = json!(all);
                Ok(())
            });
        }
    }

    pub(crate) fn connections_json(&self, c: &Value) -> Value {
        let here: Vec<Value> = self.here.lock().iter()
            .map(|h| json!({"id": h.id, "name": h.name, "problem": h.problem, "models": h.models})).collect();
        json!({"list": c["connections"], "here": here})
    }

    /// Connect any AI by its address, after a tiny real test. The key goes to Windows, never into a file.
    fn add_ai(&self, name: &str, address: &str, key: &str, model: &str) -> Res<Value> {
        let clean = |s: &str| !s.chars().any(|c| c.is_control() || "<>\"".contains(c));
        if name.is_empty() || name.chars().count() > 30 || !clean(name) {
            return Err(Fail::msg("Give this AI a short name."));
        }
        if model.is_empty() || model.len() > 200 || !clean(model) || key.len() > 2000 || !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err(Fail::msg("Choose a model, and check that the key was copied without spaces."));
        }
        let address = connect::address(address)?;
        let id: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let id = id.trim_matches('-').to_string();
        let taken = |id: &str| id.is_empty() || ["ollama", "lmstudio"].contains(&id) || self.ai(id).is_ok();
        if taken(&id) {
            return Err(Fail::msg("Another AI already has this name. Choose a different one."));
        }
        let secret = Some(key).filter(|k| !k.is_empty());
        connect::test(&address, "openai", model, secret).map_err(Fail::msg)?;
        let mut models = connect::models(&address, "openai", secret, Duration::from_secs(30)).unwrap_or_default();
        models.retain(|m| m != model);
        models.insert(0, model.to_string());
        if secret.is_some_and(|k| !keys::save(&address, k)) {
            return Err(Fail::msg("Windows could not keep the key, so nothing was added."));
        }
        let new = Connection { id: id.clone(), name: name.into(), address, kind: "openai".into(), models, key: secret.is_some(), ..Default::default() };
        self.change_config(|c| {
            let mut all = connections(c);
            all.push(new);
            c["connections"] = json!(all);
            Ok(())
        })?;
        Ok(json!({"id": id}))
    }

    fn remove_ai(&self, id: &str) -> Res<Value> {
        self.change_config(|c| {
            let roles = c["roles"].as_object().into_iter().flatten().map(|r| r.1);
            if roles.chain(c["helpers"].as_array().into_iter().flatten()).any(|r| r["ai"] == id) {
                return Err(Fail::msg("This AI still has a job in your team. Give that job to another AI first."));
            }
            let (gone, kept): (Vec<_>, Vec<_>) = connections(c).into_iter().partition(|a| a.id == id);
            for g in gone.iter().filter(|g| g.key && !kept.iter().any(|k| k.address == g.address)) {
                keys::forget(&g.address);
            }
            c["connections"] = json!(kept);
            Ok(())
        })?;
        Ok(json!({}))
    }

    /// What an agent is told to be.
    pub(crate) fn instructions(&self, c: &Value, role: &str) -> String {
        let job = c["helpers"].as_array().into_iter().flatten().find(|h| h["id"] == role).map(|h| text(&h["job"]));
        format!("{}{}", agents::instructions(role), job.unwrap_or_default())
    }

    pub(crate) fn on(&self, c: &Value, role: &str) -> bool {
        c["roles"][role]["on"] != false && c["roles"][role].is_object()
    }

    // --- GitHub ------------------------------------------------------------------------------
    fn github_account(&self) -> Value {
        let (code, _) = self.world.call(&["gh", "--version"], None, 20);
        let (signed, name) = if code == 0 { self.world.call(&["gh", "api", "user", "--jq", ".login"], None, 20) } else { (1, String::new()) };
        json!({"tool": code == 0, "account": if signed == 0 { name } else { String::new() }})
    }

    fn github_project(&self, path: &str) -> Res<PathBuf> {
        let project = PathBuf::from(path);
        if self.q("SELECT 1 FROM projects WHERE path=?", [path])?.is_empty() || !project.is_dir() {
            return Err(Fail::msg("That project is not in your list."));
        }
        if self.github_account()["account"] == "" {
            return Err(Fail::msg("Connect your GitHub account in Settings first."));
        }
        Ok(project)
    }

    /// The repositories the owner can choose, and the one this project is linked to.
    fn github_repos(&self, path: &str) -> Res<Value> {
        let project = self.github_project(path)?;
        let ask = ["gh", "repo", "list", "--limit", "200", "--no-archived", "--json", "nameWithOwner,visibility,isEmpty"];
        let (code, out) = self.world.call(&ask, None, 60);
        let repos: Value = serde_json::from_str(&out).ok().filter(|_| code == 0)
            .ok_or_else(|| Fail::msg(format!("GitHub did not give your repositories: {}", last(&out, 300))))?;
        let (has, address, _) = try_git(&project, &["remote", "get-url", "origin"])?;
        Ok(json!({"repos": repos, "linked": if has { repo_of(&address) } else { None }}))
    }

    /// Send the saved versions of a project to a repository: one that exists (`owner/name`), or a new one (`name`).
    /// Only when the owner asks. It never replaces what is already there.
    fn github_push(&self, path: &str, repo: &str, public: bool) -> Res<Value> {
        let project = self.github_project(path)?;
        let plain = |s: &str| !s.is_empty() && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        let parts: Vec<&str> = repo.split('/').collect();
        if parts.len() > 2 || !parts.iter().all(|p| plain(p)) {
            return Err(Fail::msg("Use only letters, numbers, - and _ in the name of the repository."));
        }
        let (on_branch, branch, _) = try_git(&project, &["symbolic-ref", "--short", "HEAD"])?;
        if !on_branch {
            return Err(Fail::msg("This project is not on a branch, so there is nothing clear to send."));
        }
        // Old versions are sent too, so a password that was deleted later still counts.
        let files = git(&project, &["-c", "core.quotePath=false", "log", "--format=", "--name-only", "HEAD"])?;
        let mut private: Vec<&str> = files.lines().filter(|f| holds_secrets(f)).collect();
        private.sort_unstable();
        private.dedup();
        if !private.is_empty() {
            return Err(Fail::msg(format!("Nothing was sent. These files usually hold passwords or keys and are in the saved versions: {}.",
                private.into_iter().take(5).collect::<Vec<_>>().join(", "))));
        }
        let full = if parts.len() == 2 {
            repo.to_string()
        } else {
            let (code, out) = self.world.call(&["gh", "repo", "create", repo, if public { "--public" } else { "--private" }], None, 60);
            if code != 0 {
                return Err(Fail::msg(format!("GitHub could not create it: {}", last(&out, 300))));
            }
            out.lines().rev().find_map(repo_of).ok_or_else(|| Fail::msg("GitHub created it but gave no address. Open this page again and choose it in the list."))?
        };
        let url = format!("https://github.com/{full}.git");
        // The account connected in Fusion, not another one that Windows may remember.
        let gh = crate::winproc::which("gh").map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_else(|| "gh".into());
        let helper = format!("credential.helper=!'{gh}' auth git-credential");
        let target = format!("HEAD:refs/heads/{branch}");
        let push = ["git", "-c", "core.hooksPath=/dev/null", "-c", "credential.helper=", "-c", &helper, "push", &url, &target];
        let (code, out) = self.world.call(&push, Some(&project), 300);
        if code != 0 {
            let other = ["fetch first", "non-fast-forward", "unrelated"].iter().any(|w| out.contains(w));
            return Err(Fail::msg(if other {
                format!("Nothing was sent: {full} already has other work in \"{branch}\", and Fusion never replaces it. Choose an empty repository or a new one.")
            } else {
                format!("GitHub refused: {}", last(&out, 300))
            }));
        }
        if !try_git(&project, &["remote", "get-url", "origin"])?.0 {
            git(&project, &["remote", "add", "origin", &url])?;
        }
        Ok(json!({"repo": full, "branch": branch}))
    }
}
