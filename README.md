# Fusion

A Windows app where several coding AIs plan, build, test and check a project together. You approve the plan and every part.

Needs Windows 11, Git, Docker Desktop (running), and at least one AI: Claude Code, Codex (included in the ChatGPT app)
or Antigravity's command-line tool (`winget install --id Google.AntigravityCLI -e`), signed in.
AIs on the PC (Ollama, LM Studio) are found by themselves, and any service with the OpenAI format can be added by its address.

## Where things are

- `engine/`: the pipeline, without any window. `lib.rs` state and scheduler, `steps.rs` what each step does, `agents.rs` the AIs
  with a program of their own, `connect.rs` the universal connector for all others (file tools, keys, search on this PC),
  `finish.rs` Designer and Auditor, `limits.rs` tokens and changing AI, `manage.rs` projects, ideas, settings and agents,
  `places.rs` Docker, GitHub and pictures of pages, `line.rs` test line and memory guard, `open.rs` "Open my app", `winproc.rs` Windows processes.
- `app/`: the Tauri window. It only passes messages between the engine and `ui/` (`app.js` the screens, `fibers.js` the threads).
- `roles/`: the instructions of each role. They are built into the app.
- Data and settings: `%USERPROFILE%\fusion-data` (`config.json`). The first, Python version uses the same data, so only one
  of the two can be open at a time. `FUSION_DATA` chooses another folder.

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

## Commands

    sh check.sh                    # all tests, about half a minute; needs Python
    cd app && cargo tauri build    # the installer, in target/release/bundle/nsis
