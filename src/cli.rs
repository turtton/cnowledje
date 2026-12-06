use clap::{Args, Parser, Subcommand};

use cnowledje::types::{IssueFormat, PageFormat, SearchIn, SearchSource};

pub mod page_history;

pub use page_history::PageHistoryArgs;
mod page_comments;

pub use page_comments::{run_page_comments, PageCommentsArgs};

const MAIN_AFTER_HELP: &str = "\
TYPICAL WORKFLOW:
  1. Find candidates:      cnowledje search \"<keywords>\" --json
     (searches Confluence and Jira; restrict with --source confluence|jira)
  2. Read a page:          cnowledje page <ID>
     Read its discussion:  cnowledje page-comments <ID>
  3. Read an issue:        cnowledje issue <KEY>
  4. Cite the source (title/key, URL, last-modified/updated) in your answer.

Run `cnowledje <command> --help` for per-command options and examples.
See `cnowledje config --help` for configuration and token management.
See `cnowledje skill install --help` to install the bundled agent skill.";

// NOTE: The JSON shape documented below must be kept in sync with UnifiedSearchOutput,
// SearchOutput, SearchResultOutput, JiraSearchOutput, and JiraSearchResultOutput in
// src/models.rs. Update both when the output types change.
const SEARCH_AFTER_HELP: &str = "\
EXAMPLES:
  # Search Confluence and Jira for matching keywords
  cnowledje search \"認証フロー\" --json

  # Restrict to Confluence title matches in a specific space
  cnowledje search \"Redis 設計\" --source confluence --space DEV --in title --json

  # Restrict to Jira and filter by status (repeatable; OR semantics)
  cnowledje search \"login\" --source jira --project DEV --status \"In Progress\" --status Open

  # Search Jira using filters only (query omitted)
  cnowledje search --project DEV --assignee jdoe --status Open --type Bug

  # Label-only search (no query) across Confluence and Jira
  cnowledje search --space DEV --project DEV --label api

  # Search across multiple Confluence spaces
  cnowledje search \"API仕様\" --space DEV --space ARCH --json

NOTES:
  * --source confluence, --source jira, or --source all selects the backend(s).
    Omitting --source requests both configured backends.
  * --space and --in apply only to Confluence. --project, --status, --assignee,
    --reporter, --type apply only to Jira. --label applies to both backends.
    Passing flags for a backend excluded by --source is an error.
  * Without a query, at least one Jira filter or --label is required. Filters-only searches
    automatically search Jira alone only when --source is omitted and no Confluence flag is given;
    --label also permits a label-only Confluence search. --in requires a search query.
  * A backend named by --source or with one of its flags is required to be
    configured. Unpinned, unconfigured backends may be skipped with a warning.
  * --space is required for Confluence unless default_space is configured;
    --project is required for Jira unless jira_default_project is configured.
  * Queries are generated internally as CQL/JQL; raw CQL and JQL are not supported.
  * --limit is capped by each participating backend's configured max_limit
    (default 50).
  * --json output shape:
      { \"query\", \"confluence\": { \"query\", \"spaces\", \"labels\", \"search_in\", \"returned\", \"has_more\", \"results\": [...] } | null,
        \"jira\": { \"query\", \"projects\", \"jql\", \"total\", \"returned\", \"has_more\", \"results\": [
          { ..., \"labels\", \"project_name\" }
        ] } | null }
    For label-only Confluence searches, \"query\" and \"search_in\" are null.
    Confluence and Jira result objects retain their existing fields; Jira search
    results additionally include \"labels\" and \"project_name\". The Jira \"jql\"
    field remains in JSON for compatibility, but JQL is not shown in human output.
    \"returned\" is the final number of results in the response. \"has_more\" is
    pagination metadata only; search does not fetch a next page. Confluence sets
    it from a participating leg's next link or excess deduplicated unique results;
    Jira sets it when \"total\" exceeds \"returned\". A backend that was not searched
    is represented as null.
";

const PAGE_AFTER_HELP: &str = "\
EXAMPLES:
  # Print page content as Markdown (default)
  cnowledje page 123456789

  # Get structured JSON
  cnowledje page 123456789 --json

  # Select Japanese content from sv-translation macros
  cnowledje page 123456789 --language ja

  # Fetch by URL instead of a numeric ID
  cnowledje page \"https://confluence.example.local/pages/viewpage.action?pageId=123456789\"

