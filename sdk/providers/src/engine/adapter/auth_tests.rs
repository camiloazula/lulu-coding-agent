//! The auth header tests: a key sent as its protocol says, and only through the shared helper.

use super::*;

#[test]
fn auth_headers_follow_the_protocol_and_only_include_a_nonempty_key() {
    let client = reqwest::Client::new();
    let empty = SecretString::from("");
    let key = SecretString::from("secret");
    let cases = [
        (BackendProtocol::OpenAi, None, None, None),
        (BackendProtocol::OpenAi, Some(&empty), None, None),
        (
            BackendProtocol::OpenAi,
            Some(&key),
            Some("Bearer secret"),
            None,
        ),
        (BackendProtocol::Anthropic, None, None, Some("2023-06-01")),
        (
            BackendProtocol::Anthropic,
            Some(&empty),
            None,
            Some("2023-06-01"),
        ),
        (
            BackendProtocol::Anthropic,
            Some(&key),
            None,
            Some("2023-06-01"),
        ),
    ];

    for (provider, api_key, authorization, version) in cases {
        let request = authorize(provider, client.get("https://example.com"), api_key)
            .build()
            .expect("build request");
        assert_eq!(
            request
                .headers()
                .get(reqwest::header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok()),
            authorization
        );
        assert_eq!(
            request
                .headers()
                .get("x-api-key")
                .and_then(|value| value.to_str().ok()),
            (provider == BackendProtocol::Anthropic
                && api_key.is_some_and(|key| !key.expose_secret().is_empty()))
            .then_some("secret")
        );
        assert_eq!(
            request
                .headers()
                .get("anthropic-version")
                .and_then(|value| value.to_str().ok()),
            version
        );
    }
}

#[test]
fn provider_sources_do_not_apply_auth_outside_the_shared_helper() {
    fn visit(
        directory: &std::path::Path,
        root: &std::path::Path,
        files: &mut Vec<std::path::PathBuf>,
    ) {
        for entry in std::fs::read_dir(directory).expect("read providers source directory") {
            let entry = entry.expect("read providers source entry");
            let kind = entry.file_type().expect("read providers source entry type");
            if kind.is_dir() {
                visit(&entry.path(), root, files);
            } else if kind.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "rs")
            {
                let path = entry.path();
                let relative = path.strip_prefix(root).expect("source under root");
                // The adapter, and this file, whose cases write what the scan looks for.
                let exempt = ["engine/adapter.rs", "engine/adapter/auth_tests.rs"];
                if !exempt
                    .iter()
                    .any(|file| relative == std::path::Path::new(file))
                {
                    files.push(path);
                }
            }
        }
    }

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    visit(&root, &root, &mut files);
    assert!(
        !files.is_empty(),
        "providers source tree contains Rust files"
    );
    for file in files {
        let source = std::fs::read_to_string(&file)
            .unwrap_or_else(|error| panic!("read {}: {error}", file.display()));
        assert!(
            !has_auth_header_write(&source),
            "{} writes provider auth outside engine/adapter.rs",
            file.display()
        );
    }
}

fn has_auth_header_write(source: &str) -> bool {
    let source = source.to_ascii_lowercase();
    if source.contains(concat!(".", "bearer_auth", "(")) {
        return true;
    }
    let call = concat!(".", "header", "(");
    source.match_indices(call).any(|(start, _)| {
        let args = &source[start + call.len()..];
        let first_arg = args.split_once(',').map_or(args, |(first, _)| first);
        let compact_name = first_arg
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>();
        compact_name.contains("authorization") || compact_name.contains("xapikey")
    })
}

#[test]
fn auth_header_source_scan_matches_case_and_header_name_expressions() {
    assert!(has_auth_header_write(
        r#"client.header("Authorization", "Bearer key")"#
    ));
    assert!(has_auth_header_write(
        r#"client.header("X-API-Key", "key")"#
    ));
    assert!(has_auth_header_write(
        r#"client.header(HeaderName::from_static("x_api_key"), "key")"#
    ));
    assert!(!has_auth_header_write(
        r#"client.header("content-type", "application/json")"#
    ));
}
