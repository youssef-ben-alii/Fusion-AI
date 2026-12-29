//! The Designer and the Auditor: before the plan is shown, and once every part is merged.
use std::path::PathBuf;

use rusqlite::params;
use serde_json::{json, Value};

use crate::steps::{list_of, object, words};
use crate::{git, strings, text, try_git, Engine, Fail, Res, Run};

fn audit_schema() -> Value {
    object(json!({"summary": words(), "remarks": list_of(object(json!({
        "level": {"type": "string", "enum": ["blocking", "important", "idea"]},
        "title": words(), "detail": words(), "fix": words()})))}))
}

impl Engine {
    /// The Auditor criticizes a plan. Returns its remarks as text for the Planner, or "".
    pub(crate) fn audit_plan(&self, r: &Run, plan: &str) -> Res<String> {
        self.event(r.id, None, "info", "The Auditor is criticizing the plan")?;
        let prompt = format!("What the owner asked for:\n{}\n\nThe plan to criticize, before anything is built:\n{plan}", r.request);
        let a = self.ask(r, None, "auditor", r.project.as_ref(), &prompt, audit_schema(), false, &[])?;
        self.q("UPDATE runs SET plan_audit=? WHERE id=?", params![a.to_string(), r.id])?;
        let n = a["remarks"].as_array().map_or(0, Vec::len);
        self.event(r.id, None, "info", &format!("The Auditor criticized the plan. Points to correct: {n}"))?;
        Ok(if n == 0 { String::new() } else { a["remarks"].to_string() })
    }

    /// The Designer sets the look that every part must follow.
    pub(crate) fn set_look(&self, r: &Run, plan: &str) -> Res<()> {
        self.event(r.id, None, "info", "The Designer is choosing the look")?;
        let wish = if r.wish.is_empty() { String::new() } else { format!("\nThe owner also said: {}", r.wish) };
        let prompt = format!("Set the look for this project, before anything is built.\n\nWhat the owner asked for:\n{}{wish}\n\nThe plan:\n{plan}", r.request);
        let schema = object(json!({"has_interface": {"type": "boolean"}, "style": words()}));
        let a = self.ask(r, None, "designer", r.project.as_ref(), &prompt, schema, false, &[])?;
        let style = if a["has_interface"] == true { text(&a["style"]) } else { String::new() };
        self.q("UPDATE runs SET style=? WHERE id=?", params![style, r.id])?;
        Ok(())
    }

    /// Every part is merged: a last look, one audit, then it is over.
    pub(crate) fn finish(&self, run: i64) -> Res<()> {
        self.check(run)?;
        let (r, c) = (self.run(run)?, self.config()?);
        let look = r.looked == 0 && self.on(&c, "designer") && !r.style.is_empty();
        let audit = r.audited == 0 && self.on(&c, "auditor") && !self.tasks(run)?.is_empty();
        if look || audit {
            let place = self.tree(run, "@finish");
            let result = (|| {
                let project = r.project.as_ref();
                try_git(project, &["worktree", "remove", "--force", &place.to_string_lossy()])?;
                git(project, &["worktree", "prune"])?;
                git(project, &["worktree", "add", "-q", "--detach", &place.to_string_lossy(), &r.base])?;
                let pictures = if r.style.is_empty() { vec![] } else { self.pictures(&r, &place)? };
                if look {
                    let problems = self.look(&r, &place, &pictures)?;
                    self.q("UPDATE runs SET looked=1 WHERE id=?", [run])?;
                    if !problems.is_empty() {
                        return self.add_task(&r, "x-look", "Improve the look", &problems, "designer");
                    }
                }
                if audit { self.audit(&r, &place, &pictures) } else { Ok(()) }
            })();
            let _ = try_git(r.project.as_ref(), &["worktree", "remove", "--force", &place.to_string_lossy()]);
            result?;
            let _one = self.db.lock();
            let open = self.tasks(run)?.iter().any(|t| t.status != "done");
            if open || self.run(run)?.status != "running" {
                return Ok(());
            }
        }
        self.over(run)
    }

    fn over(&self, run: i64) -> Res<()> {
        let _one = self.db.lock();
        self.check(run)?;
        self.set_run(run, "done", "")?;
        self.event(run, None, "ok", "Your project is finished")?;
        self.notify("Your project is finished", "Open Fusion to try it.");
        Ok(())
    }

