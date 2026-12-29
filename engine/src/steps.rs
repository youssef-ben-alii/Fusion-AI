//! What each step of a task does: ask an AI, run the tests in Docker, merge.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use rusqlite::params;
use serde_json::{json, Map, Value};

use crate::agents::{clean_env, Ask, Choice};
use crate::limits::is_full;
use crate::winproc::{self, which, End, Job_};
use crate::{capped, check_plan, git, is_test, last, now, places, strings, text, try_git, Engine, Fail, Res, Run, Task, STEPS};

pub(crate) fn object(props: Value) -> Value {
    let names: Vec<&String> = props.as_object().unwrap().keys().collect();
    json!({"type": "object", "required": names, "additionalProperties": false, "properties": props})
}

pub(crate) fn score() -> Value {
    json!({"type": "integer", "minimum": 0, "maximum": 100})
}

pub(crate) fn words() -> Value {
    json!({"type": "string"})
}

pub(crate) fn list_of(items: Value) -> Value {
    json!({"type": "array", "items": items})
}

pub fn plan_schema() -> Value {
    object(json!({"tasks": list_of(object(json!({
        "id": words(), "title": words(), "goal": words(), "files": list_of(words()), "depends_on": list_of(words()),
        "done_when": words(), "importance": score()})))}))
}

pub fn launch_schema() -> Value {
    object(json!({"kind": {"type": "string", "enum": ["web", "terminal", "none"]}, "command": words(),
        "port": {"type": "integer"}, "note": words(), "pages": list_of(words())}))
}

fn code_schema() -> Value {
    object(json!({"summary": words(), "test_problem": words(), "importance": score()}))
}

fn tests_schema() -> Value {
    object(json!({"summary": words(), "importance": score()}))
}

fn review_schema() -> Value {
    object(json!({"approved": {"type": "boolean"}, "summary": words(), "fixes": list_of(words()),
        "risks": list_of(words()), "importance": score()}))
}

fn brief(t: &Task) -> String {
    format!("Task: {}\n\n{}\n\nDone when: {}\nExpected files: {}", t.title, t.goal, t.done_when, t.files)
}

/// The task with the look that the Designer set, for those who build or check it.
fn brief_with_look(r: &Run, t: &Task) -> String {
    let look = if r.style.is_empty() { String::new() } else { format!("\n\nLook and feel, the same for every part:\n{}", r.style) };
    brief(t) + &look
}

fn minutes(c: &Value, key: &str, default: f64) -> Duration {
    Duration::from_secs_f64(c[key].as_f64().unwrap_or(default) * 60.0)
}

pub fn read(path: &Path) -> String {
    fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// Everything about one job for an AI, whoever does it.
struct Call<'a> {
    r: &'a Run,
    task: Option<&'a str>,
    role: &'a str,
    cwd: &'a Path,
    prompt: &'a str,
    schema: &'a Value,
    can_write: bool,
    images: &'a [PathBuf],
    opening: bool,
}

