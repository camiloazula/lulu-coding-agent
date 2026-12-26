//! Each shape in which a tool shows a private key behind a prefix, and what
//! must stay beside it. The keys are made up, and built from parts.

use std::time::{Duration, Instant};

use model::{Message, Part};

use crate::{scrub_messages, scrub_text};

const MARK: &str = "[redacted:private_key]";

/// What the body of a made-up key holds, on every line of it.
const BODY: &str = "Zm9yZ2VkS2V5";

fn begin(label: &str) -> String {
    ["-----BEGIN ", label, "PRIVATE KEY-----"].concat()
}

fn end(label: &str) -> String {
    ["-----END ", label, "PRIVATE KEY-----"].concat()
}

/// A line of 64 characters of base64, told from the next by `n`.
fn body(n: usize) -> String {
    format!("{}{n:04}", BODY.repeat(5))
}

/// A whole key's lines.
fn key(label: &str) -> Vec<String> {
    vec![begin(label), body(1), body(2), body(3), end(label)]
}

/// An encrypted key in the old PEM form, with its armour headers.
fn encrypted_key() -> Vec<String> {
    let mut lines = key("RSA ");
    lines.splice(
        1..1,
        [
            "Proc-Type: 4,ENCRYPTED".to_string(),
            "DEK-Info: AES-128-CBC,0123456789ABCDEF0123456789ABCDEF".to_string(),
            String::new(),
        ],
    );
    lines
}

fn pgp_block() -> Vec<String> {
    vec![
        ["-----BEGIN PGP ", "PRIVATE KEY BLOCK-----"].concat(),
        "Version: GnuPG v2".to_string(),
        "Comment: made up".to_string(),
        String::new(),
        body(1),
        body(2),
        "=Ab12".to_string(),
        ["-----END PGP ", "PRIVATE KEY BLOCK-----"].concat(),
    ]
}

fn ssh_com_key() -> Vec<String> {
    vec![
        ["---- BEGIN SSH2 ENCRYPTED ", "PRIVATE KEY ----"].concat(),
        "Comment: \"made up\"".to_string(),
        body(1),
        body(2),
        ["---- END SSH2 ENCRYPTED ", "PRIVATE KEY ----"].concat(),
    ]
}

/// A `PuTTY` key file: what stands around its private lines stays.
fn putty_file() -> Vec<String> {
    vec![
        "PuTTY-User-Key-File-3: ssh-ed25519".to_string(),
        "Encryption: none".to_string(),
        "Public-Lines: 1".to_string(),
        "AAAAC3NzaC1lZDI1NTE5".to_string(),
        ["Private-", "Lines: 2"].concat(),
        body(1),
        body(2),
        "Private-MAC: 00ff".to_string(),
    ]
}

/// `lines`, each after the prefix `prefix` gives its number.
fn prefixed(lines: &[String], prefix: impl Fn(usize) -> String) -> String {
    let lines = lines.iter().enumerate();
    let lines: Vec<String> = lines
        .map(|(i, line)| format!("{}{line}\n", prefix(i + 1)))
        .collect();
    lines.concat()
}

fn read_shape(lines: &[String]) -> String {
    prefixed(lines, |n| format!("{n}: "))
}

/// The shapes a tool writes a file's lines in.
fn shapes(lines: &[String]) -> Vec<(&'static str, String)> {
    let at = |prefix: fn(usize) -> String| prefixed(lines, prefix);
    vec![
        ("read", read_shape(lines)),
        ("read from line 7", at(|n| format!("{}: ", n + 6))),
        ("cat -n", at(|n| format!("{n:>6}\t"))),
        ("cat -n past 9", at(|n| format!("{:>6}\t", n + 7))),
        ("grep -n", at(|n| format!("{}:", n + 8))),
        ("grep -n context", {
            at(|n| format!("{}{}", n + 8, if n == 1 { ':' } else { '-' }))
        }),
        ("grep over files", at(|_| "deploy/id_ed25519:".to_string())),
        (
            "grep -rn over files",
            at(|n| format!("keys/a.pem:{}:", n + 8)),
        ),
        ("grep -rn context", {
            at(|n| match n {
                1 => "keys/a-1.pem:9:".to_string(),
                n => format!("keys/a-1.pem-{}-", n + 8),
            })
        }),
        ("text_search", at(|n| format!("src/key.rs:{n}: "))),
        ("text_search in a test", {
            at(|n| match n {
                1 => "tests/key.rs:1 [test]: ".to_string(),
                n => format!("tests/key.rs-{n}- "),
            })
        }),
        ("text_search hits in a test", {
            at(|n| format!("tests/key.rs:{n} [test]: "))
        }),
        ("removed by a diff", at(|_| "-".to_string())),
        ("docker compose", at(|_| "web-1  | ".to_string())),
        (
            "a log's stamp",
            at(|n| format!("2026-12-26T10:00:{n:02}.{n}Z ")),
        ),
        (
            "syslog",
            at(|n| format!("Dec  6 10:00:{n:02} host app[12]: ")),
        ),
        ("a comment of slashes", at(|_| "// ".to_string())),
        ("a numbered, indented file", at(|n| format!("{n}:     "))),
        ("git blame of one commit", {
            at(|n| format!("a1b2c3d4 (Jane Doe 2024-01-02 10:00:00 +0200 {n:>2}) "))
        }),
        ("git blame west of Greenwich", {
            at(|n| format!("a1b2c3d4 (Jane Doe 2024-01-02 10:00:00 -0500 {n:>2}) "))
        }),
    ]
}