NOTES:
  * Page-tree references identify a root page; use children <ID> to list its\n    direct children. Space-wide trees use children --space <KEY>.\n  * Markdown output always includes the title and URL as HTML comments;
    the last-modified date is included only when available.
  * Markdown output includes a Labels comment line when the page has labels.
  * Page content is output in full.
  * Supported URL forms: \"?pageId=<ID>\" and \"/pages/<ID>\".
    \"/display/SPACE/Title\" URLs are NOT supported — resolve the page ID
    via `search` first.";

#[derive(Parser)]
#[command(
    name = "cnowledje",
    about = "Read-only Confluence & Jira CLI for Server/Data Center",
    long_about = "cnowledje provides safe, read-only access to Confluence pages and Jira issues.\n\
                  It uses GET requests only and never performs write operations.\n\
                  Designed for use by developers and AI agents.",
    after_long_help = MAIN_AFTER_HELP,
    version
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Search Confluence pages and Jira issues.
    Search(SearchArgs),
    /// Retrieve a Confluence page by ID or URL.
    Page(PageArgs),
    /// List, read, or diff the saved versions of a Confluence page.
    PageHistory(PageHistoryArgs),
    /// Retrieve inline and footer comments (with replies) of a Confluence page.
    PageComments(PageCommentsArgs),
    /// List direct child pages, or all pages in a space.
    Children(ChildrenArgs),
    /// Retrieve a Jira issue by key or URL (includes comments).
    Issue(IssueArgs),
    /// Validate and display the current configuration.
    Config(ConfigArgs),
    /// Manage the bundled agent skill.
    Skill(SkillArgs),
}

// ── search ────────────────────────────────────────────────────────────────────

#[derive(Args)]
#[command(after_long_help = SEARCH_AFTER_HELP)]
pub struct SearchArgs {
    /// Search keywords. Optional if --label or at least one Jira filter is given.
    /// Without a query, --in cannot be used.
    pub query: Option<String>,

    /// Backend(s) to search (default: all configured backends).
    #[arg(long, value_enum)]
    pub source: Option<SearchSource>,

    /// Space key(s) to search in. May be repeated: --space DEV --space ARCH
    #[arg(long = "space", short = 's')]
    pub spaces: Vec<String>,

    /// Where to search in Confluence: title, text, or both (default).
    #[arg(long = "in", value_enum)]
    pub search_in: Option<SearchIn>,

    /// Project key(s). May be repeated: --project DEV --project OPS
    #[arg(long = "project", short = 'p')]
    pub projects: Vec<String>,

    /// Filter by status name. May be repeated (OR).
    #[arg(long)]
    pub status: Vec<String>,

    /// Filter by assignee username.
    #[arg(long)]
    pub assignee: Option<String>,

    /// Filter by reporter username.
    #[arg(long)]
    pub reporter: Option<String>,

    /// Filter by issue type name. May be repeated (OR).
    #[arg(long = "type", value_name = "TYPE")]
    pub issue_types: Vec<String>,

    /// Filter by label (Confluence and Jira). May be repeated (OR).
    #[arg(long = "label")]
    pub labels: Vec<String>,

    /// Maximum number of results to return (default 10, max 50).
    #[arg(long, default_value = "10")]
    pub limit: u32,

    /// Output results as JSON.
    #[arg(long)]
    pub json: bool,

    /// Use a specific configuration profile.
    #[arg(long)]
    pub profile: Option<String>,
}

// ── page ──────────────────────────────────────────────────────────────────────

#[derive(Args)]
#[command(after_long_help = PAGE_AFTER_HELP)]
pub struct PageArgs {
    /// Numeric page ID or a Confluence page URL.
    pub page_id_or_url: String,

    /// Output format.
    #[arg(long, value_enum, default_value = "markdown")]
    pub format: PageFormat,

    /// Shorthand for --format json.
    #[arg(long, conflicts_with = "format")]
    pub json: bool,

    /// Language code to select when the page contains sv-translation macros (e.g. ja, en).
    /// If omitted, the first sv-translation block is expanded.
    #[arg(long)]
    pub language: Option<String>,

    /// Use a specific configuration profile.
    #[arg(long)]
    pub profile: Option<String>,
}

impl PageArgs {
    /// Resolve the effective format, letting --json override --format.
    pub fn effective_format(&self) -> PageFormat {
        if self.json {
            PageFormat::Json
        } else {
            self.format.clone()
        }
    }
}

// ── issue ────────────────────────────────────────────────────────────────────

const ISSUE_AFTER_HELP: &str = "\
EXAMPLES:
  # Print issue content as Markdown (default), including comments
  cnowledje issue PROJ-123

  # Fetch by URL instead of a key
  cnowledje issue \"https://jira.example.com/browse/PROJ-123\"

  # Get structured JSON
  cnowledje issue PROJ-123 --json

