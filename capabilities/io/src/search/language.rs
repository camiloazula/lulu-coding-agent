//! Language detection. Re-exports `ast_grep_language::SupportLang` so this
//! crate's code-search surface is polyglot by default — every language
//! ast-grep supports works here too.

use std::path::Path;

pub(crate) use ast_grep_language::SupportLang as Language;

/// One row of the single language table-of-record. `Language` is a re-exported
/// foreign enum (ast-grep `SupportLang`), so it can't carry inherent
/// `ALL`/`as_str`; this local table is the authoritative source instead.
struct LangRow {
    lang: Language,
    /// Canonical lowercase short name emitted in JSON (`rust`, `cpp`, …).
    short: &'static str,
    /// Accepted names for `parse_language` (case-insensitive). Includes the
    /// canonical name plus common aliases.
    aliases: &'static [&'static str],
    /// File extensions (lowercase, no dot) that map to this language.
    exts: &'static [&'static str],
    /// Whether `repo_map` scans this language by default (i.e. it has curated
    /// patterns in `language_patterns`).
    default: bool,
}

/// THE single language table-of-record. `parse_language`, `detect_from_path`,
/// `short_name`, and `DEFAULT_LANGUAGES` are all derived from this — add a
/// language here (and its curated patterns) and every surface stays in sync.
const LANGUAGES: &[LangRow] = &[
    LangRow {
        lang: Language::Rust,
        short: "rust",
        aliases: &["rust", "rs"],
        exts: &["rs"],
        default: true,
    },
    LangRow {
        lang: Language::Python,
        short: "python",
        aliases: &["python", "py"],
        exts: &["py", "pyi"],
        default: true,
    },
    LangRow {
        lang: Language::TypeScript,
        short: "typescript",
        aliases: &["typescript", "ts"],
        exts: &["ts"],
        default: true,
    },
    LangRow {
        lang: Language::Tsx,
        short: "tsx",
        aliases: &["tsx", "jsx"],
        exts: &["tsx", "jsx"],
        default: true,
    },
    LangRow {
        lang: Language::JavaScript,
        short: "javascript",
        aliases: &["javascript", "js"],
        exts: &["js", "mjs", "cjs"],
        default: true,
    },
    LangRow {
        lang: Language::Go,
        short: "go",
        aliases: &["go", "golang"],
        exts: &["go"],
        default: true,
    },
    LangRow {
        lang: Language::Ruby,
        short: "ruby",
        aliases: &["ruby", "rb"],
        exts: &["rb"],
        default: true,
    },
    LangRow {
        lang: Language::Java,
        short: "java",
        aliases: &["java"],
        exts: &["java"],
        default: true,
    },
    LangRow {
        lang: Language::C,
        short: "c",
        aliases: &["c"],
        exts: &["c", "h"],
        default: true,
    },
    LangRow {
        lang: Language::Cpp,
        short: "cpp",
        aliases: &["cpp", "c++", "cxx"],
        exts: &["cpp", "cc", "cxx", "hpp", "hh", "hxx"],
        default: true,
    },
    LangRow {
        lang: Language::CSharp,
        short: "csharp",
        aliases: &["csharp", "c#", "cs"],
        exts: &["cs"],
        default: false,
    },
    LangRow {
        lang: Language::Bash,
        short: "bash",
        aliases: &["bash", "sh", "shell"],
        exts: &["sh", "bash"],
        default: false,
    },
    LangRow {
        lang: Language::Lua,
        short: "lua",
        aliases: &["lua"],
        exts: &["lua"],
        default: false,
    },
    LangRow {
        lang: Language::Php,
        short: "php",
        aliases: &["php"],
        exts: &["php"],
        default: false,
    },
    LangRow {
        lang: Language::Scala,
        short: "scala",
        aliases: &["scala"],
        exts: &["scala", "sc"],
        default: false,
    },
    LangRow {
        lang: Language::Swift,
        short: "swift",
        aliases: &["swift"],
        exts: &["swift"],
        default: false,
    },
    LangRow {
        lang: Language::Kotlin,
        short: "kotlin",
        aliases: &["kotlin", "kt"],
        exts: &["kt", "kts"],
        default: false,
    },
    LangRow {
        lang: Language::Html,
        short: "html",
        aliases: &["html"],
        exts: &["html", "htm"],
        default: false,
    },
    LangRow {
        lang: Language::Css,
        short: "css",
        aliases: &["css"],
        exts: &["css"],
        default: false,
    },
    LangRow {
        lang: Language::Json,
        short: "json",
        aliases: &["json"],
        exts: &["json"],
        default: false,
    },
    LangRow {
        lang: Language::Yaml,
        short: "yaml",
        aliases: &["yaml", "yml"],
        exts: &["yaml", "yml"],
        default: false,
    },
    LangRow {
        lang: Language::Elixir,
        short: "elixir",
        aliases: &["elixir", "ex"],
        exts: &["ex", "exs"],
        default: false,
    },
    LangRow {
        lang: Language::Haskell,
        short: "haskell",
        aliases: &["haskell", "hs"],
        exts: &["hs"],
        default: false,
    },
    LangRow {
        lang: Language::Nix,
        short: "nix",
        aliases: &["nix"],
        exts: &["nix"],
        default: false,
    },
    LangRow {
        lang: Language::Solidity,
        short: "solidity",
        aliases: &["solidity", "sol"],
        exts: &["sol"],
        default: false,
    },
    LangRow {
        lang: Language::Hcl,
        short: "hcl",
        aliases: &["hcl", "terraform"],
        exts: &["tf", "hcl"],
        default: false,
    },
];