fn scrub(text: &str) -> String {
    let mut scrubbed = text.to_string();
    scrub_text(&mut scrubbed);
    scrubbed
}

fn assert_masked(name: &str, text: &str) -> String {
    let out = scrub(text);
    assert!(out.contains(MARK), "{name}: {out}");
    assert!(
        !out.contains(BODY) && !out.contains("=Ab12"),
        "{name}: {out}"
    );
    assert_eq!(scrub(&out), out, "{name}: a second pass changes it");
    out
}

#[test]
fn a_numbered_key_as_read_shows_it_is_masked() {
    let out = assert_masked("read", &read_shape(&key("")));
    assert_eq!(out, format!("1: {MARK}\n"));
}

#[test]
fn every_kind_of_key_is_masked_in_every_shape() {
    let kinds = [
        ("pkcs8", key("")),
        ("openssh", key("OPENSSH ")),
        ("encrypted", encrypted_key()),
        ("pgp", pgp_block()),
        ("ssh.com", ssh_com_key()),
        ("putty", putty_file()),
    ];
    for (kind, lines) in &kinds {
        for (shape, text) in shapes(lines) {
            assert_masked(&format!("{kind}, {shape}"), &text);
            assert_masked(
                &format!("{kind}, {shape}, CRLF"),
                &text.replace('\n', "\r\n"),
            );
            let indented = text.replace('\n', "\n    ");
            let indented = format!("    {indented}");
            assert_masked(&format!("{kind}, {shape}, indented"), &indented);
        }
    }
}

/// The mark stands from the opening to the key's end: the first line keeps its
/// prefix, and every byte before and after the key is as it was.
#[test]
fn what_stands_around_a_key_is_left_byte_for_byte() {
    for (label, lines) in [("lf", "\n"), ("crlf", "\r\n")] {
        let mut page = vec!["é🔑 notes".to_string()];
        page.extend(key("EC "));
        page.push("after ü".to_string());
        let text = read_shape(&page).replace('\n', lines);
        let expected = format!("1: é🔑 notes\n2: {MARK}\n7: after ü\n").replace('\n', lines);
        assert_eq!(scrub(&text), expected, "{label}");
    }
    // The four dashes of an SSH.com `END` line are its own, not a diff's sign.
    let text = prefixed(&ssh_com_key(), |n| format!("{n}:     "));
    assert_eq!(scrub(&text), format!("1:     {MARK}\n"));
    let mut putty = read_shape(&putty_file());
    scrub_text(&mut putty);
    assert_eq!(
        putty,
        format!(
            "1: PuTTY-User-Key-File-3: ssh-ed25519\n2: Encryption: none\n3: Public-Lines: 1\n\
             4: AAAAC3NzaC1lZDI1NTE5\n5: Private-Lines: 2\n6: {MARK}\n8: Private-MAC: 00ff\n"
        )
    );
}

#[test]
fn a_key_cut_short_is_masked_as_far_as_it_goes() {
    let text = read_shape(&[begin("RSA "), body(1), body(2)]);
    assert_eq!(assert_masked("no END", &text), format!("1: {MARK}\n"));
    let text = format!("{}done\n", read_shape(&[begin("RSA "), body(1)]));
    assert_eq!(scrub(&text), format!("1: {MARK}\ndone\n"));
}

