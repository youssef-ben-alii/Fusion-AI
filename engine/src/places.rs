//! Where project code runs: a Docker container, and optionally GitHub Actions. Never directly on this PC.
use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::json;

use crate::winproc::{which, NO_WINDOW};
use crate::{git, Fail, Res};

pub static IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z0-9][a-z0-9._/-]*(:[A-Za-z0-9._-]+)?(@sha256:[0-9a-f]{64})?$").unwrap()
});
/// The container reports its own highest memory use, then keeps the exit code of the real command.
pub const WRAP: &str = r#"sh -c "$1"; code=$?; echo; echo "fusion-peak-bytes $(cat /sys/fs/cgroup/memory.peak 2>/dev/null)"; exit $code"#;
pub const WORKFLOW: &str = ".github/workflows/fusion.yml";

/// Returns (exit code, output). A missing or stuck program is an ordinary failure.
pub fn call(cmd: &[&str], cwd: Option<&Path>, seconds: u64) -> (i32, String) {
    let Some(exe) = which(cmd[0]) else { return (127, format!("{} is not installed", cmd[0])) };
    let mut c = Command::new(exe);
    c.args(&cmd[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(NO_WINDOW);
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let mut child = match c.spawn() {
        Ok(child) => child,
        Err(e) => return (126, e.to_string()),
    };
    // Read on other threads: a full pipe would block the program, and one of its children can keep a pipe open.
    let (send, receive) = std::sync::mpsc::channel();
    let pipes: [Box<dyn Read + Send>; 2] = [Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
    for (i, mut pipe) in pipes.into_iter().enumerate() {
        let send = send.clone();
        std::thread::spawn(move || {
            let mut b = vec![];
            let _ = pipe.read_to_end(&mut b);
            let _ = send.send((i, b));
        });
    }
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut parts = [vec![], vec![]];
    for _ in 0..2 {
        match receive.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok((i, b)) => parts[i] = b,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return (124, format!("{} did not answer in {seconds} s", cmd[0]));
            }
        }
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
    (code, String::from_utf8_lossy(&parts.concat()).replace("\r\n", "\n").trim().to_string())
}

/// Why Docker cannot be used now, or "".
pub fn docker_problem() -> String {
    if which("docker").is_none() {
        return "Docker is not installed.".into();
    }
    let (code, out) = call(&["docker", "version", "--format", "{{.Server.Os}}"], None, 30);
    if code != 0 {
        return "Docker is installed but not running. Start Docker Desktop, then try again.".into();
    }
    if out.lines().last() == Some("linux") { String::new() } else { "Docker must be set to Linux containers.".into() }
}

pub fn github_problem(project: &Path) -> String {
    if which("gh").is_none() {
        return "The GitHub tool (gh) is not installed.".into();
    }
    if call(&["gh", "auth", "status"], None, 30).0 != 0 {
        return "The GitHub tool is not signed in. Run: gh auth login".into();
    }
    let (code, url) = call(&["git", "remote", "get-url", "origin"], Some(project), 30);
    if code == 0 && url.contains("github.com") {
        String::new()
    } else {
        "This project has no GitHub address (a remote named origin).".into()
    }
}

/// A container that sees one folder, and nothing else of this PC.
/// `extra` goes before the image, `script` is what `sh` runs, `args` are its $0, $1…
pub struct Sealed<'a> {
    pub name: &'a str,
    pub folder: &'a Path,
    pub image: &'a str,
    pub memory_gb: f64,
    pub network: bool,
    pub extra: &'a [&'a str],
    pub script: &'a str,
    pub args: &'a [&'a str],
}

