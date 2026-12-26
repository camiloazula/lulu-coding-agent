//! A text that begins with JSON documents: what stays, what is scrubbed and
//! what the text is afterwards. Every secret is a made-up value.

use std::sync::MutexGuard;

use capabilities_core::RecoverPoisonedLock;
use serde_json::{json, Value};

use crate::tests::OPTION_LOCK;
use crate::*;

fn defaults() -> MutexGuard<'static, ()> {
    let guard = OPTION_LOCK.lock().recover_poisoned();
    set_options(Options::default());
    guard
}

fn scrub(text: &str) -> String {
    let _options = defaults();
    let mut scrubbed = text.to_string();
    scrub_text(&mut scrubbed);
    scrubbed
}

/// The scrubbed text of a document, which is a document still and which a
/// second scrub leaves alone.
fn scrubbed_document(text: &str) -> String {
    let once = scrub(text);
    assert!(
        serde_json::from_str::<Value>(&once).is_ok(),
        "not JSON any more: {once}"
    );
    assert_eq!(scrub(&once), once, "a second scrub changed it");
    once
}

fn password() -> String {
    ["hunter", "22"].concat()
}

fn api_key() -> String {
    ["sk-ant-api03-", "aB3dEf6GhIjKlM9nOpQrStUvWxYz12cD"].concat()
}

/// The envelope a `read` of `lines` answers with, its lines numbered from
/// `first`.
fn excerpt(first: usize, lines: &[&str]) -> Value {
    let content: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(index, line)| format!("{}: {line}", first + index))
        .collect();
    json!({"code": "ok", "summary": "READ src/lib.rs",
           "data": {"path": "src/lib.rs", "content": content.join("\n")}})
}

/// The content of a scrubbed excerpt.
fn scrubbed_content(envelope: &Value) -> String {
    let out = scrubbed_document(&envelope.to_string());
    let value: Value = serde_json::from_str(&out).expect("a document");
    value["data"]["content"].as_str().expect("content").into()
}

/// A value ends at white space, and a line end written `\n` is none: read as
/// written, `true,` and the next line's number were one value.
#[test]
fn a_numbered_excerpt_of_source_stays_byte_for_byte() {
    let envelope = excerpt(
        378,
        &[
            "            secrets::Rule::ApiKey => true,",
            "            secrets::Rule::GenericSecret => true,",
            "            secrets::Rule::Jwt => false,",
            "    api_key: Option<String>,",
            "    model_name: String,",
            "    let token = self.token;",
            "    password: password,",
        ],
    );
    for text in [
        envelope.to_string(),
        serde_json::to_string_pretty(&envelope).expect("pretty"),
    ] {
        let _options = defaults();
        let mut scrubbed = text.clone();
        assert_eq!(scrub_text(&mut scrubbed), 0, "{scrubbed}");
        assert_eq!(scrubbed, text);

        let mut messages = vec![Message::new(
            model::Role::User,
            vec![Part::ToolResult {
                call_id: "r1".into(),
                content: text.as_str().into(),
            }],
        )];
        assert_eq!(scrub_messages(&mut messages), 0);
        let Part::ToolResult { content, .. } = &messages[0].parts[0] else {
            panic!("a tool result");
        };
        assert_eq!(&**content, text);
    }
}

#[test]
fn a_secret_in_an_excerpt_is_scrubbed_and_the_lines_stay() {
    let assignment = format!("PASSWORD={}", password());
    let quoted = format!("let key = \"{}\";", api_key());
    let compose = ["POSTGRES_PASSWORD: ", "mysecretpassword"].concat();
    let content = scrubbed_content(&excerpt(
        1,
        &[&assignment, &quoted, &compose, "POSTGRES_DB: app"],
    ));
    assert_eq!(
        content,
        "1: PASSWORD=[redacted:generic_secret]\n\
         2: let key = \"[redacted:api_key]\";\n\
         3: POSTGRES_PASSWORD: [redacted:generic_secret]\n\
         4: POSTGRES_DB: app"
    );
}