#[test]
fn two_keys_in_one_page_are_two_marks() {
    let mut page = key("RSA ");
    page.push("between".to_string());
    page.extend(key("OPENSSH "));
    assert_eq!(
        scrub(&read_shape(&page)),
        format!("1: {MARK}\n6: between\n7: {MARK}\n")
    );
    // Keys whose prefixes differ, one after the other.
    let text = format!(
        "{}{}",
        prefixed(&key(""), |_| "a.pem:".to_string()),
        prefixed(&key(""), |_| "other/b.pem:".to_string())
    );
    assert_eq!(scrub(&text), format!("a.pem:{MARK}\nother/b.pem:{MARK}\n"));
}

/// A `.env` file or a source string opens the key in the middle of a line, and
/// the lines after it carry only the line number.
#[test]
fn a_key_that_opens_after_text_on_a_numbered_line_is_masked() {
    for opening in ["PRIVATE_KEY=\"", "  key: str = \"\"\"", "export TLS_KEY='"] {
        let mut lines = key("");
        lines[0] = format!("{opening}{}", lines[0]);
        for (shape, text) in [
            ("read", read_shape(&lines)),
            ("cat -n", prefixed(&lines, |n| format!("{:>6}\t", n + 8))),
            ("grep -rn", prefixed(&lines, |n| format!(".env:{}:", n + 8))),
        ] {
            assert_masked(&format!("{opening}, {shape}"), &text);
        }
    }
}

/// `git diff` shows a replaced key's `BEGIN` line as context, the old body as
/// removed and the new one as added.
#[test]
fn a_key_replaced_under_one_opening_is_masked() {
    let diff = format!(
        "@@ -1,4 +1,4 @@\n {}\n-{}\n-{}\n+{}\n+{}\n {}\n",
        begin(""),
        body(1),
        body(2),
        body(3),
        body(4),
        end("")
    );
    for (name, text) in [
        ("diff", diff.clone()),
        (
            "numbered diff",
            prefixed(&diff.lines().map(str::to_string).collect::<Vec<_>>(), |n| {
                format!("{n}: ")
            }),
        ),
    ] {
        assert_masked(name, &text);
    }
    // A removed key whose `END` line stays as context.
    let text = format!("-{}\n-{}\n {}\n", begin(""), body(1), end(""));
    assert_masked("removed opening", &text);
}

/// Two keys of one kind often begin with the same line, so a diff keeps it as
/// context. In an envelope that line must not be masked alone, with the
/// opening, before the lines after it are read.
#[test]
fn a_key_that_keeps_its_first_line_is_masked_whole_in_an_envelope() {
    let diff = format!(
        " {}\n {}\n-{}\n+{}\n {}\n",
        begin("OPENSSH "),
        body(1),
        body(2),
        body(3),
        end("OPENSSH ")
    );
    assert_masked("plain", &diff);
    let envelope = serde_json::json!({ "code": "ok", "data": { "output": diff } });
    let out = assert_masked("envelope", &envelope.to_string());
    let value: serde_json::Value = serde_json::from_str(&out).expect("still a document");
    assert_eq!(value["data"]["output"], format!(" {MARK}\n"), "{out}");
}

/// Armour headers may change with the body, and each is a line of the key.
#[test]
fn a_diff_of_an_encrypted_key_under_one_opening_is_masked() {
    let diff = format!(
        " {}\n Proc-Type: 4,ENCRYPTED\n-DEK-Info: AES-128-CBC,00AA\n\
         +DEK-Info: AES-128-CBC,11AA\n \n-{}\n+{}\n {}\n",
        begin("RSA "),
        body(1),
        body(2),
        end("RSA ")
    );
    assert_eq!(assert_masked("re-encrypted", &diff), format!(" {MARK}\n"));
}

/// Where a key is written in quoted source, a diff's sign stands among the
/// blanks before the quote.
#[test]
fn a_changed_line_of_a_key_in_quoted_source_is_masked() {
    let quoted = |sign: char, line: String| format!("{sign}    \"{line}\\n\",\n");
    let diff = [
        quoted(' ', begin("")),
        quoted(' ', body(1)),
        quoted('-', body(2)),
        quoted('+', body(3)),
        quoted(' ', end("")),
    ]
    .concat();
    assert_masked("source diff", &diff);
    let lines: Vec<String> = diff.lines().map(str::to_string).collect();
    assert_masked("numbered source diff", &read_shape(&lines));
}

