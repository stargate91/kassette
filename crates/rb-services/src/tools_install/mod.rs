mod detect;
mod installer;

pub use detect::{ExternalToolStatus, detect_external_tools, mpv_library_filenames};
pub use installer::install_external_tools;

