//! Shell syntax: a `bash` line read by its words, the way a shell reads it. It
//! reads no file; it only canonicalizes the paths a line names. The tokenizer
//! (`ShellLine`), what a line is to the guards and the io capability's hint
//! (`classify_shell_line`, `shell_hint_kind`), the cuts a `| head -N` made, and
//! the lines that are a `read`. `capabilities-core` re-exports all of it: a
//! caller names it there.

mod shell_cut;
mod shell_kind;
mod shell_line;
pub mod shell_read;

pub use shell_cut::{head_cuts, HeadCut};
pub use shell_kind::{
    classify_shell_line, first_shell_command, is_shell_inspection_command, runs_inspection_program,
    shell_hint_kind, strip_leading_cd, ShellHintKind, ShellLineKind, SHELL_FILTER_COMMANDS,
    SHELL_INSPECTION_COMMANDS,
};
pub use shell_line::{
    is_share_or_device, shell_line_redirects_to_file, shell_line_words, shell_line_writes_file,
    sole_plain_command, ShellLine, ShellScope,
};
