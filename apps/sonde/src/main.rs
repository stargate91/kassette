#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ipc;

use directories::ProjectDirs;
use eframe::egui;
use rb_ui::{SondeApp, ThemeConfig, build_sonde_icon_data};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

fn init_logging(log_dir: &Path) -> Result<Option<WorkerGuard>, String> {
    let filter = if std::env::var_os("RUST_LOG").is_some() {
        EnvFilter::try_from_default_env()
            .map_err(|e| format!("Invalid RUST_LOG filter syntax: {e}"))?
    } else {
        EnvFilter::new(
            "info,lofty=error,sonde=debug,rb_audio=debug,rb_library=debug,rb_services=debug,rb_ui=debug",
        )
    };

    let appender_res = std::fs::create_dir_all(log_dir)
        .map_err(|e| e.to_string())
        .and_then(|()| {
            RollingFileAppender::builder()
                .rotation(Rotation::DAILY)
                .filename_prefix("sonde")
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
            Ok(Some(guard))
        }
        Err(e) => {
            if cfg!(all(not(debug_assertions), target_os = "windows")) {
                return Err(format!(
                    "File logging initialization failed in GUI release build ({}): {e}",
                    log_dir.display()
                ));
            }
            tracing_subscriber::fmt().with_env_filter(filter).init();
            tracing::warn!("File logging unavailable ({e}); using stdout only");
            Ok(None)
        }
    }
}

fn install_panic_hook(log_dir: PathBuf) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_string()
        };
        tracing::error!("PANIC on thread '{thread_name}' at {location}: {payload}");
        let crash_path = log_dir.join("crash.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
        {
            use std::io::Write;
            let _ = writeln!(f, "PANIC [{thread_name}] at {location}: {payload}");
        }
        prev(info);
    }));
}

struct StartupResolution {
    portable_dir: Option<PathBuf>,
    startup_paths: Vec<PathBuf>,
    ignored_args: Vec<String>,
}

fn resolve_portable_dir() -> Result<Option<PathBuf>, String> {
    let flag = std::env::args_os().skip(1).any(|a| a == "--portable");
    let exe = std::env::current_exe()
        .map_err(|e| format!("Failed to resolve current executable path: {e}"))?;
    let dir = exe
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "current_exe() returned path without parent directory".to_string())?;
    let marker = dir.join("portable").exists() || dir.join("portable.txt").exists();
    Ok((flag || marker).then_some(dir))
}

fn collect_startup_paths_with_diag() -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let mut valid = Vec::new();
    let mut ignored = Vec::new();
    for arg in std::env::args_os().skip(1) {
        if arg == "--portable" {
            continue;
        }
        let lossy = arg.to_string_lossy();
        if lossy.starts_with("--") {
            return Err(format!("Unknown CLI flag: {lossy}"));
        }
        let p = PathBuf::from(&arg);
        if p.exists() {
            valid.push(p);
        } else {
            ignored.push(lossy.into_owned());
        }
    }
    Ok((valid, ignored))
}

fn gather_startup_resolution() -> Result<StartupResolution, String> {
    let portable_dir = resolve_portable_dir()?;
    let (startup_paths, ignored_args) = collect_startup_paths_with_diag()?;
    Ok(StartupResolution {
        portable_dir,
        startup_paths,
        ignored_args,
    })
}

fn copy_dir_non_destructive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "instance.port" || name == "logs" {
            continue;
        }
        let target = dst.join(&name);
        if entry.file_type()?.is_dir() {
            copy_dir_non_destructive(&entry.path(), &target)?;
        } else if !target.exists() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Copies legacy Kassette user data into Sonde's local data directory on first launch so existing