pub fn sealed(s: Sealed) -> Res<Vec<String>> {
    let folder = s.folder.to_string_lossy();
    if folder.contains(',') || !IMAGE.is_match(s.image) {
        return Err(Fail::msg("That Docker image name or data folder cannot be used."));
    }
    let docker = which("docker").ok_or_else(|| Fail::msg("Docker is not installed."))?;
    let (memory, mount) = (format!("{}g", s.memory_gb), format!("type=bind,src={folder},dst=/app"));
    let mut c = vec![docker.to_string_lossy().into_owned()];
    c.extend(["run", "--init", "--name", s.name, "--pull", "never"].map(String::from));
    c.extend(["--network", if s.network { "bridge" } else { "none" }].map(String::from));
    c.extend(["--memory", &memory, "--memory-swap", &memory, "--pids-limit", "512"].map(String::from));
    c.extend(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"].map(String::from));
    c.extend(["--mount", &mount, "--workdir", "/app", "--env", "PYTHONDONTWRITEBYTECODE=1"].map(String::from));
    c.extend(s.extra.iter().map(|x| x.to_string()));
    c.extend(["--entrypoint", "sh", s.image, "-c", s.script].map(String::from));
    c.extend(s.args.iter().map(|x| x.to_string()));
    Ok(c)
}

pub fn docker_command(name: &str, folder: &Path, image: &str, cmd: &str, memory_gb: f64, network: bool) -> Res<Vec<String>> {
    sealed(Sealed { name, folder, image, memory_gb, network, extra: &["--rm"], script: WRAP, args: &["sh", cmd] })
}

/// The memory the container reported, and the output without that line.
pub fn peak_mb(text: &str) -> (Option<i64>, String) {
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)\n?^fusion-peak-bytes (\d*)[ \r]*(\n|\z)").unwrap());
    // Not always the last line: Docker sends errors and normal output separately.
    let Some(m) = LINE.captures_iter(text).last() else { return (None, text.into()) };
    let (all, after) = (m.get(0).unwrap(), &text[m.get(0).unwrap().end()..]);
    let peak = m[1].parse::<f64>().ok().map(|b| (b / 1048576.0).round() as i64);
    let rest = if after.is_empty() { String::new() } else { format!("\n{after}") };
    (peak, format!("{}{rest}", &text[..all.start()]))
}

/// Export committed files to an empty folder, without Git's own data.
/// Always from scratch: code from an earlier test could have left links that lead outside.
pub fn fresh_copy(tree: &Path, from: &str, folder: &Path) -> Res<()> {
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    fs::create_dir_all(folder)?;
    let r = Command::new("git").args(["archive", "--format=tar", from]).current_dir(tree).stdin(Stdio::null())
        .creation_flags(NO_WINDOW).output()?;
    if !r.status.success() {
        return Err(Fail::msg(format!("git archive: {}", String::from_utf8_lossy(&r.stderr).trim())));
    }
    for entry in tar::Archive::new(&r.stdout[..]).entries()? {
        let mut e = entry?;
        if e.header().entry_type().is_symlink() {
            // As Git for Windows does: a small file that holds the address, never a real link.
            let (path, to) = (e.path()?.into_owned(), e.link_name_bytes().unwrap_or_default().into_owned());
            if path.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
                if let Some(up) = folder.join(&path).parent() {
                    fs::create_dir_all(up)?;
                }
                fs::write(folder.join(path), to)?;
            }
        } else {
            e.unpack_in(folder)?;
        }
    }
    Ok(())
}

pub fn workflow(image: &str, setup: &str, test: &str) -> String {
    let steps: String =
        [setup, test].iter().filter(|c| !c.is_empty()).map(|c| format!("      - run: {}\n", json!(c))).collect();
    format!(
        "name: Fusion check\non:\n  push:\n    branches: ['fusion/**']\npermissions:\n  contents: read\njobs:\n  test:\n    \
         runs-on: ubuntu-latest\n    timeout-minutes: 15\n    container: {}\n    steps:\n      - uses: actions/checkout@v4\n{steps}",
        json!(image)
    )
}

