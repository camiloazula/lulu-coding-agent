//! The hook runner's tests: arguments, the scrub, the wire and the bounds of a reply.

use std::ffi::OsString;

use serde_json::json;

use super::*;

#[test]
fn arguments_expand_after_the_command_only() {
    let command = vec![
        "${PLUGIN_ROOT}/x".to_owned(),
        "--data=${PLUGIN_DATA}/f".to_owned(),
        "${PLUGIN_ROOT}".to_owned(),
    ];
    let args = expand_args(&command, Path::new("/p/root"), Path::new("/p/data"));
    assert_eq!(args, vec!["--data=/p/data/f", "/p/root"]);
}

#[test]
fn the_scrub_names_lulu_variables_provider_keys_and_the_stores_names() {
    let inherited = ["LULU_HOME", "lulu_lower", "PATH", "HOME"].map(OsString::from);
    let names = scrubbed_names(inherited, &["GROQ_KEY".to_owned()], None);
    for gone in [
        "LULU_HOME",
        "lulu_lower",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "GROQ_KEY",
    ] {
        assert!(names.contains(&OsString::from(gone)), "{gone} stays");
    }
    for stays in ["PATH", "HOME"] {
        assert!(!names.contains(&OsString::from(stays)), "{stays} goes");
    }
}

/// A hook with no sandbox, or in one that hides credentials, gets no secret
/// variable, whatever `bash_pass_env` lists; with hiding off it gets them.
#[test]
fn the_scrub_takes_secret_variables_unless_hiding_is_off() {
    let inherited = ["DATABASE_URL", "PGPASSWORD", "db_password", "EDITOR"].map(OsString::from);
    let hiding = Settings {
        enabled: false,
        pass_env: vec!["DATABASE_URL".to_owned()],
        ..Settings::default()
    };
    for settings in [None, Some(&hiding)] {
        let names = scrubbed_names(inherited.clone(), &[], settings);
        for gone in ["DATABASE_URL", "PGPASSWORD", "db_password"] {
            assert!(names.contains(&OsString::from(gone)), "{gone} stays");
        }
        assert!(!names.contains(&OsString::from("EDITOR")));
    }
    let open = Settings {
        secrets: false,
        ..Settings::default()
    };
    let names = scrubbed_names(inherited, &[], Some(&open));
    assert!(!names.contains(&OsString::from("DATABASE_URL")));
    assert!(names.contains(&OsString::from("OPENAI_API_KEY")));
}

fn line(value: &Value) -> Vec<u8> {
    format!("{value}\n").into_bytes()
}

#[test]
fn the_wire_is_checked_in_the_documented_order() {
    let ok = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 1, "x": 5}});
    assert_eq!(validate::<Value>(&line(&ok)).reply().unwrap()["x"], 5);

    let failed = |bytes: &[u8]| validate::<Value>(bytes).failure().cloned().unwrap();
    assert_eq!(failed(b""), Reason::NoReply);
    assert_eq!(failed(b"\n  \n"), Reason::NoReply);
    let two = [line(&ok), line(&ok)].concat();
    assert_eq!(failed(&two), Reason::ExtraOutput);
    assert!(matches!(failed(b"nope\n"), Reason::BadJson(_)));
    assert!(matches!(failed(&[0xff, 0xfe, b'\n']), Reason::BadJson(_)));
    // Step 3 before 4 before 5: each wrong thing is named by its own step.
    let both_wrong = json!({"jsonrpc": "1.0", "id": 2, "result": {}, "error": {}});
    assert_eq!(
        failed(&line(&both_wrong)),
        Reason::Protocol(ProtocolError::NotJsonRpc)
    );
    let id_and_both = json!({"jsonrpc": "2.0", "id": 2, "result": {}, "error": {}});
    assert_eq!(
        failed(&line(&id_and_both)),
        Reason::Protocol(ProtocolError::IdMismatch)
    );
    let both = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 9}, "error": {}});
    assert_eq!(
        failed(&line(&both)),
        Reason::Protocol(ProtocolError::ResultAndError)
    );
    let error_and_bad_result =
        json!({"jsonrpc": "2.0", "id": 1, "error": {"code": 7, "message": "m"}});
    assert_eq!(
        failed(&line(&error_and_bad_result)),
        Reason::RpcError {
            code: 7,
            message: "m".to_owned()
        }
    );
    let v2 = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocol": 2}});
    assert_eq!(
        failed(&line(&v2)),
        Reason::Protocol(ProtocolError::Version(2))
    );
    let none = json!({"jsonrpc": "2.0", "id": 1, "result": {}});
    assert_eq!(
        failed(&line(&none)),
        Reason::Protocol(ProtocolError::Version(0))
    );
    // A line a viewer would call wrapped is still one line.
    assert!(validate::<Value>(&[b"\n".as_slice(), &line(&ok)].concat())
        .reply()
        .is_some());
}

#[test]
fn a_hooks_own_text_is_bounded_and_has_no_control_characters() {
    let long = format!("\u{1b}[2J{}", "m".repeat(5 * MAX_DETAIL));
    let error = json!({"jsonrpc": "2.0", "id": 1, "error": {"code": 1, "message": long}});
    let Some(Reason::RpcError { message, .. }) =
        validate::<Value>(&line(&error)).failure().cloned()
    else {
        panic!("an error reply is an RpcError");
    };
    assert!(message.starts_with("?[2J"), "{message}");
    assert_eq!(message.chars().count(), MAX_DETAIL + 1);
    // A parse error quoting the reply is bounded the same way.
    let variant = json!({"jsonrpc": "2.0", "id": 1,
        "result": {"protocol": 1, "action": format!("\u{7}{}", "v".repeat(1000))}});
    let Some(Reason::BadJson(detail)) =
        validate::<capabilities_core::plugin_wire::BeforeTurnReply>(&line(&variant))
            .failure()
            .cloned()
    else {
        panic!("a bad variant is BadJson");
    };
    assert!(detail.chars().count() <= MAX_DETAIL + 1, "{detail}");
    assert!(!detail.chars().any(char::is_control), "{detail}");
}

#[test]
fn a_reply_over_the_cap_is_extra_output() {
    let big = vec![b'a'; MAX_STDOUT + 1];
    assert_eq!(
        validate::<Value>(&big).failure(),
        Some(&Reason::ExtraOutput)
    );
}
