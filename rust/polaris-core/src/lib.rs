//! Polaris core: everything except pixels.
//!
//! - [`model`] / [`store`]: projects, threads and messages, saved as JSON.
//! - [`provider`]: drivers that run Claude Code, Codex and OpenCode and turn their
//!   protocols into [`provider::AgentEvent`]s.
//! - [`sandbox`]: runs an agent inside a bubblewrap container so it can only
//!   touch the project folder.

pub mod acp_registry;
pub mod addresses;
pub mod agy_usage;
pub mod attachment;
pub mod background;
pub mod board;
pub mod browser;
pub mod calendar;
pub mod catalog;
pub mod changed;
pub mod checkpoint;
pub mod combined;
pub mod commands;
pub mod compaction;
pub mod context;
pub mod diff;
pub mod discord;
pub mod editors;
pub mod file_links;
pub mod files;
pub mod find_file;
pub mod find_said;
pub mod find_text;
pub mod font;
pub mod forgejo;
pub mod clock;
pub mod clone;
pub mod clone_many;
pub mod git;
pub mod go_on;
pub mod gone;
pub mod history;
pub mod import;
pub mod keywords;
mod left_out;
pub mod lineage;
pub mod marks;
pub mod instance;
pub mod model;
pub mod notify;
pub mod own_icon;
pub mod own_pull;
pub mod platform;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod ports;
pub mod processes;
pub mod provider;
pub mod publish;
pub mod pulls;
mod pins;
pub mod plan;
pub mod questions;
pub mod queue;
pub mod quota;
pub mod recall;
pub mod remark;
pub mod remote;
pub mod review;
pub mod rewind;
pub mod roblox;
pub mod sandbox;
pub mod screen;
pub mod scripts;
pub mod setup;
pub mod schedule;
pub mod saving;
pub mod settle;
pub mod ship;
pub mod skills;
pub mod snapshot;
pub mod source_control;
pub mod stash;
pub mod storage;
pub mod store;
pub mod streaming;
pub mod subagent;
pub mod system_notes;
pub mod table;
pub mod takeover;
pub mod team;
pub mod terminal;
pub mod themes;
pub mod thread_usage;
pub mod titles;
pub mod todo;
pub mod unseen;
pub mod update;
pub mod usage;
pub mod worktree;
pub mod writing;
