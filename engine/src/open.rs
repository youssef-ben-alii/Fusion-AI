//! "Open my app": try a project in a container, never directly on this PC.
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::params;
use serde_json::{json, Value};

use crate::agents::clean_env;
use crate::places::{fresh_copy, sealed, Sealed};
use crate::steps::launch_schema;
use crate::winproc::NEW_CONSOLE;
use crate::{git, last, strings, text, Engine, Fail, Res, Run};

const LABEL: &str = "fusion.app=1";

#[derive(Clone, Default)]
pub struct App {
    /// starting, ready, none (nothing to open) or failed
    status: &'static str,
    text: String,
    url: String,
}

fn container(run: i64) -> String {
    format!("fusion-app-r{run}")
}

impl Engine {
    pub(crate) fn app_json(&self, run: i64) -> Value {
        let apps = self.apps.lock();
        apps.get(&run).map_or(Value::Null, |a| json!({"status": a.status, "text": a.text, "url": a.url}))
    }

    /// Says how far it is, unless it was closed in the meantime.
    fn set_app(&self, run: i64, status: &'static str, text: &str, url: &str) {
        if let Some(app) = self.apps.lock().get_mut(&run) {
            *app = App { status, text: text.into(), url: url.into() };
        }
        self.touch();
    }

    pub(crate) fn open_app(self: &Arc<Self>, r: &Run) -> Res<()> {
        if !self.tasks(r.id)?.iter().any(|t| t.status == "done") {
            return Err(Fail::msg("Nothing is finished yet. Keep a first part, then open your app."));
        }
        {
            let mut apps = self.apps.lock();
            match apps.get(&r.id) {
                Some(a) if a.status == "starting" => return Ok(()),
                Some(a) if a.status == "ready" => {
                    if !a.url.is_empty() {
                        self.world.show(&a.url);
                    }
                    return Ok(());
                }
                _ => apps.insert(r.id, App { status: "starting", text: "Getting your app ready".into(), ..App::default() }),
            };
        }
        self.touch();
        let (me, r) = (self.clone(), r.clone());
        std::thread::spawn(move || {
            if let Err(e) = me.launch(&r) {
                me.world.call(&["docker", "rm", "-f", &container(r.id)], None, 30);
                match e {
                    Fail::Halt => me.apps.lock().remove(&r.id).map_or((), |_| me.touch()),
                    Fail::Problem(why) => me.set_app(r.id, "failed", &why, ""),
                }
            }
        });
        Ok(())
    }

    /// Closing Fusion or the app ends the start.
    fn still_wanted(&self, run: i64) -> Res<()> {
        let there = self.apps.lock().get(&run).is_some_and(|a| a.status == "starting");
        if there && !self.is_closing() { Ok(()) } else { Err(Fail::Halt) }
    }

    /// How the project is started. An AI reads it once for each version of the project.
    fn how(&self, r: &Run, project: &Path, commit: &str) -> Res<Value> {
        let known: Value = serde_json::from_str(&r.launch).unwrap_or_default();
        if known["commit"] == commit {
            return Ok(known);
        }
        self.set_app(r.id, "starting", "The Planner is looking at how your app starts", "");
        self.event(r.id, None, "info", "The Planner is looking at how the app starts")?;
        let prompt = format!("What the owner asked for:\n{}\n\nHow is this project opened?", r.request);
        let mut a = self.ask(r, None, "launcher", project, &prompt, launch_schema(), false, &[])?;
        let (kind, port) = (text(&a["kind"]), a["port"].as_i64().unwrap_or(0));
        if kind != "none" && text(&a["command"]).trim().is_empty() || kind == "web" && !(1..=65535).contains(&port) {
            return Err(Fail::msg("The AI could not find how this app starts. Try again."));
        }
        a["commit"] = json!(commit);
        self.q("UPDATE runs SET launch=? WHERE id=?", params![a.to_string(), r.id])?;
        Ok(a)
    }

    fn launch(&self, r: &Run) -> Res<()> {
        let (run, project, name) = (r.id, Path::new(&r.project), container(r.id));
        let problem = self.world.docker_problem();
        if !problem.is_empty() {
            return Err(Fail::msg(problem));
        }
        let commit = git(project, &["rev-parse", "--verify", &format!("{}^{{commit}}", r.base)])?;
        let how = self.how(r, project, &commit)?;
        self.still_wanted(run)?;
        let (kind, note) = (text(&how["kind"]), text(&how["note"]));
        if kind == "none" {
            self.set_app(run, "none", &note, "");
            return Ok(());
        }
        self.set_app(run, "starting", "Starting your app", "");
        let wanted = || self.still_wanted(run).is_ok();
        let place = self.data.join("apps").join(format!("r{run}"));
        if kind == "terminal" {
            let script = r#"sh -c "$1"; echo; echo "Your app has ended. Press Enter to close this window."; read _"#;
            let args = self.container(r, &how, &commit, &name, &place, &["--rm", "-it"], script, &wanted)?;
            let mut child = Command::new(&args[0]).args(&args[1..]).env_clear().envs(clean_env(None))
                .creation_flags(NEW_CONSOLE).spawn()?;
            self.set_app(run, "ready", &format!("It is open in its own window. {note}"), "");
            child.wait()?;
            self.apps.lock().remove(&run);
            self.touch();
            return Ok(());
        }
        let port = self.serve(r, &how, &commit, &name, &place, &wanted)?;
        self.still_wanted(run)?;
        let url = format!("http://127.0.0.1:{port}/");
        self.set_app(run, "ready", &note, &url);
        self.world.show(&url);
        Ok(())
    }