NOTES:
  * The description and all returned comments are output in full.
  * Markdown and JSON output include Confluence pages linked to the issue
    through Jira remote links when Jira exposes them.
  * Only /browse/<KEY> issue URLs are supported.";

#[derive(Args)]
#[command(after_long_help = ISSUE_AFTER_HELP)]
pub struct IssueArgs {
    /// Issue key (e.g. PROJ-123) or a Jira issue URL containing /browse/<KEY>.
    pub issue_key_or_url: String,

    /// Output format.
    #[arg(long, value_enum, default_value = "markdown")]
    pub format: IssueFormat,

    /// Shorthand for --format json.
    #[arg(long, conflicts_with = "format")]
    pub json: bool,

    /// Use a specific configuration profile.
    #[arg(long)]
    pub profile: Option<String>,
}

impl IssueArgs {
    /// Resolve the effective format, letting --json override --format.
    pub fn effective_format(&self) -> IssueFormat {
        if self.json {
            IssueFormat::Json
        } else {
            self.format.clone()
        }
    }
}

// ── skill ─────────────────────────────────────────────────────────────────────

const SKILL_AFTER_HELP: &str = "\
EXAMPLES:
  # Install all bundled skills to the default location
  # (~/.agents/skills/confluence-lookup/SKILL.md, ~/.agents/skills/jira-lookup/SKILL.md)
  cnowledje skill install

  # Overwrite existing files (e.g. after upgrading cnowledje)
  cnowledje skill install --force

NOTES:
  * Installs every bundled skill (confluence-lookup, jira-lookup); each
    SKILL.md is embedded in the binary at build time.
  * If a destination SKILL.md already exists with different content, the
    command aborts with an error on that skill to protect local edits.
    Re-run with --force to overwrite; already-installed skills before the
    failing one are not rolled back.
  * After upgrading cnowledje, an embedded SKILL.md may differ from the
    previously installed file.  Use --force to update it.";

#[derive(Args)]
#[command(after_long_help = SKILL_AFTER_HELP)]
pub struct SkillArgs {
    #[command(subcommand)]
    pub command: SkillSubcommand,
}

#[derive(Subcommand)]
pub enum SkillSubcommand {
    /// Install the confluence-lookup skill to ~/.agents/skills.
    Install {
        /// Overwrite an existing SKILL.md even if the content differs.
        #[arg(long)]
        force: bool,
    },
}

// ── config ────────────────────────────────────────────────────────────────────

fn parse_profile_name(s: &str) -> Result<String, String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        Err("プロファイル名は空にできません".to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

#[derive(Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: ConfigSubcommand,
}

#[derive(Subcommand)]
pub enum ConfigSubcommand {
    /// Check that the configuration is valid and the API is reachable.
    Check {
        /// Profile to check.
        #[arg(long)]
        profile: Option<String>,
    },
    /// Interactively create or update a configuration profile.
    Init {
        /// Profile name to initialize (default: "default").
        #[arg(long, default_value = "default", value_parser = parse_profile_name)]
        profile: String,
        /// Configure the Confluence section (skips the interactive section prompt).
        #[arg(long)]
        confluence: bool,
        /// Configure the Jira section (skips the interactive section prompt).
        #[arg(long)]
        jira: bool,
    },
    /// Manage an API token in the system keyring. Choose `confluence` (service `cnowledje`) or
    /// `jira` (service `cnowledje-jira`) before the `set` or `delete` action.
    Token(TokenArgs),
}

#[derive(Args)]
pub struct TokenArgs {
    #[command(subcommand)]
    pub command: TokenBackendSubcommand,
}

#[derive(Subcommand)]
pub enum TokenBackendSubcommand {
    /// Manage the Confluence API token in the `cnowledje` keyring service.
    Confluence(TokenBackendArgs),
    /// Manage the Jira API token in the `cnowledje-jira` keyring service.
    Jira(TokenBackendArgs),
}

#[derive(Args)]
pub struct TokenBackendArgs {
    #[command(subcommand)]
    pub command: TokenAction,
}