    /// Photograph the pages of a web app, for a computer and for a phone. A project that does not start gives none.
    fn pictures(&self, r: &Run, place: &std::path::Path) -> Res<Vec<PathBuf>> {
        self.event(r.id, None, "info", "Taking pictures of the app")?;
        match self.photograph(r, place) {
            Ok(p) => Ok(p),
            Err(Fail::Halt) => Err(Fail::Halt),
            Err(Fail::Problem(why)) => {
                self.check(r.id)?;
                self.event(r.id, None, "bad", &format!("No pictures of the app: {why}"))?;
                Ok(vec![])
            }
        }
    }

    fn look(&self, r: &Run, place: &std::path::Path, pictures: &[PathBuf]) -> Res<String> {
        if pictures.is_empty() {
            return Ok(String::new());
        }
        self.event(r.id, None, "info", "The Designer is looking at the app")?;
        let prompt = format!(
            "Look at pictures of the finished app and list the problems.\n\nWhat the owner asked for:\n{}\n\nThe look that was agreed:\n{}\n\nPictures, in the current folder (open each one):\n{}",
            r.request, r.style, names(pictures));
        let a = self.ask(r, None, "designer", place, &prompt, object(json!({"summary": words(), "problems": list_of(words())})), false, pictures)?;
        let problems = strings(&a["problems"]);
        self.event(r.id, None, "info", &match problems.len() {
            0 => "The Designer found nothing to improve".to_string(),
            n => format!("The Designer looked at the app. Things to improve: {n}"),
        })?;
        Ok(problems.iter().map(|p| format!("- {p}\n")).collect())
    }

    fn audit(&self, r: &Run, place: &std::path::Path, pictures: &[PathBuf]) -> Res<()> {
        self.event(r.id, None, "info", "The Auditor is checking the whole project")?;
        let shown = if pictures.is_empty() { String::new() } else { format!("\n\nPictures of the app, in the current folder:\n{}", names(pictures)) };
        let prompt = format!(
            "The project in the current folder is finished and its tests pass. Audit all of it.\n\nWhat the owner asked for:\n{}{shown}", r.request);
        let a = self.ask(r, None, "auditor", place, &prompt, audit_schema(), false, pictures)?;
        let n = a["remarks"].as_array().map_or(0, Vec::len);
        let _one = self.db.lock();
        self.check(r.id)?;
        self.q("UPDATE runs SET audited=1, audit=? WHERE id=?", params![a.to_string(), r.id])?;
        if n > 0 {
            self.set_run(r.id, "audit_ready", "")?;
            self.event(r.id, None, "you", &format!("The audit is ready. Remarks: {n}. Choose what to fix"))?;
            self.notify("The audit is ready", "Choose what Fusion should fix.");
        }
        Ok(())
    }

    /// The owner ticked these remarks. None: it is over.
    pub(crate) fn fix_audit(&self, r: &Run, ticked: &str) -> Res<()> {
        let chosen: Vec<usize> = serde_json::from_str(ticked)?;
        let audit: Value = serde_json::from_str(&r.audit)?;
        let mut goal = String::new();
        for i in &chosen {
            let m = audit["remarks"].get(i).ok_or_else(|| Fail::msg("That remark does not exist."))?;
            goal += &format!("- {}: {} To do: {}\n", text(&m["title"]), text(&m["detail"]), text(&m["fix"]));
        }
        self.set_run(r.id, "running", "")?;
        if chosen.is_empty() {
            self.event(r.id, None, "you", "You kept the project as it is")?;
            return self.over(r.id);
        }
        self.event(r.id, None, "you", &format!("You chose what to fix. Remarks: {}", chosen.len()))?;
        self.add_task(r, "x-audit", "Fix the audit remarks", &goal, "developer")
    }

    fn add_task(&self, r: &Run, id: &str, title: &str, goal: &str, role: &str) -> Res<()> {
        let goal = format!("Solve these points in the finished project:\n{goal}");
        // The look is checked by eye, so no new test is asked for; the existing ones must still pass.
        self.insert(
            "INSERT INTO tasks(run,id,pos,title,goal,files,deps,done_when,scores,role,tests_ready)
             VALUES(?,?,(SELECT coalesce(max(pos),0)+1 FROM tasks WHERE run=?),?,?,'[]','[]',?,?,?,?)",
            params![r.id, id, r.id, title, goal, "Every point in the list is solved and nothing else changed.",
                json!({"orchestrator": 50}).to_string(), role, (role == "designer") as i64],
        )?;
        self.touch();
        Ok(())
    }
}

fn names(pictures: &[PathBuf]) -> String {
    pictures.iter().map(|p| format!("- {}\n", p.file_name().unwrap_or_default().to_string_lossy())).collect()
}
