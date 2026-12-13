mod ipc;

use directories::ProjectDirs;
use eframe::egui;
use rb_ui::RustbarApp;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

fn init_logging(log_dir: &Path) -> Option<WorkerGuard> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,rb_audio=debug,rb_library=debug,rb_ui=debug"));

    let appender_res = std::fs::create_dir_all(log_dir)
        .map_err(|e| e.to_string())
        .and_then(|()| {
            RollingFileAppender::builder()
                .rotation(Rotation::DAILY)
                .filename_prefix("kassette")
                .filename_suffix("log")
                .max_log_files(7)
                .build(log_dir)
                .map_err(|e| e.to_string())
        });

    match appender_res {
        Ok(appender) => {
            let (non_blocking, guard) = tracing_appender::non_blocking(appender);
            tracing_subscriber::registry()
                .with(filter)
                .with(tracing_subscriber::fmt::layer())
                .with(
                    tracing_subscriber::fmt::layer()
                        .with_ansi(false)
                        .with_writer(non_blocking),
                )
                .init();
            tracing::info!("File logging active in {}", log_dir.display());
            Some(guard)
        }
        Err(e) => {
            tracing_subscriber::fmt().with_env_filter(filter).init();
            tracing::warn!("File logging unavailable ({e}); using stdout only");
            None
        }
    }
}

fn resolve_portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    let flag = std::env::args_os().skip(1).any(|a| a == "--portable");
    let marker = exe_dir.join("portable").exists() || exe_dir.join("portable.txt").exists();
    (flag || marker).then(|| exe_dir.to_path_buf())
}

fn collect_startup_paths() -> Vec<PathBuf> {
    std::env::args_os()
        .skip(1)
        .filter(|a| a != "--portable")
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect()
}

fn migrate_legacy_db(new_db: &Path) {
    if new_db.exists() {
        return;
    }
    let Some(old_dirs) = ProjectDirs::from("io", "rustbar", "rustbar2026") else {
        return;
    };
    let old_db = old_dirs.data_local_dir().join("library.db");
    if old_db.is_file()
        && let Some(parent) = new_db.parent()
        && std::fs::create_dir_all(parent).is_ok()
    {
        match std::fs::copy(&old_db, new_db) {
            Ok(_) => tracing::info!("Migrated legacy library.db from {}", old_db.display()),
            Err(e) => tracing::warn!("Failed to migrate legacy library.db: {e}"),
        }
    }
}

fn main() -> eframe::Result {
    let portable_dir = resolve_portable_dir();
    let portable_mode = portable_dir.is_some();
    let startup_paths = collect_startup_paths();
    let data_dir = portable_dir.clone().unwrap_or_else(|| {
        ProjectDirs::from("io", "kassette", "Kassette")
            .map(|d| d.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
    });
    let log_dir = data_dir.join("logs");
    let _log_guard = init_logging(&log_dir);
    let db_path = data_dir.join("library.db");
    if !portable_mode {
        migrate_legacy_db(&db_path);
    }

    let ipc_port_file = data_dir.join("instance.port");
    if ipc::try_send_to_existing_instance(&ipc_port_file, &startup_paths) {
        tracing::info!("Forwarded startup arguments to running Kassette instance.");
        return Ok(());
    }
    let wake_slot: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    let ipc_res = ipc::start_ipc_listener(ipc_port_file, Arc::clone(&wake_slot));
    let (_ipc_guard, ipc_rx) = match ipc_res {
        Some((g, rx)) => (Some(g), Some(rx)),
        None => (None, None),
    };

    let mut native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([640.0, 420.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    if let Some(ref pdir) = portable_dir {
        native_options.persistence_path = Some(pdir.clone());
    }

    eframe::run_native(
        "Kassette",
        native_options,
        Box::new(move |cc| {
            if let Ok(mut guard) = wake_slot.lock() {
                *guard = Some(cc.egui_ctx.clone());
            }
            Ok(Box::new(RustbarApp::new_with_ipc(
                cc,
                db_path,
                startup_paths,
                portable_mode,
                ipc_rx,
            )))
        }),
    )
}