/// Pick the ast-grep language for a file path, based on its extension.
///
/// Returns `None` for extensions we don't recognise. Derived from the single
/// [`LANGUAGES`] table; add a language there to extend coverage.
#[must_use]
pub(crate) fn detect_from_path(path: &Path) -> Option<Language> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    LANGUAGES
        .iter()
        .find(|row| row.exts.contains(&ext.as_str()))
        .map(|row| row.lang)
}

/// Parse a language name from a string (case-insensitive). Accepts the
/// canonical names (`rust`, `python`, `typescript`, …) plus common aliases
/// (`rs`, `py`, `ts`, …). Derived from the single [`LANGUAGES`] table.
#[must_use]
pub(crate) fn parse_language(name: &str) -> Option<Language> {
    let lower = name.to_lowercase();
    LANGUAGES
        .iter()
        .find(|row| row.aliases.contains(&lower.as_str()))
        .map(|row| row.lang)
}

/// The canonical names, in table order: what the tools' schemas advertise as
/// the closed set (`capabilities_core::CODE_LANGUAGES`, which a test holds
/// equal to this).
pub(crate) fn canonical_names() -> impl Iterator<Item = &'static str> {
    LANGUAGES.iter().map(|row| row.short)
}

/// The most characters of a rejected name an error repeats, so a long wrong
/// value cannot push the list of valid names out of `MAX_ERROR_BYTES`.
const ECHOED_NAME_CHARS: usize = 40;

/// What `ast_search` and `repo_map` say of a language name `parse_language`
/// does not know: the name it was given (for `repo_map`, the unknown names
/// joined) and every name the tools take. Aliases are not listed.
#[must_use]
pub(crate) fn unknown_language_message(name: &str) -> String {
    let echoed: String = name.chars().take(ECHOED_NAME_CHARS).collect();
    let cut = if name.chars().count() > ECHOED_NAME_CHARS {
        "…"
    } else {
        ""
    };
    let names: Vec<&str> = canonical_names().collect();
    format!(
        "unknown language `{echoed}{cut}`. Use one of: {}.",
        names.join(", ")
    )
}

