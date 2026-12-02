//! Mural's Steam access: sign-in and downloads through DepotDownloader.
//!
//! SteamCMD and its Podman container were replaced: DepotDownloader signs in
//! the way the Steam client does (QR code, or password then approval in the
//! Steam app or a Steam Guard code), keeps a session token rather than a
//! password, and runs with a private state folder, so it never touches a
//! desktop Steam client.

pub mod depot;

pub use depot::{DepotDownloader, OutputParser, SignIn, SignInEvent, SignInMethod, WALLPAPER_ENGINE_APP};
