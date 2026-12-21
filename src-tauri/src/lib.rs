mod identity;
#[cfg(any(feature = "desktop", test))]
mod interpret;
#[cfg(any(feature = "desktop", test))]
mod local_ai;
mod media;
mod model;
mod net;
mod nip05;
mod nostr;
mod scrape;
mod store;
mod updates;

#[cfg(feature = "desktop")]
pub mod desktop;

pub use model::*;
pub use nip05::{Nip05Document, Nip05Setup, Nip05State, Nip05Status};
pub use store::Store;
pub use updates::UpdateCheck;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Error(pub(crate) String);
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self(format!("Client database error: {e}"))
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self("Invalid client data".into())
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self(format!("Local storage error: {e}"))
    }
}
pub(crate) fn fail(message: impl Into<String>) -> Error {
    Error(message.into())
}
pub(crate) fn now() -> u64 {
    ::nostr::Timestamp::now().as_secs()
}