    /// The command for a container with a fresh copy of the merged project.
    #[allow(clippy::too_many_arguments)]
    fn container(&self, r: &Run, how: &Value, commit: &str, name: &str, place: &Path, extra: &[&str], script: &str,
        wanted: &dyn Fn() -> bool) -> Res<Vec<String>> {
        let (image, out) = (self.image(r)?, self.folder(r.id)?.join("app.txt"));
        if !self.image_ready(r.id, None, &image, &out, &|| !wanted())? {
            return Err(Fail::Halt);
        }
        self.world.call(&["docker", "rm", "-f", name], None, 30);
        fresh_copy(Path::new(&r.project), commit, place)?;
        let command = text(&how["command"]);
        let start = if r.setup_cmd.is_empty() { command } else { format!("{} && {command}", r.setup_cmd) };
        let memory_gb = self.config()?["test_memory_gb"].as_f64().unwrap_or(2.0);
        let mut all = vec!["--label", LABEL];
        all.extend(extra);
        sealed(Sealed { name, folder: place, image: &image, memory_gb, network: true, extra: &all, script, args: &["sh", &start] })
    }

    /// Start a web app and wait until it answers. Returns its port on this PC; only this PC can reach it.
    fn serve(&self, r: &Run, how: &Value, commit: &str, name: &str, place: &Path, wanted: &dyn Fn() -> bool) -> Res<u16> {
        let port = how["port"].to_string();
        let publish = format!("127.0.0.1::{port}"); // Docker picks a free one
        let args = self.container(r, how, commit, name, place, &["-d", "--publish", &publish], r#"exec sh -c "$1""#, wanted)?;
        let docker: Vec<&str> = std::iter::once("docker").chain(args[1..].iter().map(String::as_str)).collect();
        let (code, said) = self.world.call(&docker, None, 60);
        if code != 0 {
            return Err(Fail::msg(format!("Docker could not start your app: {}", last(&said, 300))));
        }
        let (_, address) = self.world.call(&["docker", "port", name, &format!("{port}/tcp")], None, 30);
        let here: u16 = address.lines().next().and_then(|l| l.rsplit(':').next()).and_then(|p| p.parse().ok()).unwrap_or(0);
        let end = Instant::now() + Duration::from_secs(if r.setup_cmd.is_empty() { 60 } else { 300 });
        while !self.world.answers(here) {
            if !wanted() {
                return Err(Fail::Halt);
            }
            let alive = self.world.call(&["docker", "inspect", "-f", "{{.State.Running}}", name], None, 30).1 == "true";
            if !alive || Instant::now() > end {
                let log = self.world.call(&["docker", "logs", "--tail", "15", name], None, 30).1;
                let why = if alive { "Your app started but does not answer." } else { "Your app stopped right after it started." };
                return Err(Fail::msg(format!("{why}\n{}", last(&log, 500))));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(here)
    }

    /// Pictures of the merged app, saved in the folder where the Designer and the Auditor work.
    pub(crate) fn photograph(&self, r: &Run, place: &Path) -> Res<Vec<PathBuf>> {
        let project = Path::new(&r.project);
        let commit = git(project, &["rev-parse", "--verify", &format!("{}^{{commit}}", r.base)])?;
        let how = self.how(r, project, &commit)?;
        if how["kind"] != "web" {
            return Ok(vec![]);
        }
        let name = format!("fusion-look-r{}", r.id);
        let wanted = || !self.halted(r.id) && self.guard.level() < 2;
        let result = (|| {
            let port = self.serve(r, &how, &commit, &name, &self.data.join("apps").join(format!("look-r{}", r.id)), &wanted)?;
            let mut pages: Vec<String> = strings(&how["pages"]).into_iter().filter(|p| p.starts_with('/')).take(3).collect();
            if pages.is_empty() {
                pages.push("/".into());
            }
            let mut all = vec![];
            for (i, page) in pages.iter().enumerate() {
                let sizes = [("computer", 1280, 1000), ("phone", 390, 844)];
                for (size, width, height) in sizes {
                    self.check(r.id)?;
                    let out = place.join(format!("fusion-picture-{}-{size}.png", i + 1));
                    self.world.picture(&format!("http://127.0.0.1:{port}{page}"), width, height, &out)?;
                    all.push(out);
                }
            }
            Ok(all)
        })();
        self.world.call(&["docker", "rm", "-f", &name], None, 30);
        result
    }

    pub(crate) fn close_app(&self, run: i64) {
        self.apps.lock().remove(&run);
        self.world.call(&["docker", "rm", "-f", &container(run)], None, 30);
        self.touch();
    }

    pub(crate) fn close_all_apps(&self) {
        let open: Vec<i64> = self.apps.lock().keys().copied().collect();
        open.into_iter().for_each(|run| self.close_app(run));
    }

    /// Apps left open if Fusion or the PC stopped suddenly. The label marks what Fusion itself started.
    pub(crate) fn remove_old_apps(&self) {
        let (code, ids) = self.world.call(&["docker", "ps", "-aq", "--filter", &format!("label={LABEL}")], None, 30);
        if code == 0 && self.apps.lock().is_empty() {
            for id in ids.lines().filter(|i| !i.is_empty()) {
                self.world.call(&["docker", "rm", "-f", id], None, 30);
            }
        }
    }
}
