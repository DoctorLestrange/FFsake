pub mod command_builder;
pub mod cpu_affinity;
pub mod ffprobe;
pub mod models;
pub mod persistence;
pub mod runner_core;
pub mod single_instance;

pub const APP_NAME: &str = "FFsake";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const ORG_NAME: &str = "FFsake";
