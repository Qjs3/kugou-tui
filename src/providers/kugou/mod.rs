//! Kugou protocol module.
//!
//! P0/P1 scope: the daily VIP claim flow re-implemented from e-cells' public
//! Rust engine (`kugou/signer.rs`, `kugou/session.rs`, `services/youth.rs`).
//! Full online catalogue/login/download are intentionally out of scope here;
//! the `MusicProvider` for Kugou will be layered on the same signer/session.

pub mod auth;
pub mod client;
pub mod cloud;
pub mod crypto;
pub mod provider;
pub mod session;
pub mod signer;
pub mod vip;

pub use auth::KugouAuthBackend;
pub use client::{KgRequest, KugouClient, SigType};
pub use cloud::{CloudListRef, CloudSyncOutcome, CloudSyncState, KugouCloudApi};
pub use provider::KugouProvider;
pub use session::KugouSession;
pub use vip::KugouVipApi;