impl Engine {
    // --- agents and commands ---------------------------------------------------------------
    /// One call of the AI that has this role. When that AI is full, another one takes the job.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ask(&self, r: &Run, task: Option<&str>, role: &str, cwd: &Path, prompt: &str, schema: Value,
        can_write: bool, images: &[PathBuf]) -> Res<Value> {
        // Opening a finished project: no run has to be going on.
        let opening = role == "launcher";
        if !opening {
            self.check(r.id)?;
        }
        let job = Call { r, task, role, cwd, prompt, schema: &schema, can_write, images, opening };
        for _ in 0..=self.ais().len() {
            let c = self.config()?;
            if !opening {
                self.within_limits(&c, r.id)?;
            }
            let job_role = if opening { "orchestrator" } else { role };
            let choice = {
                let _one = self.db.lock();
                self.who(&c, r.id, task, job_role)?
            };
            let usual = self.choice(&c, job_role)?.ai;
            if usual != choice.ai {
                let why = if self.ai(&usual)?.problem().is_empty() { "has no tokens left for now" } else if self.ai(&usual)?.backup() { "is not installed" } else { "cannot work now" };
                self.event(r.id, task, "info", &format!("{} {why}, so {} does this job", self.name(&usual), self.name(&choice.ai)))?;
            }
            self.agents.fetch_add(1, SeqCst);
            let answer = self.ask_now(&job, &c, &choice);
            self.agents.fetch_sub(1, SeqCst);
            self.touch();
            match answer {
                Err(Fail::Problem(why)) if is_full(&why) => {
                    self.mark_full(&choice.ai, &why);
                    if c["switch_when_full"] == false {
                        return Err(Fail::Problem(why));
                    }
                    if can_write {
                        self.clean(cwd)?; // the next one starts from the same place
                    }
                }
                done => return done,
            }
        }
        Err(Fail::msg("Every AI is full for now. Continue later."))
    }

    fn ask_now(&self, job: &Call, c: &Value, choice: &Choice) -> Res<Value> {
        let (run, role, opening) = (job.r.id, job.role, job.opening);
        let call = self.insert(
            "INSERT INTO calls(run,task,role,ai,model,effort,ts,result) VALUES(?,?,?,?,?,?,?,'running')",
            params![run, job.task, role, choice.ai, choice.model, choice.effort, now()],
        )?;
        self.touch();
        let folder = self.folder(run)?;
        let base = folder.join(format!("{call}-{role}")).to_string_lossy().into_owned();
        // Some AIs may write anywhere in the temp folder, so each gets its own.
        let temp = PathBuf::from(format!("{base}.tmp"));
        let (mut secs, mut peak, mut result, mut tokens) = (0.0, 0, "error", (0, 0));
        let answer = (|| {
            fs::create_dir_all(&temp)?;
            let ai = self.ai(&choice.ai)?;
            let instructions = self.instructions(c, role);
            let (input, out) = (format!("{base}.prompt.txt"), format!("{base}.out.txt"));
            fs::write(&input, ai.prompt(&instructions, job.prompt))?;
            let ask = Ask { instructions: &instructions, choice, schema: job.schema, can_write: job.can_write, base: &base, images: job.images };
            let ran = winproc::run(
                Job_ {
                    cmd: &ai.command(&ask)?,
                    cwd: job.cwd,
                    env: Some(clean_env(Some(&temp))),
                    out: Path::new(&out),
                    input: Some(Path::new(&input)),
                    timeout: minutes(c, "agent_timeout_min", 20.0),
                    memory_gb: None,
                },
                &|| if opening { self.is_closing() } else { self.halted(run) },
            )?;
            (secs, peak) = (ran.seconds, ran.peak_mb);
            match ran.end {
                End::Cancelled => {
                    result = "cancelled";
                    return Err(Fail::Halt);
                }
                End::Timeout => {
                    return Err(Fail::msg(format!("The {role} took more than {} minutes.", c["agent_timeout_min"])))
                }
                End::Exit(_) => {}
            }
            let a = ai.parse(&read(Path::new(&out)))?;
            tokens = (a.tokens_in, a.tokens_out);
            result = "ok";
            Ok(a.value)
        })();
        let _ = fs::remove_dir_all(&temp);
        self.q("UPDATE calls SET seconds=?,peak_mb=?,tokens_in=?,tokens_out=?,result=? WHERE id=?",
            params![secs, peak, tokens.0, tokens.1, result, call])?;
        self.warn(c, run, &choice.ai, tokens.0 + tokens.1)?;
        answer
    }

    /// Each role scores the task; the line uses the average.
    fn score(&self, t: &Task, role: &str, answer: &Value) -> Res<()> {
        let _one = self.db.lock();
        let mut s: Map<String, Value> = serde_json::from_str(&self.task(t.run, &t.id)?.scores)?;
        s.insert(role.into(), json!(capped(&answer["importance"])));
        self.set_task(t.run, &t.id, "scores", &[&Value::Object(s).to_string()])
    }

    /// Run a project command when its turn comes. Returns (passed, end of its output).
    fn command(&self, r: &Run, t: &Task, cmd: &str) -> Res<(bool, String)> {
        let since = now();
        for _ in 0..3 {
            let scores: Map<String, Value> = serde_json::from_str(&self.task(r.id, &t.id)?.scores)?;
            let n: Vec<f64> = scores.values().filter_map(Value::as_f64).collect();
            let average = if n.is_empty() { 50.0 } else { n.iter().sum::<f64>() / n.len() as f64 };
            let place = self.tests.enter(self, r.id, &t.id, average.round() as i64, since)?;
            let result = self.command_now(r, t, cmd);
            self.tests.leave(self, place);
            if let Some(done) = result? {
                return Ok(done);
            }
            self.event(r.id, Some(&t.id), "bad", "Test stopped: this PC was almost out of memory. It goes back in line")?;
        }
        Err(Fail::msg("The test was stopped 3 times because memory ran out. Close some programs, then continue."))
    }

    /// One turn. Returns None if the RAM guard stopped it.
    fn command_now(&self, r: &Run, t: &Task, cmd: &str) -> Res<Option<(bool, String)>> {
        let out = self.folder(r.id)?.join(format!("{}-tests.txt", t.id));
        let (end, peak, secs) = self.in_docker(r, t, cmd, &out)?;
        if end == End::Cancelled {
            self.check(r.id)?;
            return Ok(None);
        }
        let ok = end == End::Exit(0);
        self.insert("INSERT INTO calls(run,task,role,ts,seconds,peak_mb,result) VALUES(?,?,'command',?,?,?,?)",
            params![r.id, t.id, now(), secs, peak, if ok { "ok" } else { "failed" }])?;
        let slow = if end == End::Timeout { "\n(stopped: too slow)" } else { "" };
        Ok(Some((ok, format!("{}{slow}", last(&read(&out), 6000)))))
    }

    /// Download the image the first time. Returns false when it was cancelled.
    pub(crate) fn image_ready(&self, run: i64, task: Option<&str>, image: &str, out: &Path, stop: &dyn Fn() -> bool) -> Res<bool> {
        if self.world.call(&["docker", "image", "inspect", image], None, 30).0 == 0 {
            return Ok(true);
        }
        self.event(run, task, "info", &format!("Downloading the Docker image {image} (first time only)"))?;
        let docker = which("docker").ok_or_else(|| Fail::msg("Docker is not installed."))?;
        let ran = winproc::run(
            Job_ {
                cmd: &[docker.to_string_lossy().into_owned(), "pull".into(), image.into()],
                cwd: &self.data,
                env: Some(clean_env(None)),
                out,
                input: None,
                timeout: Duration::from_secs(1800),
                memory_gb: None,
            },
            stop,
        )?;
        match ran.end {
            End::Cancelled => Ok(false),
            End::Exit(0) => Ok(true),
            _ => Err(Fail::msg(format!("Docker could not download {image}: {}", last(&read(out), 300)))),
        }
    }

    pub(crate) fn image(&self, r: &Run) -> Res<String> {
        // Runs from before Docker was required have none.
        Ok(if r.image.is_empty() { text(&self.config()?["docker_image"]) } else { r.image.clone() })
    }

    /// Setup with network, then the tests without, in containers that see only a copy of the code.
    fn in_docker(&self, r: &Run, t: &Task, cmd: &str, out: &Path) -> Res<(End, i64, f64)> {
        let problem = self.world.docker_problem();
        if !problem.is_empty() {
            return Err(Fail::msg(problem)); // never fall back to this PC
        }
        let (c, image) = (self.config()?, self.image(r)?);
        let stop = || self.guard.level() >= 2 || self.halted(r.id);
        if !self.image_ready(r.id, Some(&t.id), &image, out, &stop)? {
            return Ok((End::Cancelled, 0, 0.0));
        }
        let name = format!("fusion-{}-r{}-{}", std::process::id(), r.id, t.id);
        let folder = self.data.join("boxes").join(format!("r{}-{}", r.id, t.id));
        let gb = c["test_memory_gb"].as_f64().unwrap_or(2.0);
        let result = (|| {
            places::fresh_copy(&self.tree(r.id, &t.id), "HEAD", &folder)?;
            let mut done = (End::Exit(0), 0, 0.0);
            for (command, network) in [(r.setup_cmd.as_str(), true), (cmd, false)] {
                if command.is_empty() {
                    continue;
                }
                let args = self.world.docker_command(&name, &folder, &image, command, gb, network)?;
                let ran = winproc::run(
                    Job_ {
                        cmd: &args,
                        cwd: &folder,
                        env: Some(clean_env(None)),
                        out,
                        input: None,
                        timeout: minutes(&c, "test_timeout_min", 10.0),
                        memory_gb: None,
                    },
                    &stop,
                );
                self.world.call(&["docker", "rm", "-f", &name], None, 30); // stopping the docker command alone leaves it running
                let ran = ran?;
                if ran.end == End::Exit(125) {
                    return Err(Fail::msg(format!("Docker could not start the test: {}", last(&read(out), 300))));
                }
                let (peak, mut text) = places::peak_mb(&read(out));
                if ran.end == End::Exit(137) {
                    text += &format!("\n(stopped: it probably needed more than {gb} GB of memory)");
                }
                fs::write(out, text)?;
                done = (ran.end, peak.unwrap_or(0), ran.seconds);
                if done.0 != End::Exit(0) {
                    break;
                }
            }
            Ok(done)
        })();
        let _ = fs::remove_dir_all(&folder);
        result
    }

    // --- steps -----------------------------------------------------------------------------
    /// Ask the Planner, and once more if the plan cannot work.
    fn draft(&self, r: &Run, prompt: &str) -> Res<Vec<Value>> {
        let mut wrong = "";
        for _ in 0..2 {
            let again = if wrong.is_empty() { String::new() } else { format!("\n\nYour last plan was refused: {wrong}") };
            let a = self.ask(r, None, "orchestrator", Path::new(&r.project), &format!("{prompt}{again}"), plan_schema(), false, &[])?;
            let tasks = a["tasks"].as_array().cloned().unwrap_or_default();
            wrong = check_plan(&tasks);
            if wrong.is_empty() {
                return Ok(tasks);
            }
        }
        Err(Fail::msg(format!("No usable plan: {wrong}")))
    }

    pub(crate) fn plan(&self, run: i64) -> Res<()> {
        self.check(run)?;
        let (r, c) = (self.run(run)?, self.config()?);
        self.event(run, None, "info", "The Planner is making the plan")?;
        let mut prompt =
            format!("Request from the owner:\n{}\n\nTest command used by the engine: {}", r.request, r.test_cmd);
        if !r.wish.is_empty() {
            let old: Value = self.tasks(run)?.iter().map(|t| json!({"id": t.id, "title": t.title, "goal": t.goal})).collect();
            prompt += &format!("\n\nYour previous plan: {old}\nThe owner wants this changed: {}", r.wish);
        }
        let mut tasks = self.draft(&r, &prompt)?;
        self.q("UPDATE runs SET plan_audit='' WHERE id=?", [run])?;
        if r.plan_mode == "audit" && self.on(&c, "auditor") {
            let remarks = self.audit_plan(&r, &json!(tasks).to_string())?;
            if !remarks.is_empty() {
                self.event(run, None, "info", "The Planner is correcting the plan")?;
                tasks = self.draft(&r, &format!("{prompt}\n\nYour first plan: {}\n\nAn auditor criticized it. Correct what is \
                    justified, ignore the rest, and answer with the whole plan:\n{remarks}", json!(tasks)))?;
            }
        }
        if self.on(&c, "designer") {
            self.set_look(&r, &json!(tasks).to_string())?;
        }
        let _one = self.db.lock();
        self.check(run)?;
        self.q("DELETE FROM tasks WHERE run=?", [run])?;
        for (i, t) in tasks.iter().enumerate() {
            let files: Vec<String> = strings(&t["files"]).iter().map(|f| f.replace('\\', "/")).collect();
            self.insert(
                "INSERT INTO tasks(run,id,pos,title,goal,files,deps,done_when,scores) VALUES(?,?,?,?,?,?,?,?,?)",
                params![run, text(&t["id"]), i as i64, text(&t["title"]), text(&t["goal"]), json!(files).to_string(),
                    json!(strings(&t["depends_on"])).to_string(), text(&t["done_when"]),
                    json!({"orchestrator": capped(&t["importance"])}).to_string()],
            )?;
        }
        if r.plan_mode == "auto" {
            self.set_run(run, "running", "")?;
            return self.event(run, None, "ok", "The plan is ready and was accepted automatically");
        }
        self.set_run(run, "plan_ready", "")?;
        self.event(run, None, "you", "The plan is ready for your approval")?;
        self.notify("Your plan is ready", "Read it, then say yes to start.");
        Ok(())
    }

    pub(crate) fn work(&self, run: i64, task: &str) -> Res<()> {
        let tree = self.tree(run, task);
        loop {
            self.check(run)?;
            let (r, t) = (self.run(run)?, self.task(run, task)?);
            if !STEPS.contains(&t.status.as_str()) {
                return Ok(());
            }
            let problem = self.world.docker_problem();
            if !problem.is_empty() {
                return Err(Fail::msg(problem)); // pause now rather than spend AI usage on work that cannot be tested
            }
            match t.status.as_str() {
                "setup" => self.setup(&r, &t, &tree),
                "code" => self.code(&r, &t, &tree),
                "write_tests" => self.write_tests(&r, &t, &tree),
                "test" => self.test(&r, &t, &tree),
                "review" => self.review(&r, &t, &tree),
                "github" => self.github(&r, &t, &tree),
                _ => self.merge(&r, &t, &tree),
            }?;
        }
    }

    /// Back to the developer, or give up after the last attempt.
    fn again(&self, t: &Task, feedback: &str, why: &str) -> Res<()> {
        let end = t.attempt >= self.config()?["max_attempts"].as_i64().unwrap_or(3);
        self.set_task(t.run, &t.id, "status,feedback", &[&if end { "failed" } else { "code" }, &feedback])?;
        let more = if end { ". No attempts left: your decision is needed" } else { "" };
        self.event(t.run, Some(&t.id), "bad", &format!("{why}{more}"))?;
        if end {
            self.notify("Fusion needs your help", &format!("It is stuck on \"{}\".", t.title));
        }
        Ok(())
    }

    fn setup(&self, r: &Run, t: &Task, tree: &Path) -> Res<()> {
        let (project, path) = (Path::new(&r.project), tree.to_string_lossy());
        {
            let _one = self.tree_lock.lock();
            try_git(project, &["worktree", "remove", "--force", &path])?;
            git(project, &["worktree", "prune"])?;
            git(project, &["worktree", "add", "-q", "-B", &format!("fusion/r{}-{}", r.id, t.id), &path, &r.base])?;
        }
        self.set_task(r.id, &t.id, "status,tests_ready", &[&"code", &((t.role == "designer") as i64)])
    }

    fn clean(&self, tree: &Path) -> Res<()> {
        git(tree, &["reset", "-q", "--hard"])?;
        git(tree, &["clean", "-fdq"])?;
        Ok(())
    }

    /// Commit the files this role may change, discard the rest. Returns whether anything changed.
    fn commit(&self, tree: &Path, message: &str, keep: fn(&str) -> bool) -> Res<bool> {
        git(tree, &["add", "-A"])?;
        let all = git(tree, &["diff", "--cached", "--name-only", "--no-renames", "-z"])?;
        let (kept, refused): (Vec<&str>, Vec<&str>) = all.split('\0').filter(|f| !f.is_empty()).partition(|f| keep(f));
        for f in refused {
            git(tree, &["restore", "--source=HEAD", "--staged", "--worktree", "--", f])?;
        }
        if kept.is_empty() {
            return Ok(false);
        }
        git(tree, &["commit", "-q", "-m", message])?;
        Ok(true)
    }

    fn code(&self, r: &Run, t: &Task, tree: &Path) -> Res<()> {
        let (run, id, n) = (r.id, t.id.as_str(), t.attempt + 1);
        self.event(run, Some(id), "info", &format!("The {} is working, try {n} of {}", if t.role == "designer" { "Designer" } else { "Builder" }, self.config()?["max_attempts"]))?;
        self.clean(tree)?;
        let mut prompt = brief_with_look(r, t);
        if t.role == "designer" {
            prompt.insert_str(0, "Fix a list of problems.\n");
        }
        if !t.feedback.is_empty() {
            prompt += &format!("\n\nFeedback to fix:\n{}", t.feedback);
        }
        let a = self.ask(r, Some(id), &t.role, tree, &prompt, code_schema(), true, &[])?;
        self.score(t, &t.role, &a)?;
        let changed = self.commit(tree, &format!("{id}: {}", t.title), |f| !is_test(f))?;
        self.set_task(run, id, "attempt", &[&n])?;
        let problem = text(&a["test_problem"]).trim().to_string();
        if !changed && problem.is_empty() {
            let feedback = format!("You changed no file. Make the change the task asks for.\n{}", t.feedback);
            return self.again(&Task { attempt: n, ..t.clone() }, &feedback, "The Builder changed nothing");
        }
        let note = if problem.is_empty() { problem.clone() } else { format!("The developer says a test is wrong: {problem}") };
        let next = if !problem.is_empty() || t.tests_ready == 0 { "write_tests" } else { "test" };
        self.set_task(run, id, "feedback,status", &[&note, &next])
    }

    fn write_tests(&self, r: &Run, t: &Task, tree: &Path) -> Res<()> {
        let (run, id) = (r.id, t.id.as_str());
        self.event(run, Some(id), "info", "The Tester is writing tests")?;
        self.clean(tree)?;
        let mut prompt = format!(
            "The developer has already done this task:\n{}\n\nTest command: {}\n\nCode change:\n{}\n\n\
             Your job now: write the test files for this change into the project, then answer.",
            brief(t), r.test_cmd, self.diff(run, id, 40000)?
        );
        if !t.feedback.is_empty() {
            prompt += &format!("\n\n{}\nCheck this against the task. Change the test only if it is really wrong.", t.feedback);
        }
        for again in [false, true] {
            let a = self.ask(r, Some(id), "tester", tree, &prompt, tests_schema(), true, &[])?;
            self.score(t, "tester", &a)?;
            if self.commit(tree, &format!("{id}: tests"), is_test)? || t.tests_ready != 0 || again {
                break;
            }
            self.event(run, Some(id), "info", "The Tester wrote no test, so it is asked once more")?;
            prompt += "\n\nYou answered without writing any test file. Create the test file now, before you answer.";
        }
        self.set_task(run, id, "status,tests_ready,feedback", &[&"test", &1, &""])
    }

    fn test(&self, r: &Run, t: &Task, tree: &Path) -> Res<()> {
        self.event(r.id, Some(&t.id), "info", "The tests are running")?;
        self.clean(tree)?;
        let (ok, out) = self.command(r, t, &r.test_cmd)?;
        if !ok {
            return self.again(t, &format!("The tests failed. End of the output:\n{out}"), "Tests failed");
        }
        self.event(r.id, Some(&t.id), "ok", "Tests passed")?;
        self.set_task(r.id, &t.id, "status,feedback", &[&"review", &""])
    }

    fn review(&self, r: &Run, t: &Task, tree: &Path) -> Res<()> {
        let (run, id) = (r.id, t.id.as_str());
        self.event(run, Some(id), "info", "The Checker is reading the change")?;
        self.clean(tree)?;
        let prompt = format!("{}\n\nThe tests pass.\n\nFull change:\n{}", brief_with_look(r, t), self.diff(run, id, 60000)?);
        // The agents the owner added read it at the same time.
        let helpers = self.config()?["helpers"].as_array().cloned().unwrap_or_default();
        let read = |role: &str| self.ask(r, Some(id), role, tree, &prompt, review_schema(), false, &[]);
        let (a, others) = std::thread::scope(|s| {
            let others: Vec<_> = helpers.iter().map(|h| (h, s.spawn(|| read(h["id"].as_str().unwrap_or(""))))).collect();
            let a = read("reviewer");
            let broken = |_| Err(Fail::msg("An agent stopped by mistake. Continue to try again."));
            (a, others.into_iter().map(|(h, o)| (text(&h["name"]), o.join().unwrap_or_else(broken))).collect::<Vec<_>>())
        });
        let mut a = a?;
        self.score(t, "reviewer", &a)?;
        let mut fixes = strings(&a["fixes"]);
        let mut said = vec![];
        for (name, answer) in others {
            let o = answer?;
            fixes.extend(strings(&o["fixes"]).iter().map(|f| format!("{name}: {f}")));
            said.push(json!({"name": name, "summary": o["summary"], "risks": o["risks"]}));
        }
        a["others"] = json!(said);
        self.set_task(run, id, "review", &[&a.to_string()])?;
        if a["approved"] != true || !fixes.is_empty() {
            let list = if fixes.is_empty() {
                text(&a["summary"])
            } else {
                fixes.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n")
            };
            // The missing piece may be a test, so the tester looks again after the fix.
            self.set_task(run, id, "tests_ready", &[&((t.role == "designer") as i64)])?;
            return self.again(t, &format!("The reviewer refused the change:\n{list}"), "The Checker asked for fixes");
        }
        if r.github != 0 {
            return self.set_task(run, id, "status", &[&"github"]);
        }
        self.ready(t)
    }

    fn ready(&self, t: &Task) -> Res<()> {
        self.set_task(t.run, &t.id, "status", &[&"approval"])?;
        self.event(t.run, Some(&t.id), "you", "Tested and reviewed. Ready for your approval")?;
        self.notify("A part is ready for you", &format!("\"{}\" is tested and checked.", t.title));
        Ok(())
    }

    /// Push the task's branch and wait for GitHub Actions to test it on a clean machine.
    fn github(&self, r: &Run, t: &Task, tree: &Path) -> Res<()> {
        let (run, id) = (r.id, t.id.as_str());
        self.clean(tree)?;
        let file = tree.join(places::WORKFLOW);
        if !file.exists() {
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(&file, places::workflow(&self.image(r)?, &r.setup_cmd, &r.test_cmd))?;
            self.commit(tree, "Add the GitHub check", |_| true)?;
        }
        self.event(run, Some(id), "info", "GitHub is testing the change")?;
        // A name of its own, so that it can never replace somebody else's branch.
        let to = format!("HEAD:refs/heads/{}", remote(r, id));
        let push = ["git", "-c", "core.hooksPath=/dev/null", "push", "-q", "--force", "origin", &to];
        let (code, out) = self.world.call(&push, Some(tree), 180);
        if code != 0 {
            return Err(Fail::msg(format!("Could not send the branch to GitHub: {}", last(&out, 300))));
        }
        let (sha, start) = (git(tree, &["rev-parse", "HEAD"])?, now());
        let found = loop {
            self.check(run)?;
            let (code, out) = self.world.call(
                &["gh", "run", "list", "--commit", &sha, "--workflow", "fusion.yml", "--json", "databaseId,status,conclusion"],
                Some(tree), 30);
            let found = if code == 0 { serde_json::from_str::<Value>(&out)?[0].clone() } else { Value::Null };
            if found["status"] == "completed" {
                break found;
            }
            if now() - start > if found.is_null() { 300.0 } else { 1800.0 } {
                let why = if code != 0 { last(&out, 200) } else { "Check that Actions are enabled." };
                return Err(Fail::msg(format!("GitHub gave no result. {why}")));
            }
            self.wait_or_halt(run, self.github_every)?;
        };
        if found["conclusion"] == "success" {
            self.event(run, Some(id), "ok", "Tests passed on GitHub")?;
            return self.ready(t);
        }
        let log = self.world.call(&["gh", "run", "view", &found["databaseId"].to_string(), "--log-failed"], Some(tree), 30).1;
        let feedback = format!("The tests passed here but failed on GitHub:\n{}", last(&log, 5000));
        self.again(t, &feedback, "Tests failed on GitHub")
    }

    fn wait_or_halt(&self, run: i64, time: Duration) -> Res<()> {
        let end = std::time::Instant::now() + time;
        while std::time::Instant::now() < end {
            self.check(run)?;
            std::thread::sleep(time.min(Duration::from_millis(500)));
        }
        Ok(())
    }

    fn merge(&self, r: &Run, t: &Task, tree: &Path) -> Res<()> {
        let (run, id, project) = (r.id, t.id.as_str(), Path::new(&r.project));
        let branch = format!("fusion/r{run}-{id}");
        {
            let _one = self.merge_lock.lock();
            self.clean(tree)?;
            if !try_git(tree, &["merge-base", "--is-ancestor", &r.base, "HEAD"])?.0 {
                // Other work was merged since: combine and test again before touching the project.
                if !try_git(tree, &["merge", "-q", "--no-edit", &r.base])?.0 {
                    try_git(tree, &["merge", "--abort"])?;
                    self.set_task(run, id, "status,attempt,feedback,review", &[&"setup", &0, &"", &"{}"])?;
                    return self.event(run, Some(id), "bad", "Conflict with newer work: starting again from the latest code");
                }
                let (ok, out) = self.command(r, t, &r.test_cmd)?;
                if !ok {
                    let feedback = format!("After combining with newer work, the tests fail:\n{out}");
                    self.set_task(run, id, "status,attempt,feedback", &[&"code", &0, &feedback])?;
                    return self.event(run, Some(id), "bad", "Tests fail when combined with newer work");
                }
            }
            let mut problem = places::merge_problem(project, &r.base)?;
            if problem.is_empty() {
                let message = format!("Merge {id}: {}", t.title);
                let (ok, out, err) = try_git(project, &["merge", "-q", "--no-ff", "-m", &message, &branch])?;
                if !ok {
                    try_git(project, &["merge", "--abort"])?;
                    problem = last(if err.is_empty() { &out } else { &err }, 300).into();
                }
            }
            if !problem.is_empty() {
                self.set_task(run, id, "status", &[&"approval"])?;
                return self.event(run, Some(id), "bad", &format!("Not merged: {problem}. Fix it, then approve again"));
            }
            self.event(run, Some(id), "ok", &format!("Merged into {}", r.base))?;
            self.set_task(run, id, "status", &[&"done"])?;
            let _tree = self.tree_lock.lock();
            try_git(project, &["worktree", "remove", "--force", &tree.to_string_lossy()])?;
            try_git(project, &["branch", "-q", "-d", &branch])?;
        }
        if r.github != 0 {
            self.world.call(&["git", "push", "-q", "origin", "--delete", &remote(r, id)], Some(project), 60);
        }
        Ok(())
    }
}

fn remote(r: &Run, task: &str) -> String {
    format!("fusion/{}-r{}-{task}", r.created as i64, r.id)
}
