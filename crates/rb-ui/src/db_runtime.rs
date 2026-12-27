use crate::jobs::{BgJobMsg, DbWriteMsg, DbWriter, spawn_db_writer};
use crossbeam_channel::Sender;
use rb_library::{LibraryDb, LibraryError};
use std::path::PathBuf;
use std::thread::JoinHandle;
use tracing::{error, warn};

/// Owns the synchronous library SQLite handle alongside the async single-writer worker thread.
pub(crate) struct DbRuntime {
    pub(crate) path: PathBuf,
    pub(crate) conn: LibraryDb,
    pub(crate) writer: Option<DbWriter>,
    writer_join: Option<JoinHandle<()>>,
}

impl DbRuntime {
    pub(crate) fn open(path: PathBuf, bg_tx: Sender<BgJobMsg>) -> Self {
        let conn = LibraryDb::open(&path).expect("failed to open library database");
        let (writer, writer_join) =
            spawn_db_writer(path.clone(), bg_tx).expect("failed to start DB writer");
        Self {
            path,
            conn,
            writer: Some(writer),
            writer_join: Some(writer_join),
        }
    }

    pub(crate) fn clone_writer(&self) -> Option<DbWriter> {
        self.writer.clone()
    }

    pub(crate) fn enqueue(&self, msg: DbWriteMsg) -> bool {
        let Some(ref w) = self.writer else {
            warn!("Dropping DB write message: DB writer thread unavailable");
            return false;
        };
        w.send(msg)
    }

    pub(crate) fn write_sync<T: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut LibraryDb) -> Result<T, LibraryError> + Send + 'static,
    ) -> Result<T, LibraryError> {
        if let Some(ref writer) = self.writer {
            writer.exec_sync(f)
        } else {
            f(&mut self.conn)
        }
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

