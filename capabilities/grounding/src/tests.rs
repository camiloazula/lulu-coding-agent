use super::*;

fn read_obs(path: &str, ok: bool) -> Observation {
    Observation {
        tool: "read".into(),
        target: Some(path.into()),
        ok,
        unchanged: false,
        effect: ShellEffect::Nothing,
        hints: Vec::new(),
        exit: None,
        diagnostic: None,
        hits: None,
    }
}
fn write_obs(path: &str, ok: bool) -> Observation {
    Observation {
        tool: "write".into(),
        target: Some(path.into()),
        ok,
        unchanged: false,
        effect: ShellEffect::Nothing,
        hints: Vec::new(),
        exit: None,
        diagnostic: None,
        hits: None,
    }
}
fn unchanged_write_obs(path: &str) -> Observation {
    Observation {
        unchanged: true,
        ..write_obs(path, true)
    }
}
fn bash_obs(cmd: &str, exit: i32, diag: &str) -> Observation {
    Observation {
        tool: "bash".into(),
        target: Some(cmd.into()),
        ok: true,
        unchanged: false,
        effect: ShellEffect::Ran,
        hints: verify_hints(cmd),
        exit: Some(exit),
        diagnostic: Some(diag.into()),
        hits: None,
    }
}

mod edits_and_install;
mod finish_gates;
mod private_registries;
mod r11;
mod r12;
mod unit;