/// The canonical lowercase short name for a language (`rust`, `cpp`, …), as
/// emitted in tool JSON. Falls back to `"other"` for languages not in the
/// table. This is the SINGLE source for the wire spelling — both `repo_map`
/// and `detect_languages` go through here so the same enum value can never be
/// labelled two ways (the former `Debug` vs `lang_short_name` divergence).
#[must_use]
pub(crate) fn short_name(lang: Language) -> &'static str {
    LANGUAGES
        .iter()
        .find(|row| row.lang == lang)
        .map_or("other", |row| row.short)
}

/// Languages `repo_map` scans by default — derived from the `default` flag in
/// the single [`LANGUAGES`] table (the set that has curated patterns).
#[must_use]
pub(crate) fn default_languages() -> Vec<Language> {
    LANGUAGES
        .iter()
        .filter(|row| row.default)
        .map(|row| row.lang)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn detects_common_languages_from_extension() {
        assert_eq!(detect_from_path(Path::new("a.rs")), Some(Language::Rust));
        assert_eq!(detect_from_path(Path::new("a.py")), Some(Language::Python));
        assert_eq!(
            detect_from_path(Path::new("a.ts")),
            Some(Language::TypeScript)
        );
        assert_eq!(detect_from_path(Path::new("a.tsx")), Some(Language::Tsx));
        assert_eq!(detect_from_path(Path::new("a.go")), Some(Language::Go));
        assert_eq!(detect_from_path(Path::new("a.unknown")), None);
        assert_eq!(detect_from_path(Path::new("no-extension")), None);
    }

    #[test]
    fn parses_common_language_names_and_aliases() {
        assert_eq!(parse_language("rust"), Some(Language::Rust));
        assert_eq!(parse_language("RS"), Some(Language::Rust));
        assert_eq!(parse_language("py"), Some(Language::Python));
        assert_eq!(parse_language("c++"), Some(Language::Cpp));
        assert_eq!(parse_language("nonsense"), None);
    }

    /// The names the schemas advertise (`capabilities_core::CODE_LANGUAGES`)
    /// are the table's canonical names, in the same order: a language added to
    /// one and not the other fails here, in either direction.
    #[test]
    fn the_advertised_language_names_are_the_tables_canonical_names() {
        let table: Vec<&str> = canonical_names().collect();
        assert_eq!(
            table,
            capabilities_core::CODE_LANGUAGES,
            "capabilities_core::CODE_LANGUAGES and the LANGUAGES table must list the same \
             names in the same order"
        );
    }

    /// Every advertised name is accepted as written, and is its own canonical
    /// spelling, so a model that copies one from the schema is never refused.
    #[test]
    fn every_advertised_name_parses_to_itself() {
        for name in capabilities_core::CODE_LANGUAGES {
            let lang = parse_language(name).unwrap_or_else(|| panic!("`{name}` does not parse"));
            assert_eq!(short_name(lang), *name);
        }
    }

    #[test]
    fn the_unknown_language_message_lists_the_names_within_the_error_limit() {
        let message = unknown_language_message("klingon");
        assert!(
            message.starts_with("unknown language `klingon`."),
            "{message}"
        );
        for name in capabilities_core::CODE_LANGUAGES {
            assert!(message.contains(name), "`{name}` missing: {message}");
        }
        assert!(
            !message.contains("rs,"),
            "aliases are not listed: {message}"
        );
        // A long wrong value cannot push the names out of the limit.
        let long = unknown_language_message(&"x".repeat(5_000));
        assert!(
            long.len() <= capabilities_core::MAX_ERROR_BYTES,
            "{}",
            long.len()
        );
        assert!(long.contains("hcl"), "{long}");
        let multibyte = unknown_language_message(&"é".repeat(5_000));
        assert!(
            multibyte.len() <= capabilities_core::MAX_ERROR_BYTES,
            "{}",
            multibyte.len()
        );
        assert!(multibyte.contains("hcl"), "{multibyte}");
    }
}