#[derive(Subcommand)]
pub enum TokenAction {
    /// Store the token in the backend's keyring service for the given profile.
    Set {
        /// Profile to store the token for.
        #[arg(long, value_parser = parse_profile_name)]
        profile: Option<String>,
    },
    /// Remove the token from the backend's keyring service for the given profile.
    Delete {
        /// Profile to remove the token for.
        #[arg(long, value_parser = parse_profile_name)]
        profile: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use cnowledje::types::SearchSource;

    use super::{Cli, Commands, ConfigSubcommand, TokenAction, TokenBackendSubcommand};

    #[test]
    fn content_commands_reject_removed_character_limit_option() {
        for (command, id) in [("page", "123"), ("issue", "PROJ-1")] {
            assert!(Cli::try_parse_from(["cnowledje", command, id]).is_ok());
            let error = Cli::try_parse_from(["cnowledje", command, id, "--max-chars", "10000"])
                .err()
                .expect("the removed option must be rejected");
            assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument);
        }
    }

    #[test]
    fn parses_flattened_issue_command() {
        let cli = Cli::try_parse_from(["cnowledje", "issue", "PROJ-1"]).unwrap();

        match cli.command {
            Commands::Issue(args) => assert_eq!(args.issue_key_or_url, "PROJ-1"),
            _ => panic!("expected the flattened issue command"),
        }
    }

    #[test]
    fn parses_unified_jira_search_with_source_and_filter() {
        let cli = Cli::try_parse_from([
            "cnowledje",
            "search",
            "q",
            "--source",
            "jira",
            "--status",
            "Open",
        ])
        .unwrap();

        match cli.command {
            Commands::Search(args) => {
                assert_eq!(args.source, Some(SearchSource::Jira));
                assert_eq!(args.status, ["Open"]);
            }
            _ => panic!("expected the unified search command"),
        }
    }

    #[test]
    fn rejects_removed_jira_command_hierarchy() {
        assert!(Cli::try_parse_from(["cnowledje", "jira", "search", "q"]).is_err());
    }

    #[test]
    fn config_token_confluence_set_preserves_absent_profile() {
        let cli =
            Cli::try_parse_from(["cnowledje", "config", "token", "confluence", "set"]).unwrap();

        match cli.command {
            Commands::Config(config) => match config.command {
                ConfigSubcommand::Token(token) => match token.command {
                    TokenBackendSubcommand::Confluence(backend) => match backend.command {
                        TokenAction::Set { profile } => assert_eq!(profile, None),
                        _ => panic!("expected the confluence set action"),
                    },
                    _ => panic!("expected the confluence backend"),
                },
                _ => panic!("expected the token configuration command"),
            },
            _ => panic!("expected the config command"),
        }
    }

    #[test]
    fn config_token_confluence_delete_trims_profile() {
        let cli = Cli::try_parse_from([
            "cnowledje",
            "config",
            "token",
            "confluence",
            "delete",
            "--profile",
            "  staging  ",
        ])
        .unwrap();

        match cli.command {
            Commands::Config(config) => match config.command {
                ConfigSubcommand::Token(token) => match token.command {
                    TokenBackendSubcommand::Confluence(backend) => match backend.command {
                        TokenAction::Delete { profile } => {
                            assert_eq!(profile.as_deref(), Some("staging"))
                        }
                        _ => panic!("expected the confluence delete action"),
                    },
                    _ => panic!("expected the confluence backend"),
                },
                _ => panic!("expected the token configuration command"),
            },
            _ => panic!("expected the config command"),
        }
    }

    #[test]
    fn config_token_jira_set_preserves_profile() {
        let cli = Cli::try_parse_from([
            "cnowledje",
            "config",
            "token",
            "jira",
            "set",
            "--profile",
            "staging",
        ])
        .unwrap();

        match cli.command {
            Commands::Config(config) => match config.command {
                ConfigSubcommand::Token(token) => match token.command {
                    TokenBackendSubcommand::Jira(backend) => match backend.command {
                        TokenAction::Set { profile } => {
                            assert_eq!(profile.as_deref(), Some("staging"))
                        }
                        _ => panic!("expected the jira set action"),
                    },
                    _ => panic!("expected the jira backend"),
                },
                _ => panic!("expected the token configuration command"),
            },
            _ => panic!("expected the config command"),
        }
    }

    #[test]
    fn config_token_jira_delete_preserves_absent_profile() {
        let cli = Cli::try_parse_from(["cnowledje", "config", "token", "jira", "delete"]).unwrap();

        match cli.command {
            Commands::Config(config) => match config.command {
                ConfigSubcommand::Token(token) => match token.command {
                    TokenBackendSubcommand::Jira(backend) => match backend.command {
                        TokenAction::Delete { profile } => assert_eq!(profile, None),
                        _ => panic!("expected the jira delete action"),
                    },
                    _ => panic!("expected the jira backend"),
                },
                _ => panic!("expected the token configuration command"),
            },
            _ => panic!("expected the config command"),
        }
    }

