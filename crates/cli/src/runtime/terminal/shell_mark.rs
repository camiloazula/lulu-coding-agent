use std::{
    env,
    io::{self, Write},
};

pub(super) const FINALTERM_COMMAND_FINISHED_OK: &[u8] = b"\x1b]133;D;0\x07";

pub(super) fn finish_terminal_app_shell_command_mark<W: Write>(writer: &mut W) -> io::Result<()> {
    let term_program = env::var("TERM_PROGRAM").ok();
    write_shell_command_finished_for_terminal_app(writer, term_program.as_deref())
}

pub(super) fn write_shell_command_finished_for_terminal_app<W: Write>(
    writer: &mut W,
    term_program: Option<&str>,
) -> io::Result<()> {
    if term_program != Some("Apple_Terminal") {
        return Ok(());
    }

    // Terminal.app shows bracket-like margin marks for the active OSC 133
    // command range. LULU deliberately draws on the normal screen, so close
    // that semantic range before the inline TUI owns the display.
    writer.write_all(FINALTERM_COMMAND_FINISHED_OK)?;
    writer.flush()
}