/// A string alone has lost the name that made it a secret.
#[test]
fn a_value_under_a_secret_key_is_scrubbed() {
    let token = ["q8Zr", "Lm2Tx9Wv"].concat();
    let auth = ["ZGVwbG95", "OnMzY3JldC1wYXNz"].concat();
    let twilio = ["9f8e7d6c5b4a3928", "1706f5e4d3c2b1a0"].concat();
    for (document, expected) in [
        (
            format!(r#"{{"password":"{}"}}"#, password()),
            r#"{"password":"[redacted:generic_secret]"}"#.to_string(),
        ),
        (
            format!(r#"{{"api_key": "{token}", "name": "x"}}"#),
            r#"{"api_key": "[redacted:generic_secret]", "name": "x"}"#.to_string(),
        ),
        (
            format!(
                "{{\"password\": {}, \"port\": 5432}}",
                ["4815", "1623"].concat()
            ),
            r#"{"password": "[redacted:generic_secret]", "port": 5432}"#.to_string(),
        ),
        (
            format!(r#"{{"auths":{{"registry.acme-corp.io":{{"auth":"{auth}"}}}}}}"#),
            r#"{"auths":{"registry.acme-corp.io":{"auth":"[redacted:basic_auth]"}}}"#.to_string(),
        ),
        (
            format!(r#"{{"twilio_auth_token":"{twilio}"}}"#),
            r#"{"twilio_auth_token":"[redacted:api_key]"}"#.to_string(),
        ),
        (
            format!(r#"{{"token":"{}"}}"#, api_key()),
            r#"{"token":"[redacted:api_key]"}"#.to_string(),
        ),
    ] {
        assert_eq!(scrubbed_document(&document), expected);
    }
}

fn aws_secret() -> String {
    ["wJalrXUtnFEMI/K7MDENG/", "bPxRfiCYzq4Tr8LmNp"].concat()
}

/// The name makes these secrets, and the string holds more than the token.
#[test]
fn a_named_secret_with_something_beside_it_is_scrubbed() {
    let auth = ["ZGVwbG95", "OnMzY3JldC1wYXNz"].concat();
    let twilio = ["9f8e7d6c5b4a3928", "1706f5e4d3c2b1a0"].concat();
    let letters = ["fwnhquhy", "ztvsii"].concat();
    for (key, secret, beside) in [
        ("auth", auth, "\n"),
        ("aws_secret_access_key", aws_secret(), " "),
        ("aws_secret_access_key", aws_secret(), " # rotated"),
        ("twilio_auth_token", twilio, " "),
        ("DB_PASSWORD", letters.clone(), "\t"),
        ("token", letters, "\u{200b}"),
    ] {
        let mut document = serde_json::Map::new();
        document.insert(key.into(), format!("{secret}{beside}").into());
        let out = scrubbed_document(&Value::from(document).to_string());
        assert!(
            !out.contains(&secret),
            "{key} with {beside:?} is left: {out}"
        );
    }
}

/// Neither string says on its own that it holds a secret.
#[test]
fn a_secret_seen_only_across_strings_is_scrubbed() {
    let id = ["AKIAQ7ZT3K", "LM5NPR2VWX"].concat();
    let body = [
        "AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnk",
        "Vzrm0SdG6UOoqKLsabgH5C9okWi0d",
    ]
    .concat();
    let pretty = |value: Value| serde_json::to_string_pretty(&value).expect("pretty");
    for (document, secret) in [
        (json!([id, aws_secret()]).to_string(), aws_secret()),
        (pretty(json!(["Private-Lines: 1", body])), body),
    ] {
        let out = scrubbed_document(&document);
        assert!(!out.contains(&secret), "{out}");
    }
}

/// The guard reads a password on into the header of a key after it, as one
/// finding: the key is taken out from its header, the password in its string.
#[test]
fn a_key_after_a_password_leaves_the_document_whole() {
    let begin = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
    let end = ["-----END ", "PRIVATE KEY-----"].concat();
    let body = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtz";
    let entry = format!("machine git.acme.io login bob password {}", password());
    let key = [begin.as_str(), body, &end].join("\n");
    let document = json!({"note": entry, "key": key}).to_string();
    assert_eq!(
        scrubbed_document(&document),
        "{\"note\":\"machine git.acme.io login bob password [redacted:generic_secret]\",\
         \"key\":\"[redacted:private_key]\"}"
    );
}

/// A shape that is a bare number gets its mark as a string, and a Stripe test
/// key stays where the text is read as a whole too.
#[test]
fn the_shapes_read_across_strings_keep_the_document_and_the_exemptions() {
    let digits = ["9081726354453627", "1809081726354453"].concat();
    assert_eq!(
        scrubbed_document(&format!(r#"{{"twilio_auth_token": {digits}}}"#)),
        r#"{"twilio_auth_token": "[redacted:api_key]"}"#
    );
    let test_key = ["sk_test_", "4eC39HqLyjWZpL4eC39HqLyj"].concat();
    let document = json!({"key": test_key}).to_string();
    assert_eq!(scrubbed_document(&document), document);
}

/// A secret that is only a part of a value leaves the rest of it: a name such
/// as `text` or `token` must not hand a whole document to one mark.
#[test]
fn a_secret_inside_a_longer_value_takes_only_itself() {
    let lines = format!("first\nPASSWORD={}\nlast", password());
    assert_eq!(
        scrubbed_document(&json!({"text": lines}).to_string()),
        r#"{"text":"first\nPASSWORD=[redacted:generic_secret]\nlast"}"#
    );
}

/// The guard's own reading of a name and its value still holds.
#[test]
fn a_label_a_reference_or_a_stand_in_under_a_secret_key_stays() {
    for document in [
        r#"{"password":"Password"}"#,
        r#"{"client_secret":"${CLIENT_SECRET}"}"#,
        r#"{"api_key":"your-api-key-here"}"#,
        r#"{"password":"a phrase with spaces"}"#,
        r#"{"next_token":"q8ZrLm2Tx9Wv"}"#,
        r#"{"max_tokens":100000,"token":null,"secret":true}"#,
        r#"{"token":["a",{"password":""}]}"#,
        r#"{"password":["hunter22x"],"token":{"a":"q8ZrLm2Tx9Wv"}}"#,
        r#"[{"password":{}},"hunter22x",{"password":null},"hunter22x"]"#,
        r#"[{"password":true},"hunter22x",{"password":false},"hunter22x"]"#,
    ] {
        assert_eq!(scrubbed_document(document), document);
    }
}

#[test]
fn a_document_inside_a_string_is_read_as_one() {
    let inner = json!({"password": password(), "keep": "a\nb"}).to_string();
    let outer = json!({"content": [{"type": "text", "text": inner}]}).to_string();
    let out: Value = serde_json::from_str(&scrubbed_document(&outer)).expect("a document");
    assert_eq!(
        out["content"][0]["text"],
        r#"{"password":"[redacted:generic_secret]","keep":"a\nb"}"#
    );
}

#[test]
fn a_secret_in_a_key_or_a_bare_number_is_scrubbed() {
    let token = ["ghp_", "0123456789abcdefghijklmnopqrstuvwxyz1"].concat();
    assert_eq!(
        scrubbed_document(&format!(r#"{{"{token}": 1}}"#)),
        r#"{"[redacted:api_key]": 1}"#
    );
    let card = ["41111111", "11111111"].concat();
    assert_eq!(
        scrubbed_document(&format!(r#"[{card}, {{"card": {card}}}, 17]"#)),
        r#"["[redacted:credit_card]", {"card": "[redacted:credit_card]"}, 17]"#
    );
}

#[test]
fn a_private_key_is_scrubbed_in_one_string_or_split_over_an_array() {
    let begin = ["-----BEGIN OPENSSH ", "PRIVATE KEY-----"].concat();
    let end = ["-----END OPENSSH ", "PRIVATE KEY-----"].concat();
    let body = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtz";
    let lines = [begin.as_str(), body, &end].join("\n");
    let whole = json!({"data": {"content": lines}}).to_string();
    let split = serde_json::to_string_pretty(&json!([begin, body, body, end])).expect("pretty");
    // The first string holds the header and enough of the body to be a key
    // on its own.
    let halved = serde_json::to_string_pretty(&json!([format!("{begin}\n{body}"), body, end]))
        .expect("pretty");
    for document in [whole, split, halved] {
        let out = scrubbed_document(&document);
        assert!(out.contains("[redacted:private_key]"), "{out}");
        assert!(!out.contains("b3BlbnNz"), "the body is left in: {out}");
    }
}

/// A stored value is found as the text it stands for, not as it is escaped.
#[test]
fn a_learned_secret_with_a_quote_and_a_line_end_is_scrubbed() {
    let value = ["json-learned \"quo", "ted\"\nsecond half"].concat();
    assert!(learn_secret(&value));
    let document = json!({"error": format!("bad key: {value}!")}).to_string();
    assert_eq!(
        scrubbed_document(&document),
        r#"{"error":"bad key: [redacted:stored_secret]!"}"#
    );
}

/// Only a string something was taken out of is written again.
#[test]
fn every_other_byte_of_a_document_stays() {
    let document = |value: &str| {
        format!(
            "{{ \"a\" :1.0e5,\n\t\"a\": 123456789012,\"caf\\u00e9\":\"\\/usr\\/bin\",\r\n \
             \"note\" : \"\\u00e9\\n\" , \"password\":   \"{value}\" ,\"b\":[ ] }}\n"
        )
    };
    assert_eq!(
        scrubbed_document(&document(&password())),
        document("[redacted:generic_secret]")
    );
}

#[test]
fn the_count_is_the_rules_that_matched_across_the_strings() {
    let _options = defaults();
    let mut one = json!([api_key(), api_key()]).to_string();
    assert_eq!(scrub_text(&mut one), 1);
    let mut two = json!([api_key(), {"password": password()}]).to_string();
    assert_eq!(scrub_text(&mut two), 2);
}

/// `\u005c` writes a backslash that costs a few bytes a level and not twice
/// as many, so a short text can hold strings in strings without end.
#[test]
fn a_document_nested_past_the_limit_is_scrubbed_as_text() {
    let mut document = json!([format!("key {} end", api_key())]).to_string();
    for _ in 0..200 {
        document = format!(
            "[\"{}\"]",
            document.replace('\\', "\\u005c").replace('"', "\\u0022")
        );
    }
    let out = scrubbed_document(&document);
    assert!(!out.contains(&api_key()), "the key is left in");

    let deep = format!("{}\"{}\"{}", "[".repeat(5000), api_key(), "]".repeat(5000));
    assert!(!scrub(&deep).contains(&api_key()), "the key is left in");
}

/// A note after an array, or a log of one document a line: each document is
/// still read as one, and the bytes between them stay.
#[test]
fn documents_that_begin_a_text_are_read_as_documents() {
    let lines = "1:     secrets::Rule::GenericSecret => true,\n2:     api_key: Option<String>,";
    let clean = json!([{"text": lines}]).to_string();
    let secret = json!({"password": password(), "text": lines}).to_string();
    let masked = secret.replace(&password(), "[redacted:generic_secret]");
    for after in ["", "\n(a note)", " \r\n(a note)\n"] {
        let text = format!("{clean}{after}");
        assert_eq!(scrub(&text), text);
    }
    assert_eq!(
        scrub(&format!("  {clean}\r\n\n{secret}\n{clean}\n")),
        format!("  {clean}\r\n\n{masked}\n{clean}\n")
    );
    assert_eq!(
        scrub(&format!("{secret}\nPASSWORD={}\n", password())),
        format!("{masked}\nPASSWORD=[redacted:generic_secret]\n")
    );
    let many = format!("{clean}\n").repeat(5000);
    assert_eq!(scrub(&many), many);
}

#[test]
fn a_text_that_does_not_begin_with_a_document_is_scrubbed_as_text() {
    for text in [
        format!("{{\"a\": 1}} and\nPASSWORD={}", password()),
        format!("{{\"a\": 1}}\nPASSWORD={}", password()),
        format!("[section]\nPASSWORD={}", password()),
        format!("{{ \"password\": \"{}\"", password()),
    ] {
        let out = scrub(&text);
        assert!(out.contains("[redacted:generic_secret]"), "{out}");
    }
    assert_eq!(scrub("  \n "), "  \n ");
    assert_eq!(scrub("{"), "{");
}
