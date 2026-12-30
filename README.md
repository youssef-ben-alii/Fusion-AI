# Fusion

[![Tests](https://github.com/youssef-ben-alii/Fusion-AI/actions/workflows/tests.yml/badge.svg)](https://github.com/youssef-ben-alii/Fusion-AI/actions/workflows/tests.yml)

**Several coding AIs build your project together, and you approve every part.**

Describe an idea in your own words. One AI plans it, others build it, test it and check it, and nothing joins your project
until you say yes.

![The main screen, with an example project: agents on the left, parts of the project on the right](docs/main.png)

> **Windows 11 only.** There is no version for Mac or Linux.

## Install

Open PowerShell, paste this line and press Enter:

```powershell
irm https://raw.githubusercontent.com/youssef-ben-alii/Fusion-AI/main/install.ps1 | iex
```

It downloads the latest version, installs it for your Windows account only (no administrator needed), then tells you if
something below is missing. You can [read the script](install.ps1) first.

You can also download `Fusion-setup.exe` from the [Releases page](https://github.com/youssef-ben-alii/Fusion-AI/releases/latest).
Windows may then say "Windows protected your PC", because the installer is not signed. Choose **More info**, then
**Run anyway**, only if you downloaded it from this page.

To update, run the same line again. To remove Fusion, use Windows **Settings > Apps**. Your projects stay.

### What Fusion needs

The first time it opens, Fusion shows what is missing on your PC, with a button to install each thing. You can also do it yourself:

| | Why | How to get it |
|---|---|---|
| **Git** | Saves a version of every step | `winget install --id Git.Git -e` |
| **Docker Desktop** | Runs your project's tests in a sealed box, away from your files | `winget install --id Docker.DockerDesktop -e`, restart Windows if it asks, then open Docker once |
| **At least one AI** | Does the work | See below |

### Which AIs work

| AI | How to connect it |
|---|---|
| Claude Code | `winget install --id Anthropic.ClaudeCode -e`, then run `claude` once to sign in |
| Codex | Comes with the ChatGPT app. Or `winget install --id OpenAI.Codex -e`, then run `codex` once to sign in |
| Antigravity | `winget install --id Google.AntigravityCLI -e`, then run `agy` once to sign in |
| Ollama, LM Studio | Free and on your own PC. Fusion finds them by itself |
| Mistral, DeepSeek, OpenRouter and others | In Fusion: menu **≡ > Manage agents > Add an AI**. You need a key from their website |

Fusion is free, but the AIs have their own prices and limits. One AI is enough to start. Two or three are better, because one
can then check the work of another. Small local models make many more mistakes.

## Your first project

1. Open Docker Desktop, then Fusion.
2. Press **New idea** and describe what you want.
3. Read the plan and accept it, or say what should change.
4. Each part is built, tested and checked. Look at it, then keep it or send it back.
5. At the end, press **Open my app** to try it. **Push to GitHub** sends it to a repository of yours, if you want.

![My projects, with example projects](docs/projects.png)

## Who does what

| Agent | Job |
|---|---|
| Planner | Turns your idea into small parts |
| Builder | Writes the code |
| Tester | Writes the tests. The real result of the tests decides, not the AI |
| Checker | Reads every change and looks for mistakes |
| Designer | Takes care of the look (optional) |
| Auditor | Criticizes the finished project. You choose what gets fixed (optional) |

You choose which AI does each job. When one reaches its limit, another can take over.

## Your code and your privacy

- Your projects, and Fusion's own data (`fusion-data` in your user folder), stay on your PC.
- The AIs you choose receive the code they work on, under their own terms. With a local AI, nothing leaves your PC.
- Keys for online AIs are kept in the Windows Credential Manager, never in a file.
- Fusion sends something to GitHub only when you ask for it.

## Common problems

| What you see | What to do |
|---|---|
| "Docker is installed but not running" | Open Docker Desktop and wait until it says it is running |
| Docker does not start: "Virtual Machine Platform is not enabled" | In PowerShell as administrator: `wsl --install --no-distribution`, then restart Windows |
| Something is still missing after you installed it | **Settings > Check what Fusion needs**. If it stays, restart Fusion |
| An AI is full | Wait, or give its job to another AI in **Manage agents** |
| "Memory almost full, tests wait" | Close some programs. The work goes on by itself |

Something else? [Open an issue](https://github.com/youssef-ben-alii/Fusion-AI/issues). Do not paste keys or passwords there.

## For developers

Fusion is written in Rust with [Tauri](https://tauri.app), and plain JavaScript for the screens.
[CONTRIBUTING.md](CONTRIBUTING.md) explains how to build it, how to test it, and where everything is.

## License

[MIT](LICENSE): use it, change it and share it, as long as you keep the copyright notice.
