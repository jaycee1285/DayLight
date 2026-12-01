//! Shared DayLight rules. Platform I/O and rendering belong in client adapters.
//!
//! Domain edits prepare text in memory. Storage policy verifies platform adapter
//! commits; the engine serializes loading, commands, undo and owned snapshots.
//! The optional filesystem adapter serves desktop. Shared theme decoding is pure;
//! the paired JNI transport lives in daylight-android.

pub mod commands;
pub mod context;
pub mod creation;
pub mod day;
pub mod document;
pub mod engine;
mod fields;
pub mod habits;
pub mod recurrence;
pub mod storage;
pub mod themes;
