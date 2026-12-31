//! dvm.run's SDK: command sessions or supplied programs, and point-in-time inspection.
//!
//! ```no_run
//! # async fn example() -> dvm_run::Result<()> {
//! let client = dvm_run::Client::from_env()?;
//! let sandbox = client.create_sandbox("alpine:3.20").command(["echo", "hello"]).await?;
//! assert_eq!(sandbox.wait().await?, 0);
//! assert_eq!(sandbox.output().await?.stdout.bytes(), b"hello\n");
//! let point = sandbox.seek_end().await?;
//! println!("{:?}", point.stat("/etc/os-release").await?.kind);
//! # Ok(())
//! # }
//! ```
mod calls;
mod client;
mod command;
mod controller;
mod desktop;
mod error;
mod events;
mod input;
mod point;
mod runtime;
mod sandbox;
mod sandbox_session;
pub mod screen;

pub use client::{Client, Controller, DEFAULT_API_URL, outlasting};
#[cfg(not(target_arch = "wasm32"))]
pub use client::{LoggedIn, credentials_path, login, save_key};
#[cfg(not(target_arch = "wasm32"))]
pub use controller::ArtifactDownload;
pub use controller::ScreenSize;
pub use desktop::{DesktopInput, desktop_request};
pub use dvm_api as api;
pub use error::{Error, Result};
pub use events::Events;
pub use input::Input;
pub use sandbox::{
    Branch, Sandbox, SandboxBuilder, SandboxPoint, SeekBuilder, Service, StatBuilder, StepBuilder,
};

pub use command::{
    Command, CommandLine, CommandResult, RunBuilder, StartBuilder, WriteFileBuilder,
};