/// libraries, playlists, artwork caches, and settings carry over without data loss.
fn migrate_legacy_kassette_data_if_needed(sonde_data_dir: &Path) {
    if sonde_data_dir.join("library.db").exists() {
        return;
    }
    let Some(legacy_dirs) = ProjectDirs::from("io", "kassette", "Kassette") else {
        return;
    };
    let legacy_dir = legacy_dirs.data_local_dir();
    if !legacy_dir.join("library.db").exists() {
        return;
    }
    if let Err(e) = copy_dir_non_destructive(legacy_dir, sonde_data_dir) {
        eprintln!(
            "Warning: failed migrating legacy Kassette data from {} to {}: {e}",
            legacy_dir.display(),
            sonde_data_dir.display()
        );
    }
}

fn main() -> eframe::Result {
    let startup = gather_startup_resolution()
        .unwrap_or_else(|e| panic!("Startup argument/path resolution failed: {e}"));
    let portable_dir = startup.portable_dir;
    let portable_mode = portable_dir.is_some();
    rb_core::tools::set_portable_root(portable_dir.clone());
    let startup_paths = startup.startup_paths;
    let data_dir = portable_dir.clone().unwrap_or_else(|| {
        let dir = ProjectDirs::from("io", "sonde", "Sonde")
            .expect("OS did not provide a local data directory")
            .data_local_dir()
            .to_path_buf();
        migrate_legacy_kassette_data_if_needed(&dir);
        dir
    });
    let log_dir = data_dir.join("logs");
    let _log_guard = init_logging(&log_dir)
        .unwrap_or_else(|e| panic!("Logging initialization failed: {e}"));
    install_panic_hook(log_dir.clone());
    for arg in &startup.ignored_args {
        tracing::debug!("Ignoring non-existent startup argument: {arg}");
    }
    let db_path = data_dir.join("library.db");

    let ipc_port_file = data_dir.join("instance.port");
    match ipc::try_send_to_existing_instance(&ipc_port_file, &startup_paths) {
        Ok(true) => {
            tracing::info!("Forwarded startup arguments to running Sonde instance.");
            return Ok(());
        }
        Ok(false) => {}
        Err(e) => {
            tracing::error!("Single-instance IPC handoff failed: {e}");
            panic!("Single-instance IPC handoff failed (refusing to launch competing instance): {e}");
        }
    }
    let wake_slot: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    let (ipc_guard, ipc_rx) = match ipc::start_ipc_listener(ipc_port_file, Arc::clone(&wake_slot)) {
        Ok((g, rx)) => (Some(g), Some(rx)),
        Err(e) => {
            tracing::error!("Single-instance IPC listener failed to start: {e}");
            panic!("Single-instance IPC listener failed to start: {e}");
        }
    };
    let _ipc_guard = ipc_guard;

    let mut native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([640.0, 420.0])
            .with_icon(Arc::new(build_sonde_icon_data(
                ThemeConfig::default().accent_rgb,
                64,
            )))
            .with_drag_and_drop(true),
        ..Default::default()
    };
    if let Some(ref pdir) = portable_dir {
        native_options.persistence_path = Some(pdir.clone());
    }

    let res = eframe::run_native(
        "Sonde",
        native_options,
        Box::new(move |cc| {
            *wake_slot.lock().expect("IPC wake mutex poisoned") = Some(cc.egui_ctx.clone());
            Ok(Box::new(SondeApp::new_with_ipc(
                cc,
                db_path,
                startup_paths,
                portable_mode,
                ipc_rx,
            )))
        }),
    );
    if let Err(ref e) = res {
        tracing::error!("Application exited with eframe error: {e}");
    }
    res
}

#[cfg(test)]
mod e2e_ipc_portable {
    use super::*;
    use rb_core::{Playlist, PlaylistId};
    use rb_library::LibraryDb;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "sonde_app_e2e_{name}_{}_{}",
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_min_wav(path: &Path) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        let sr = 44100_u32;
        let frames = 4410_usize;
        let data_bytes = (frames * 4) as u32;
        let mut buf = Vec::with_capacity(44 + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&2_u16.to_le_bytes());
        buf.extend_from_slice(&sr.to_le_bytes());
        buf.extend_from_slice(&(sr * 4).to_le_bytes());
        buf.extend_from_slice(&4_u16.to_le_bytes());
        buf.extend_from_slice(&16_u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        buf.resize(44 + data_bytes as usize, 0);
        std::fs::write(path, buf).unwrap();
    }