/// `paste` and `diff -y` set a file's lines in columns. A document writes a tab
/// as `\t`, which the guard takes for a line end; the string it stands for holds
/// a tab, which is none.
#[test]
fn a_key_in_a_column_is_masked_in_a_document() {
    type Row = fn(&str) -> String;
    let rows: [(&str, Row); 4] = [
        ("paste of two keys", |line| format!("{line}\t{line}\n")),
        ("a column before the key", |line| format!("word\t{line}\n")),
        ("a column after the key", |line| format!("{line}\tword\n")),
        ("diff -y", |line| format!("{line:<64}\t{line}\n")),
    ];
    let columns = rows.map(|(name, row)| {
        let columns: String = key("RSA ").iter().map(|line| row(line)).collect();
        (name, columns)
    });
    // The same word on the first rows is a prefix to follow, as far as it goes.
    let words = ["ab", "ab", "cde", "x1", "foo"];
    let rows = words.iter().zip(key("RSA "));
    let grouped: Vec<String> = rows
        .map(|(word, line)| format!("{word}\t{line}\n"))
        .collect();
    let grouped = grouped.concat();
    for (name, columns) in columns.into_iter().chain([("words that change", grouped)]) {
        let text = format!("{columns}after\n");
        assert_masked(name, &text);
        let envelope = serde_json::json!({ "code": "ok", "data": { "output": text } });
        let out = assert_masked(name, &envelope.to_string());
        let value: serde_json::Value = serde_json::from_str(&out).expect("still a document");
        let shown = value["data"]["output"].as_str().expect("the output");
        assert!(shown.ends_with("\nafter\n"), "{name}: {out}");
    }
}

/// Read with its tabs as line ends, `cat -n` would show a number as a line of
/// base64: a key cut short must not go on into the line after it for that.
#[test]
fn a_numbered_key_cut_short_takes_no_line_after_it() {
    let lines = [begin(""), body(1), "exit 1".to_string()];
    let text = prefixed(&lines, |n| format!("{n:>6}\t"));
    assert_eq!(scrub(&text), format!("     1\t{MARK}\n     3\texit 1\n"));
}

/// `text_search` marks a hit in test code, and not a line of context.
#[test]
fn a_key_among_the_hits_and_context_of_a_test_is_masked() {
    let text = format!(
        "tests/k.rs:1 [test]: {}\ntests/k.rs-2- {}\ntests/k.rs:3 [test]: {}\n\
         tests/k.rs-4- {}\ntests/k.rs:5 [test]: {}\n",
        begin(""),
        body(1),
        body(2),
        body(3),
        end("")
    );
    assert_masked("hits and context", &text);
}

/// The first body line may begin as the name before the opening does: the
/// pattern is only what agreed up to the last mark.
#[test]
fn a_first_body_line_that_begins_as_the_name_does_not_end_a_key() {
    let text = format!(
        "1: MY_KEY=\"{}\n2: MIIE{}\n3: {}\n4: {}\n",
        begin(""),
        BODY.repeat(5),
        body(1),
        body(2)
    );
    assert_eq!(
        assert_masked("MY_KEY", &text),
        format!("1: MY_KEY=\"{MARK}\n")
    );
}

/// Only what `read`, `grep` and `text_search` write is a note of lines left out:
/// another heading ends a key, and what follows it stays.
#[test]
fn a_heading_of_another_kind_ends_a_key() {
    let text = format!("{}\n{}\n--- stderr ---\nfailed\n", begin(""), body(1));
    assert_eq!(scrub(&text), format!("{MARK}\n--- stderr ---\nfailed\n"));
}

/// `nl` numbers no blank line: it writes blanks in the number's place.
#[test]
fn a_blank_line_a_tool_leaves_unnumbered_does_not_end_a_key() {
    let lines = pgp_block();
    let text: String = lines
        .iter()
        .enumerate()
        .map(|(i, line)| match line.as_str() {
            "" => "       \n".to_string(),
            line => format!("{:>6}\t{line}\n", i + 1),
        })
        .collect();
    assert_masked("nl", &text);
}

#[test]
fn a_key_is_masked_across_what_a_tool_says_it_left_out() {
    let lines = key("RSA ");
    let numbered = read_shape(&lines);
    let numbered: Vec<&str> = numbered.lines().collect();
    let text = format!(
        "{}\n{}\n--- (40 lines elided) ---\n--- last 50 lines ---\n{}\n{}\n",
        numbered[0], numbered[1], numbered[3], numbered[4]
    );
    assert_masked("head and tail", &text);
    // A clamped excerpt, an offloaded result and a long command's output cut
    // through a line on each side, here inside the number of one and the body
    // of the other.
    for marker in [
        "…[90 chars omitted — narrow the range]…",
        "[… 1200 characters cut …]",
        "[1200 bytes omitted]",
    ] {
        for (before, after) in [("3: Zm9y", &body(3)[7..]), ("3", ": "), ("3:", &body(3))] {
            let text = format!(
                "{}\n{}\n{before}\n{marker}\n{after}\n{}\n{}\n",
                numbered[0], numbered[1], numbered[3], numbered[4]
            );
            assert_masked(&format!("{marker} at {before:?}"), &text);
        }
    }
    let grouped = format!("7:{}\n--\n8-{}\n9-{}\n", begin(""), body(1), body(2));
    assert_masked("a grep group separator", &grouped);
}