/// Everything the engine reaches outside its own data. The automated tests replace it.
pub trait World: Send + Sync {
    fn memory(&self) -> (f64, f64) {
        crate::winproc::memory()
    }
    fn docker_problem(&self) -> String {
        docker_problem()
    }
    fn github_problem(&self, project: &Path) -> String {
        github_problem(project)
    }
    fn call(&self, cmd: &[&str], cwd: Option<&Path>, seconds: u64) -> (i32, String) {
        call(cmd, cwd, seconds)
    }
    fn docker_command(&self, name: &str, folder: &Path, image: &str, cmd: &str, memory_gb: f64, network: bool) -> Res<Vec<String>> {
        docker_command(name, folder, image, cmd, memory_gb, network)
    }
    /// AIs on this PC that work without an account.
    fn local_ais(&self) -> Vec<crate::connect::Connection> {
        crate::connect::on_this_pc()
    }
    /// The owner is needed, or the work is over.
    fn notify(&self, _title: &str, _text: &str) {}
    /// A picture of a page, `width` pixels wide. Edge comes with Windows; it runs apart from the owner's own browser.
    fn picture(&self, url: &str, width: u32, height: u32, out: &Path) -> Res<()> {
        picture(url, width, height, out)
    }
    /// Run a program in a window of its own, where the owner can answer it.
    fn console(&self, cmd: &[&str]) -> Res<()> {
        let exe = which(cmd[0]).ok_or_else(|| Fail::msg(format!("{} is not installed.", cmd[0])))?;
        Command::new(exe).args(&cmd[1..]).creation_flags(crate::winproc::NEW_CONSOLE).spawn()?;
        Ok(())
    }
    /// Show a local address in the browser, or a folder.
    fn show(&self, target: &str) {
        let _ = Command::new("explorer.exe").arg(target).spawn();
    }
    /// Does a web app answer on this port of this PC?
    fn answers(&self, port: u16) -> bool {
        use std::io::Write;
        let wait = Some(Duration::from_secs(3));
        let Ok(mut s) = std::net::TcpStream::connect(("127.0.0.1", port)) else { return false };
        let _ = (s.set_read_timeout(wait), s.set_write_timeout(wait));
        // Docker accepts the connection before the app is ready, so only a real answer counts.
        s.write_all(format!("GET / HTTP/1.0\r\nHost: localhost:{port}\r\n\r\n").as_bytes()).is_ok()
            && matches!(s.read(&mut [0; 16]), Ok(n) if n > 0)
    }
}

fn picture(url: &str, width: u32, height: u32, out: &Path) -> Res<()> {
    let edge = ["ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(std::env::var_os)
        .map(|p| Path::new(&p).join("Microsoft/Edge/Application/msedge.exe")).find(|p| p.is_file())
        .ok_or_else(|| Fail::msg("Microsoft Edge was not found."))?;
    let work = out.with_extension("tmp");
    fs::create_dir_all(&work)?;
    // Edge has a smallest width, so a phone is a frame inside a page.
    let mut target = url.to_string();
    if width < 500 {
        let page = work.join("phone.html");
        fs::write(&page, format!("<!doctype html><body style='margin:0;background:#888'><iframe src='{}' \
            style='border:0;display:block;width:{width}px;height:{height}px'></iframe>", url.replace('\'', "%27")))?;
        target = format!("file:///{}", page.to_string_lossy().replace('\\', "/"));
    }
    let cmd: Vec<String> = [edge.to_string_lossy().as_ref(), "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
        "--disable-extensions", "--virtual-time-budget=4000", &format!("--user-data-dir={}", work.join("profile").display()),
        &format!("--window-size={width},{height}"), &format!("--screenshot={}", out.display()), &target]
        .map(String::from).to_vec();
    let done = crate::winproc::run(crate::winproc::Job_ { cmd: &cmd, cwd: &work, env: None, out: &work.join("log.txt"), input: None,
        timeout: Duration::from_secs(40), memory_gb: None }, &|| false);
    let _ = fs::remove_dir_all(&work);
    done?;
    if out.is_file() { Ok(()) } else { Err(Fail::msg("The page could not be photographed.")) }
}

pub struct ThisPc;
impl World for ThisPc {}

/// Put the project's own Git state in a sentence, or "" when a merge is possible.
pub fn merge_problem(project: &Path, base: &str) -> Res<String> {
    if git(project, &["branch", "--show-current"])? != base {
        return Ok(format!("the project is not on branch {base}"));
    }
    if !git(project, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        return Ok("the project has changes you have not committed".into());
    }
    Ok(String::new())
}
