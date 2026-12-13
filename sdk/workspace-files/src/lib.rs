//! Files in the workspace, below `capabilities-core`: `workspace_fs`, the one
//! way to traverse, read and write them without following a symlink out of the
//! workspace (with its git, path, walk and locked JSONL helpers), and `attach`,
//! which turns an image file into a message part. `capabilities-core` re-exports
//! both modules: a caller names them there.

pub mod attach;
pub mod workspace_fs;
