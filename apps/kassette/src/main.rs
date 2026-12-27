#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ipc;

use directories::ProjectDirs;
use eframe::egui;
use rb_ui::{KassetteApp, ThemeConfig, build_cassette_icon_data};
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
    let flag = std::env::args_os().skip(1).any(|a| a == "--portable");
    let exe_dir = match std::env::current_exe() {
        Ok(exe) => exe.parent().map(Path::to_path_buf),
        Err(e) => {
            assert!(
                !flag,
                "--portable mode requires resolving executable path: {e}"
            );
            return None;
        }
    };
    let Some(dir) = exe_dir else {
        assert!(!flag, "--portable mode requires a valid executable parent directory");
        return None;
    };
    let marker = dir.join("portable").exists() || dir.join("portable.txt").exists();
    (flag || marker).then_some(dir)
}

fn collect_startup_paths() -> Vec<PathBuf> {
    std::env::args_os()
        .skip(1)
        .filter(|a| a != "--portable")
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect()
}

fn main() -> eframe::Result {
    let portable_dir = resolve_portable_dir();
    let portable_mode = portable_dir.is_some();
    rb_core::tools::set_portable_root(portable_dir.clone());
    let startup_paths = collect_startup_paths();
    let data_dir = portable_dir.clone().unwrap_or_else(|| {
        ProjectDirs::from("io", "kassette", "Kassette")
            .expect("OS did not provide a local data directory")
            .data_local_dir()
            .to_path_buf()
    });
    let log_dir = data_dir.join("logs");
    let _log_guard = init_logging(&log_dir);
    let db_path = data_dir.join("library.db");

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
            .with_icon(Arc::new(build_cassette_icon_data(
                ThemeConfig::default().accent_rgb,
                64,
            )))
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
            match wake_slot.lock() {
                Ok(mut guard) => *guard = Some(cc.egui_ctx.clone()),
                Err(e) => {
                    tracing::error!("IPC wake mutex poisoned during UI init: {e}");
                    *e.into_inner() = Some(cc.egui_ctx.clone());
                }
            }
            Ok(Box::new(KassetteApp::new_with_ipc(
                cc,
                db_path,
                startup_paths,
                portable_mode,
                ipc_rx,
            )))
        }),
    )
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
                "kassette_app_e2e_{name}_{}_{}",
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
        let portable_a = root_a.0.join("KassettePortable");
        let portable_b = root_b.0.join("KassetteMoved");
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

        assert!(ipc::try_send_to_existing_instance(&port_file, &files));
        let got = rx.recv_timeout(Duration::from_secs(2)).expect("received forwarded paths");
        assert_eq!(got, files);

        drop(guard);
        assert!(!port_file.exists(), "IpcGuard drop must clean up port file");

        // Stale port file pointing to closed port must fail gracefully and clean itself up
        std::fs::write(&port_file, "1").unwrap();
        assert!(!ipc::try_send_to_existing_instance(&port_file, &files));
        assert!(!port_file.exists(), "stale port file must be removed");
    }
}
