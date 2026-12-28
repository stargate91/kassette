use crate::jobs::{BgJobMsg, DbWriteMsg, DbWriter, spawn_db_writer};
use crossbeam_channel::Sender;
use rb_library::{LibraryDb, LibraryError};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use tracing::{error, warn};

/// Owns the synchronous library SQLite handle alongside the async single-writer worker thread.
pub(crate) struct DbRuntime {
    pub(crate) path: PathBuf,
    pub(crate) conn: LibraryDb,
    pub(crate) writer: Option<DbWriter>,
    writer_dead: Arc<AtomicBool>,
    writer_join: Option<JoinHandle<()>>,
}

impl DbRuntime {
    pub(crate) fn open(path: PathBuf, bg_tx: Sender<BgJobMsg>) -> Self {
        let conn = LibraryDb::open(&path).expect("failed to open library database");
        let writer_dead = Arc::new(AtomicBool::new(false));
        let (writer, writer_join) =
            spawn_db_writer(path.clone(), bg_tx, Arc::clone(&writer_dead))
                .expect("failed to start DB writer");
        Self {
            path,
            conn,
            writer: Some(writer),
            writer_dead,
            writer_join: Some(writer_join),
        }
    }

    pub(crate) fn clone_writer(&self) -> Option<DbWriter> {
        if self.writer_dead.load(Ordering::Acquire) {
            None
        } else {
            self.writer.clone()
        }
    }

    pub(crate) fn enqueue(&self, msg: DbWriteMsg) -> bool {
        let Some(w) = self.clone_writer() else {
            warn!("Rejecting DB write message: DB writer thread unavailable");
            return false;
        };
        if !w.send(msg) {
            self.writer_dead.store(true, Ordering::Release);
            return false;
        }
        true
    }

    pub(crate) fn write_sync<T: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut LibraryDb) -> Result<T, LibraryError> + Send + 'static,
    ) -> Result<T, LibraryError> {
        let Some(writer) = self.clone_writer() else {
            return Err(LibraryError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "DB writer worker is stopped or dead",
            )));
        };
        let res = writer.exec_sync(f);
        if let Err(LibraryError::Io(ref io)) = res
            && io.kind() == std::io::ErrorKind::BrokenPipe
        {
            self.writer_dead.store(true, Ordering::Release);
        }
        res
    }

    /// Signals the DB writer thread to exit after flushing pending queued writes and joins it.
    pub(crate) fn shutdown(&mut self) {
        if let Some(writer) = self.writer.take()
            && !writer.send(DbWriteMsg::Shutdown)
        {
            warn!("Failed to send Shutdown to DB writer (already exited)");
        }
        if let Some(j) = self.writer_join.take()
            && j.join().is_err()
        {
            error!("DB writer thread panicked during shutdown");
        }
    }
}

