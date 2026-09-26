use super::*;

fn read_obs(path: &str, ok: bool) -> Observation {
    Observation {
        tool: "read".into(),
        target: Some(path.into()),
        ok,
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
        exit: None,
        diagnostic: None,
        hits: None,
    }
}
fn bash_obs(cmd: &str, exit: i32, diag: &str) -> Observation {
    Observation {
        tool: "bash".into(),
        target: Some(cmd.into()),
        ok: true,
        exit: Some(exit),
        diagnostic: Some(diag.into()),
        hits: None,
    }
}

mod edits_and_install;
mod finish_gates;
mod r11;
mod unit;
