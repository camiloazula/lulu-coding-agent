//! Which names are secret, and which of the inherited ones are kept back.

use std::ffi::OsString;

use super::*;

#[test]
fn a_name_that_is_or_ends_in_a_secret_word_is_secret() {
    for ending in SECRET_ENDINGS {
        assert!(is_secret_variable(ending), "{ending}");
        let prefixed = format!("MY_{ending}");
        assert!(is_secret_variable(&prefixed), "{prefixed}");
        let lower = prefixed.to_ascii_lowercase();
        assert!(is_secret_variable(&lower), "{lower}");
    }
    for name in [
        "DATABASE_URL",
        "PGPASSWORD",
        "STRIPE_SECRET_KEY",
        "SLACK_BOT_TOKEN",
        "RAILS_SECRET_KEY_BASE",
        "GROQ_API_KEY",
        "npm_config__authToken",
        "db_password",
        "Smtp_Pass",
        "AZURE_DEVOPS_EXT_PAT",
        "GOOGLE_APPLICATION_CREDENTIALS",
        "TOKEN",
        "pgpassword",
        "MYSQL_PWD",
        "REDISCLI_AUTH",
        "DOCKER_AUTH_CONFIG",
        "COMPOSER_AUTH",
        "npm_config__auth",
        "SSHPASS",
        "TF_TOKEN_app_terraform_io",
        "tf_token_example_com",
    ] {
        assert!(is_secret_variable(name), "{name}");
    }
}

#[test]
fn the_names_tools_and_clouds_commonly_use_are_secret() {
    for name in [
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SESSION_TOKEN",
        "AZURE_CLIENT_SECRET",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GITLAB_TOKEN",
        "HUGGINGFACE_API_TOKEN",
        "HF_TOKEN",
        "NPM_TOKEN",
        "CARGO_REGISTRY_TOKEN",
        "VAULT_TOKEN",
        "OP_SERVICE_ACCOUNT_TOKEN",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
    ] {
        assert!(is_secret_variable(name), "{name}");
    }
}

#[test]
fn an_ordinary_name_is_not_secret() {
    for name in [
        "PATH",
        "HOME",
        "PWD",
        "OLDPWD",
        "CARGO_HOME",
        "SSH_AUTH_SOCK",
        "SSH_ASKPASS",
        "GIT_ASKPASS",
        "API_KEY_FILE",
        "AWS_ACCESS_KEY_ID",
        "AWS_PROFILE",
        "MAX_OUTPUT_TOKENS",
        "HTTP_PROXY",
        "GLOB_PATTERN",
        "BYPASS",
        "",
    ] {
        assert!(!is_secret_variable(name), "{name}");
    }
}

#[test]
fn the_secret_names_among_the_inherited_leave_out_the_passed_ones() {
    let inherited = ["PATH", "DATABASE_URL", "PGPASSWORD", "db_password"].map(OsString::from);
    assert_eq!(
        secret_variables_among(inherited.clone(), &[]),
        ["DATABASE_URL", "PGPASSWORD", "db_password"].map(OsString::from)
    );
    // A listed name is matched whole, in any case, and no other goes with it.
    let passed = ["database_url", "PASSWORD", "*"].map(str::to_string);
    assert_eq!(
        secret_variables_among(inherited, &passed),
        ["PGPASSWORD", "db_password"].map(OsString::from)
    );
}

#[cfg(unix)]
#[test]
fn a_name_that_is_not_text_is_judged_by_what_can_be_read_of_it() {
    use std::os::unix::ffi::OsStringExt;
    let secret = OsString::from_vec(b"\xff_TOKEN".to_vec());
    let plain = OsString::from_vec(b"\xff_HOME".to_vec());
    assert_eq!(
        secret_variables_among([secret.clone(), plain], &[]),
        [secret]
    );
}
