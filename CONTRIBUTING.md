# Working on Fusion

## Get it running

You need Windows 11 and:

```powershell
winget install --id Git.Git -e
winget install --id Rustlang.Rustup -e
winget install --id Python.Python.3.12 -e
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

The last one is several GB: it is Microsoft's C++ linker, which Rust needs. Python is only for the tests. Open a new
terminal, then:

```powershell
git clone https://github.com/youssef-ben-alii/Fusion-AI.git
cd Fusion-AI
cargo run -p fusion
```

Use a short folder like `C:\code`: very long paths make the linker fail.

By default your copy uses the same data as an installed Fusion, and only one of the two can be open. To try things apart:

```powershell
$env:FUSION_DATA = "C:\code\fusion-test"; cargo run -p fusion
```

A copy with its own data shows no Windows notifications.

## Test and build

```powershell
cargo test -p fusion-engine                   # all tests: no AI, no Docker, no cost
cargo install tauri-cli --version 2.13.1 --locked   # once
cd app; cargo tauri build                     # the installer, in target\release\bundle\nsis
```

The tests replace the AIs and Docker with simple stand-ins. In Git Bash, `sh check.sh` runs both groups at the same time.

## How it works

```
your idea -> Planner -> you say yes -> for each part: Builder -> Tester -> tests in Docker -> Checker -> you say yes -> merged
                                                         ^______________ back with the reason when something fails
```

Plain code makes every decision. The AIs only return answers and edit files, each in its own Git worktree. All state is in
SQLite, so work goes on where it stopped after a restart.

## Where things are

- `engine/`: the pipeline, without any window. `lib.rs` state and scheduler, `steps.rs` what each step does, `agents.rs` the AIs
  with a program of their own, `connect.rs` the universal connector for all others (file tools, keys, search on this PC),
  `finish.rs` Designer and Auditor, `limits.rs` tokens and changing AI, `manage.rs` projects, ideas, settings and agents,
  `places.rs` Docker, GitHub and pictures of pages, `line.rs` test line and memory guard, `open.rs` "Open my app", `winproc.rs` Windows processes.
- `app/`: the Tauri window. It only passes messages between the engine and `ui/` (`app.js` the screens, `fibers.js` the threads).
- `roles/`: the instructions of each role. They are built into the app.
- Data and settings: `%USERPROFILE%\fusion-data` (`config.json`). `FUSION_DATA` chooses another folder.

## Rules that must stay true

- Project code runs only in Docker. Without Docker, work pauses.
- Nothing is merged without the owner, and a part that needs another waits until that one is merged.
- The Auditor changes nothing. The owner chooses which remarks get fixed, and approves the result.
- A connected AI sees only the files of its working copy, and only through the tools in `connect.rs`. Its key is in the
  Windows Credential Manager, tied to its address. It never takes over a job by itself.
- One account per AI. When one is full another AI takes over, never a second account of the same one.
- "Remove from the list" never deletes files. Uploading to GitHub happens only when the owner asks.
- "Open my app" runs the merged version in a container that has the network, reachable only from this PC.
- Closing the window stops the work. Unfinished steps start again at the next opening.

## A new version

1. Change the version in `app/tauri.conf.json`, `app/Cargo.toml` and `engine/Cargo.toml`, and push.
2. Push a tag with the same number: `git tag v1.2.3`, then `git push origin v1.2.3`.

GitHub runs the tests, builds the installer and publishes it. `install.ps1` then gives everyone the new version.
