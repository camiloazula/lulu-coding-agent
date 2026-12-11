//! The `lulu-app` binary: opens the window. Everything lives in the library,
//! so the headless screenshot test drives the same views.

// The debug binary links GPUI with full debug info, and Apple's linker says
// its unwind table is too large to encode compactly: a note about how fast an
// unwinding panic is, not a fault, and nothing the app's code can change.
#![allow(linker_messages, reason = "ld notes the size of GPUI's unwind table")]

fn main() -> std::process::ExitCode {
    // First: in launcher mode this process is a sandboxed command's
    // (`capability_io::sandbox`) and never returns from here.
    lulu_sdk::capabilities::io::sandbox::enter();
    match lulu_app::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            // The window is not up, so the terminal that started the app is
            // the one place left to say why.
            #[expect(clippy::print_stderr, reason = "no window to show the error in")]
            {
                eprintln!("lulu-app: {error:#}");
            }
            std::process::ExitCode::from(2)
        }
    }
}