/// A CRLF key with armour headers is missed by the guard alone: it is read here
/// without its `\r`, with nothing before its lines.
#[test]
fn a_crlf_key_with_armour_headers_is_masked() {
    for lines in [encrypted_key(), pgp_block()] {
        let text = format!("before\r\n{}\r\nafter\r\n", lines.join("\r\n"));
        assert_eq!(
            assert_masked("CRLF", &text),
            format!("before\r\n{MARK}\r\nafter\r\n")
        );
    }
}

#[test]
fn a_header_no_key_follows_stays() {
    let header = begin("RSA ");
    let footer = end("RSA ");
    let pages = [
        format!("12: const HEADER: &str = \"{header}\";\n13: const FOOTER: &str = \"{footer}\";\n"),
        format!(
            "12:     \"{header}\",\n13:     \"Proc-Type: 4,ENCRYPTED\",\n14:     \"{footer}\",\n"
        ),
        format!("3: A PEM file opens with `{header}` and closes\n4: with `{footer}`.\n"),
        format!("src/pem.rs:9: //! The `{header}` line.\nsrc/pem.rs-10- //! Version: 4\n"),
        format!("-{header}\n-    short\n+{header}\n"),
        format!("{header}\r\n...\r\n{footer}\r\n"),
        format!("7: if line == \"{header}\" {{\n8:     return\n9: }}\n"),
        "1: Private-Lines: 3\n2: the private half, three lines of base64\n".to_string(),
    ];
    for page in pages {
        assert_eq!(scrub(&page), page);
    }
}

/// The `read` envelope is scrubbed string by string, and so is the message that
/// carries it to the provider.
#[test]
fn a_read_of_a_key_file_is_masked_in_its_envelope_and_its_message() {
    let excerpt = read_shape(&encrypted_key());
    let envelope = serde_json::json!({
        "code": "ok",
        "summary": "FILE id_rsa (lines 1-8 of 8)",
        "data": { "path": "id_rsa", "lines": 8, "excerpt": excerpt.trim_end() },
    });
    let text = serde_json::to_string_pretty(&envelope).expect("an envelope");
    let masked = |out: &str| {
        let value: serde_json::Value = serde_json::from_str(out).expect("still a document");
        assert_eq!(value["data"]["excerpt"], format!("1: {MARK}"), "{out}");
        assert_eq!(value["data"]["path"], "id_rsa");
    };
    masked(&scrub(&text));
    let mut messages = vec![Message::new(
        model::Role::User,
        vec![Part::ToolResult {
            call_id: "call".into(),
            content: text.into(),
        }],
    )];
    assert!(scrub_messages(&mut messages) > 0);
    let Part::ToolResult { content, .. } = &messages[0].parts[0] else {
        panic!("a tool result");
    };
    masked(content);
}

/// Pages that would be quadratic to a scan that restarts at each opening or
/// follows a long prefix on every line.
#[test]
fn hostile_pages_are_read_in_linear_time() {
    let header = begin("");
    let numbered: Vec<String> = vec![header.clone(); 20_000];
    let by_turns: String = [format!("a: {header}\n"), format!("b: {header}\n")]
        .concat()
        .repeat(10_000);
    let pages = [
        read_shape(&numbered),
        by_turns,
        format!("{}{header}\n{}", " ".repeat(500), "x\n".repeat(100_000)),
        format!("{}{header}\n{}", " ".repeat(1 << 20), "x\n".repeat(100_000)),
        format!("{}{header}\n{}", "1".repeat(1 << 20), "2\n".repeat(100_000)),
        format!("1: {header}{}", " PRIVATE KEY".repeat(100_000)),
        format!("1: {header}\n{}", "2: \n".repeat(100_000)),
        format!("1: {header}\n{}", "--\n…[x]…\n".repeat(50_000)),
        format!(
            "1: {header}\n{}",
            format!("2: {}\n", body(1)).repeat(20_000)
        ),
    ];
    let started = Instant::now();
    for page in &pages {
        let _ = scrub(page);
    }
    let took = started.elapsed();
    assert!(took < Duration::from_secs(60), "{took:?}");
}
