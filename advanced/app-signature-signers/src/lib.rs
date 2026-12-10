//! Example WalletConnect Verify v4 App Signature signer services.
//!
//! A service holds the app's signing key (AWS KMS) and signs a WalletConnect request only when
//! the app's own policy says the request is a legitimate interaction with the app. See
//! README.md for the format, GUARANTEES.md for what the policies guarantee, and
//! CONTRIBUTING-APP.md for adding an app.

pub mod abi;
pub mod apps;
pub mod chains;
pub mod config;
pub mod engine;
pub mod filters;
pub mod jwt;
pub mod policy;
pub mod request;
pub mod server;
pub mod signer;
pub mod simulate;