    #[test]
    fn config_token_requires_backend_and_action() {
        for argv in [
            vec!["cnowledje", "config", "token"],
            vec!["cnowledje", "config", "token", "confluence"],
            vec!["cnowledje", "config", "token", "jira"],
        ] {
            assert!(Cli::try_parse_from(argv).is_err());
        }
    }

    #[test]
    fn config_token_rejects_removed_flat_and_jira_flag_forms() {
        for argv in [
            vec!["cnowledje", "config", "token", "set"],
            vec!["cnowledje", "config", "token", "delete"],
            vec!["cnowledje", "config", "token", "set", "--jira"],
            vec!["cnowledje", "config", "token", "delete", "--jira"],
            vec![
                "cnowledje",
                "config",
                "token",
                "confluence",
                "set",
                "--jira",
            ],
            vec!["cnowledje", "config", "token", "jira", "delete", "--jira"],
        ] {
            assert!(Cli::try_parse_from(argv).is_err());
        }
    }

    #[test]
    fn config_token_rejects_blank_profiles() {
        for argv in [
            vec![
                "cnowledje",
                "config",
                "token",
                "confluence",
                "set",
                "--profile",
                "   ",
            ],
            vec![
                "cnowledje",
                "config",
                "token",
                "jira",
                "delete",
                "--profile",
                "\t \t",
            ],
        ] {
            assert!(Cli::try_parse_from(argv).is_err());
        }
    }

    #[test]
    fn config_token_help_lists_backends_without_removed_forms() {
        let error = Cli::try_parse_from(["cnowledje", "config", "token", "--help"])
            .err()
            .expect("--help should return clap's help error");
        let help = error.to_string();

        assert!(help.contains("confluence"));
        assert!(help.contains("jira"));
        assert!(!help.contains("--jira"));
        assert!(!help
            .lines()
            .any(|line| line.trim_start().starts_with("set ")));
        assert!(!help
            .lines()
            .any(|line| line.trim_start().starts_with("delete ")));
    }

    #[test]
    fn config_init_accepts_jira_section_flag_and_rejects_force() {
        let cli = Cli::try_parse_from(["cnowledje", "config", "init", "--jira"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Config(config)
                if matches!(config.command, ConfigSubcommand::Init { jira: true, .. })
        ));

        assert!(Cli::try_parse_from(["cnowledje", "config", "init", "--force"]).is_err());
    }
}

#[derive(Args)]
#[command(
    after_long_help = "EXAMPLES:\n  cnowledje children 123456 --json\n  cnowledje children 123456 --start 10 --limit 10\n  cnowledje children --space DEV --json\n\nNOTES:\n  Lists direct children only; use a result ID with children to explore deeper,\n  or page to read its content. --space lists all current pages in that space\n  (including homepage and orphaned pages), for a pagetree with root @none.\n  Use next_start as --start to get the next batch; keep --profile and target.\n  has_children is null when the server omits child metadata. Results use API\n  order, not pagetree display settings. Page-ID access uses token permissions;\n  --space enforces allowed_spaces. No child page bodies are fetched."
)]
pub struct ChildrenArgs {
    /// Parent page ID or URL (mutually exclusive with --space).
    #[arg(required_unless_present = "space", conflicts_with = "space")]
    pub page_id_or_url: Option<String>,
    /// List all pages in this space instead of a parent's direct children.
    #[arg(long)]
    pub space: Option<String>,
    /// Starting offset. Use next_start from the preceding response.
    #[arg(long, default_value_t = 0)]
    pub start: u32,
    /// Maximum results in this batch, capped by configured max_limit.
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: u32,
    #[arg(long)]
    pub json: bool,
    #[arg(long)]
    pub profile: Option<String>,
}

#[cfg(test)]
mod children_tests {
    use super::*;

    #[test]
    fn children_requires_exactly_one_target_and_positive_limit() {
        for args in [
            vec!["cnowledje", "children"],
            vec!["cnowledje", "children", "1", "--space", "DEV"],
            vec!["cnowledje", "children", "1", "--limit", "0"],
        ] {
            assert!(Cli::try_parse_from(args).is_err());
        }
        let cli = Cli::try_parse_from([
            "cnowledje",
            "children",
            "123",
            "--start",
            "20",
            "--limit",
            "5",
            "--json",
            "--profile",
            "staging",
        ])
        .unwrap();
        let Commands::Children(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.start, 20);
        assert_eq!(args.limit, 5);
        assert!(args.json);
        assert_eq!(args.profile.as_deref(), Some("staging"));
        assert!(Cli::try_parse_from(["cnowledje", "children", "--space", "DEV"]).is_ok());
    }
}
