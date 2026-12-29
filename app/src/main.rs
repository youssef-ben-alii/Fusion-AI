//! The Fusion window. All the work happens in the engine; this file only connects the two.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use fusion_engine::places::World;
use fusion_engine::{agents, Engine, New};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, RunEvent, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;

/// The engine, or why it could not start.
struct Core {
    engine: Result<Arc<Engine>, String>,
    /// The first version of Fusion used this port. Holding it keeps the two from sharing the same data.
    _only_one: Option<TcpListener>,
}

type Reply = Result<Value, String>;

/// Work on another thread, so that the window never freezes.
async fn with(core: State<'_, Core>, f: impl FnOnce(&Arc<Engine>) -> fusion_engine::Res<Value> + Send + 'static) -> Reply {
    let engine = core.engine.clone()?;
    let done = tauri::async_runtime::spawn_blocking(move || f(&engine).map_err(|e| e.to_string())).await;
    done.map_err(|_| "Fusion made a mistake. Please try again.".to_string())?
}

/// The whole screen. With `seen`, it answers when something changed since that version, or after 20 s.
#[tauri::command]
async fn state(core: State<'_, Core>, seen: Option<u64>, run: Option<i64>) -> Reply {
    with(core, move |e| {
        if let Some(v) = seen {
            e.wait_change(v, Duration::from_secs(20));
        }
        e.state(run)
    })
    .await
}

#[tauri::command]
async fn diff(core: State<'_, Core>, run: i64, task: String) -> Reply {
    with(core, move |e| Ok(json!({"text": e.diff(run, &task, 200_000)?}))).await
}

#[tauri::command]
async fn create(core: State<'_, Core>, new: New) -> Reply {
    with(core, move |e| Ok(json!({"run": e.create(&new)?}))).await
}

/// Projects, ideas, settings, team and GitHub.
#[tauri::command]
async fn manage(core: State<'_, Core>, what: String, data: Value) -> Reply {
    with(core, move |e| e.manage(&what, &data)).await
}

/// The Windows window to choose a folder. None if it was closed.
#[tauri::command]
async fn pick_folder(window: tauri::WebviewWindow, start: String) -> Result<Option<String>, String> {
    let ask = move || {
        let mut d = window.dialog().file().set_parent(&window);
        if let Some(place) = std::path::Path::new(&start).ancestors().find(|p| p.is_dir()) {
            d = d.set_directory(place);
        }
        d.blocking_pick_folder().and_then(|f| f.into_path().ok()).map(|p| p.to_string_lossy().into_owned())
    };
    tauri::async_runtime::spawn_blocking(ask).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn act(core: State<'_, Core>, run: i64, action: String, task: Option<String>, note: Option<String>) -> Reply {
    with(core, move |e| {
        e.act(run, &action, task.as_deref(), &note.unwrap_or_default())?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
async fn role(core: State<'_, Core>, role: String, ai: String, model: String, effort: String) -> Reply {
    with(core, move |e| {
        e.set_role(&role, &ai, &model, &effort)?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
fn restart(app: AppHandle) {
    app.request_restart();
}

/// This PC, plus Windows notifications when you are not looking at Fusion.
struct Desktop(Arc<OnceLock<AppHandle>>);

impl World for Desktop {
    fn notify(&self, title: &str, text: &str) {
        // A copy that tries things on other data stays silent. Windows would also show it as "PowerShell",
        // because only the installed Fusion is known there by its name and icon.
        if std::env::var_os("FUSION_DATA").is_some() {
            return;
        }
        let Some(app) = self.0.get() else { return };
        let looking = app.get_webview_window("main").is_some_and(|w| w.is_focused().unwrap_or(false));
        if !looking {
            let _ = app.notification().builder().title(title).body(text).show();
        }
    }
}

/// Short on purpose: Windows refuses files deep inside long folder names.
fn data_folder() -> PathBuf {
    std::env::var_os("FUSION_DATA").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_else(|| "C:\\".into())).join("fusion-data")
    })
}

fn open_core(app: &Arc<OnceLock<AppHandle>>) -> Core {
    let apart = std::env::var_os("FUSION_DATA").is_some(); // other data: nothing to share
    let only_one = TcpListener::bind(("127.0.0.1", 8765)).ok();
    if only_one.is_none() && !apart {
        let why = "The first version of Fusion is still open. Close its black window, then restart.";
        return Core { engine: Err(why.into()), _only_one: None };
    }
    let engine = Engine::open(&data_folder(), agents::all(), Box::new(Desktop(app.clone()))).map(Arc::new);
    if let Ok(e) = &engine {
        e.start();
    }
    Core { engine: engine.map_err(|e| format!("Fusion could not open its data. {e}")), _only_one: only_one }
}

/// Seen once: the window was gone but the program stayed, and it would keep Fusion from opening again.
/// Every step is saved as it happens and running programs end with this one, so a hard stop loses nothing.
fn end_for_sure() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(12));
            std::process::abort();
        });
    });
}

fn main() {
    if fusion_engine::connect::worker() {
        return; // this one only runs a conversation with a connected AI
    }
    let handle = Arc::new(OnceLock::new());
    let for_setup = handle.clone();
    let mut builder = tauri::Builder::default();
    if std::env::var_os("FUSION_DATA").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = (w.unminimize(), w.show(), w.set_focus());
            }
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            let _ = for_setup.set(app.handle().clone());
            app.manage(open_core(&for_setup));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![state, diff, create, act, role, manage, pick_folder, restart])
        .build(tauri::generate_context!())
        .expect("Fusion could not open its window")
        .run(|app, event| {
            if matches!(event, RunEvent::Exit | RunEvent::WindowEvent { event: tauri::WindowEvent::CloseRequested { .. }, .. }) {
                end_for_sure();
            }
            if let RunEvent::Exit = event {
                if let Ok(e) = &app.state::<Core>().engine {
                    e.close(); // unfinished steps start again the next time
                }
            }
        });
}
