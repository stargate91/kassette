pub mod client;
pub mod config;

pub use crate::md5::md5_hex;
pub use client::{
    AuthSessionPoll, BatchScrobbleReport, LastfmError, auth_get_session, auth_get_token,
    parse_batch_scrobble_response, scrobble_batch, sign_params, update_now_playing,
};
pub use config::{LastfmConfig, LastfmCredentials};