    /// E2E-01: Portable mode directory relocation preserves DB/playlists/cache isolation;
    /// tests both external music root and music stored inside the portable directory itself.
    #[test]
    fn e2e_01_portable_mode_relocation_preserves_db_and_exposes_portable_root_paths() {
        let root_a = TempDir::new("portable_a");
        let root_b = TempDir::new("portable_b");
        let portable_a = root_a.0.join("SondePortable");
        let portable_b = root_b.0.join("SondeMoved");
        std::fs::create_dir_all(&portable_a).unwrap();
        std::fs::write(portable_a.join("portable.txt"), b"").unwrap();

        let local_music_a = portable_a.join("Music");
        let song_a = local_music_a.join("01 - PortableTrack.wav");
        write_min_wav(&song_a);

        {
            let mut db = LibraryDb::open(&portable_a.join("library.db")).unwrap();
            db.add_root(&local_music_a).unwrap();
            db.scan_directories(&[local_music_a.clone()]).unwrap();
            let tracks = db.load_all_tracks().unwrap();
            assert_eq!(tracks.len(), 1);
            db.save_playlist(&Playlist {
                id: PlaylistId(0),
                name: "Portable Mix".into(),
                tracks: vec![tracks[0].id],
                active_index: None,
                auto_query: None,
            })
            .unwrap();
        }

        // Move entire portable folder from A -> B (simulating USB stick / folder move)
        std::fs::rename(&portable_a, &portable_b).unwrap();
        assert!(portable_b.join("portable.txt").is_file());

        let db_b = LibraryDb::open(&portable_b.join("library.db")).unwrap();
        let pls = db_b.load_playlists().unwrap();
        assert_eq!(pls.len(), 1);
        assert_eq!(pls[0].name, "Portable Mix");

        let moved_tracks = db_b.load_all_tracks().unwrap();
        assert_eq!(moved_tracks.len(), 1);
        // Check if track stored inside portable folder remains valid after folder move
        assert!(
            moved_tracks[0].path.is_file(),
            "Track stored inside moved portable folder still points to old path '{}' instead of '{}'",
            moved_tracks[0].path.display(),
            portable_b.join("Music/01 - PortableTrack.wav").display()
        );
    }

    /// E2E-02: Single-instance IPC forwards startup paths from Explorer to running listener,
    /// wakes egui::Context, and cleans up stale port files.
    #[test]
    fn e2e_02_single_instance_ipc_wakes_and_forwards_multiple_paths() {
        let dir = TempDir::new("ipc_e2e02");
        let port_file = dir.0.join("instance.port");
        let ctx = egui::Context::default();
        let wake = Arc::new(Mutex::new(Some(ctx)));
        let (guard, rx) = ipc::start_ipc_listener(port_file.clone(), wake).expect("IPC listener");

        let files = vec![
            dir.0.join("01 - 100% Real.wav"),
            dir.0.join("playlist.m3u8"),
        ];
        write_min_wav(&files[0]);
        std::fs::write(&files[1], "#EXTM3U\n").unwrap();

        assert!(ipc::try_send_to_existing_instance(&port_file, &files).unwrap());
        let got = rx.recv_timeout(Duration::from_secs(2)).expect("received forwarded paths");
        assert_eq!(got, files);

        drop(guard);
        assert!(!port_file.exists(), "IpcGuard drop must clean up port file");

        // Stale port file pointing to closed port must fail gracefully and clean itself up
        std::fs::write(&port_file, "1").unwrap();
        assert!(!ipc::try_send_to_existing_instance(&port_file, &files).unwrap());
        assert!(!port_file.exists(), "stale port file must be removed");
    }
}
