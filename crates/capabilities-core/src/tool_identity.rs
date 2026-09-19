//! Canonical identities for built-in capability tools.
//!
//! Tool schema names are still emitted as strings at the model/API boundary, but
//! policy code should parse them once into this enum before branching. That
//! keeps run-loop filters, grounding guards, and history rendering from growing
//! independent string taxonomies.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ToolIdentity {
    Read,
    Write,
    Edit,
    Bash,
    TextSearch,
    RepoMap,
    AstSearch,
    DetectLanguages,
    WebSearch,
    WebFetch,
}

impl ToolIdentity {
    pub const ALL: &'static [Self] = &[
        Self::Read,
        Self::Write,
        Self::Edit,
        Self::Bash,
        Self::TextSearch,
        Self::RepoMap,
        Self::AstSearch,
        Self::DetectLanguages,
        Self::WebSearch,
        Self::WebFetch,
    ];

    pub const IO_CODE_ALL: &'static [Self] = &[
        Self::Read,
        Self::Write,
        Self::Edit,
        Self::Bash,
        Self::TextSearch,
        Self::RepoMap,
        Self::AstSearch,
        Self::DetectLanguages,
    ];

    pub const WEB_ALL: &'static [Self] = &[Self::WebSearch, Self::WebFetch];

    pub const GATHERING: &'static [Self] = &[
        Self::Read,
        Self::RepoMap,
        Self::TextSearch,
        Self::AstSearch,
        Self::WebSearch,
        Self::WebFetch,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Edit => "edit",
            Self::Bash => "bash",
            Self::TextSearch => "text_search",
            Self::RepoMap => "repo_map",
            Self::AstSearch => "ast_search",
            Self::DetectLanguages => "detect_languages",
            Self::WebSearch => "web_search",
            Self::WebFetch => "web_fetch",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "read" => Some(Self::Read),
            "write" => Some(Self::Write),
            "edit" => Some(Self::Edit),
            "bash" => Some(Self::Bash),
            "text_search" => Some(Self::TextSearch),
            "repo_map" => Some(Self::RepoMap),
            "ast_search" => Some(Self::AstSearch),
            "detect_languages" => Some(Self::DetectLanguages),
            "web_search" => Some(Self::WebSearch),
            "web_fetch" => Some(Self::WebFetch),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_gathering(self) -> bool {
        matches!(
            self,
            Self::Read
                | Self::RepoMap
                | Self::TextSearch
                | Self::AstSearch
                | Self::WebSearch
                | Self::WebFetch
        )
    }

    #[must_use]
    pub const fn is_search(self) -> bool {
        matches!(self, Self::TextSearch | Self::AstSearch)
    }

    #[must_use]
    pub const fn is_inspection(self) -> bool {
        matches!(
            self,
            Self::Read | Self::TextSearch | Self::AstSearch | Self::RepoMap | Self::DetectLanguages
        )
    }

    #[must_use]
    pub const fn writes_file(self) -> bool {
        matches!(self, Self::Write | Self::Edit)
    }

    #[must_use]
    pub const fn uses_path_arg(self) -> bool {
        matches!(
            self,
            Self::Read
                | Self::Write
                | Self::Edit
                | Self::TextSearch
                | Self::AstSearch
                | Self::RepoMap
                | Self::DetectLanguages
        )
    }
}

#[cfg(test)]
mod tests {
    use super::ToolIdentity;

    #[test]
    fn parses_every_canonical_name_round_trip() {
        for tool in ToolIdentity::ALL {
            assert_eq!(ToolIdentity::parse(tool.as_str()), Some(*tool));
        }
    }

    #[test]
    fn gathering_set_matches_convergence_policy() {
        let gathering: Vec<&str> = ToolIdentity::GATHERING
            .iter()
            .copied()
            .map(ToolIdentity::as_str)
            .collect();
        assert_eq!(
            gathering,
            [
                "read",
                "repo_map",
                "text_search",
                "ast_search",
                "web_search",
                "web_fetch"
            ]
        );
        for tool in ToolIdentity::ALL {
            assert_eq!(
                tool.is_gathering(),
                ToolIdentity::GATHERING.contains(tool),
                "{tool:?}"
            );
        }
    }
}
