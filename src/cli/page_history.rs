use clap::{Args, Subcommand};

const PAGE_HISTORY_AFTER_HELP: &str = "\
EXAMPLES:
  # List versions (newest first): number, author, timestamp, version message
  cnowledje page-history list 123456789

  # Continue a long list from the version printed after \"Next:\"
  cnowledje page-history list 123456789 --limit 20 --from-version 5

  # Read the body of an older version as Markdown
  cnowledje page-history show 123456789 5

  # Diff the last saved version against the latest one
  cnowledje page-history diff 123456789

  # Diff two specific versions (FROM then TO; either order is accepted)
  cnowledje page-history diff 123456789 5 7 --json

NOTES:
  * Only GET requests are sent. <ID> accepts a numeric ID or a URL containing
    \"?pageId=<ID>\" or \"/pages/<ID>\"; the URL's host is never contacted.
  * Versions are read through the standard /content/<ID> endpoint, following
    each version's previous-version link, so `list` costs about one request
    per listed version. Version numbers can be non-consecutive.
  * `list --from-version N` starts at version N (inclusive). \"next_version\"
    (JSON) or \"Next:\" (text) is the value to pass next; it is null/absent
    after the first version.
  * `show` prints the whole body of the requested version. The \"url\" is taken
    from that version's response and can be a version-specific link; cite it
    together with the version number.
  * `diff` compares the Markdown bodies only (titles, labels and dates are not
    compared). Text output is a plain unified diff with 3 lines of context
    that can be saved to a file; it is empty when the bodies are identical.
    Both versions are converted with the same --language.
  * Without FROM and TO, `diff` compares the version before the latest saved
    version with the latest one; it fails if the page has only one version.
  * Like `page`, these commands rely on the token's view permission and do not
    apply the search space allowlist.
  * --json errors are written to stderr as {\"error\":{\"kind\",\"message\"}};
    a response that does not match the expected version chain is reported as
    kind \"invalid_response\" instead of being shown as a complete history.";

#[derive(Args)]
#[command(after_long_help = PAGE_HISTORY_AFTER_HELP)]
pub struct PageHistoryArgs {
    #[command(subcommand)]
    pub command: PageHistorySubcommand,
}

impl PageHistoryArgs {
    /// Whether the selected operation was asked to emit JSON (also for errors).
    pub fn json(&self) -> bool {
        match &self.command {
            PageHistorySubcommand::List(args) => args.json,
            PageHistorySubcommand::Show(args) => args.json,
            PageHistorySubcommand::Diff(args) => args.json,
        }
    }
}

#[derive(Subcommand)]
pub enum PageHistorySubcommand {
    /// List page versions, newest first.
    List(HistoryListArgs),
    /// Print the Markdown body of one version.
    Show(HistoryShowArgs),
    /// Print a unified diff of the Markdown bodies of two versions.
    Diff(HistoryDiffArgs),
}

fn version_number(value: &str) -> Result<u32, String> {
    match value.parse::<u32>() {
        Ok(number) if number >= 1 => Ok(number),
        _ => Err("a version number must be a positive integer".to_string()),
    }
}

#[derive(Args)]
pub struct HistoryListArgs {
    /// Numeric page ID or a Confluence page URL.
    pub page_id_or_url: String,

    /// Maximum number of versions to return (default: configured default_limit; capped by max_limit).
    #[arg(long)]
    pub limit: Option<u32>,

    /// Start from this version (inclusive) instead of the latest one.
    #[arg(long, value_parser = version_number)]
    pub from_version: Option<u32>,

    /// Output as JSON.
    #[arg(long)]
    pub json: bool,

    /// Use a specific configuration profile.
    #[arg(long)]
    pub profile: Option<String>,
}

#[derive(Args)]
pub struct HistoryShowArgs {
    /// Numeric page ID or a Confluence page URL.
    pub page_id_or_url: String,

    /// Version number to read.
    #[arg(value_parser = version_number)]
    pub version: u32,

    /// Language code to select when the page contains sv-translation macros (e.g. ja, en).
    /// If omitted, the first sv-translation block is expanded.
    #[arg(long)]
    pub language: Option<String>,

    /// Output as JSON.
    #[arg(long)]
    pub json: bool,

    /// Use a specific configuration profile.
    #[arg(long)]
    pub profile: Option<String>,
}

#[derive(Args)]
pub struct HistoryDiffArgs {
    /// Numeric page ID or a Confluence page URL.
    pub page_id_or_url: String,

    /// Version to compare from. Give both FROM and TO, or neither.
    #[arg(value_parser = version_number, requires = "to_version")]
    pub from_version: Option<u32>,

    /// Version to compare to. Without FROM and TO, the last saved version is
    /// compared with the latest one.
    #[arg(value_parser = version_number)]
    pub to_version: Option<u32>,

    /// Language code to select when the page contains sv-translation macros (e.g. ja, en).
    /// Applied to both versions.
    #[arg(long)]
    pub language: Option<String>,

    /// Output as JSON ({page_id, from_version, to_version, changed, diff}).
    #[arg(long)]
    pub json: bool,

    /// Use a specific configuration profile.
    #[arg(long)]
    pub profile: Option<String>,
}

#[cfg(test)]
mod tests {
    use clap::{error::ErrorKind, Parser};

    use super::PageHistorySubcommand;
    use crate::cli::{Cli, Commands};

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        let mut full = vec!["cnowledje"];
        full.extend_from_slice(args);
        Cli::try_parse_from(full)
    }

    fn history(args: &[&str]) -> super::PageHistoryArgs {
        match parse(args).unwrap().command {
            Commands::PageHistory(args) => args,
            _ => panic!("expected page-history"),
        }
    }

    #[test]
    fn parses_list_show_and_diff() {
        match history(&[
            "page-history",
            "list",
            "42",
            "--limit",
            "3",
            "--from-version",
            "7",
            "--json",
            "--profile",
            "work",
        ])
        .command
        {
            PageHistorySubcommand::List(args) => {
                assert_eq!(args.page_id_or_url, "42");
                assert_eq!(args.limit, Some(3));
                assert_eq!(args.from_version, Some(7));
                assert!(args.json);
                assert_eq!(args.profile.as_deref(), Some("work"));
            }
            _ => panic!("expected list"),
        }
        match history(&["page-history", "show", "42", "5", "--language", "ja"]).command {
            PageHistorySubcommand::Show(args) => {
                assert_eq!(args.version, 5);
                assert_eq!(args.language.as_deref(), Some("ja"));
                assert!(!args.json);
            }
            _ => panic!("expected show"),
        }
        match history(&["page-history", "diff", "42"]).command {
            PageHistorySubcommand::Diff(args) => {
                assert_eq!((args.from_version, args.to_version), (None, None));
            }
            _ => panic!("expected diff"),
        }
        match history(&["page-history", "diff", "42", "7", "5", "--json"]).command {
            PageHistorySubcommand::Diff(args) => {
                assert_eq!((args.from_version, args.to_version), (Some(7), Some(5)));
                assert!(args.json);
            }
            _ => panic!("expected diff"),
        }
    }

    #[test]
    fn json_flag_is_reported_for_every_operation() {
        assert!(history(&["page-history", "list", "1", "--json"]).json());
        assert!(history(&["page-history", "show", "1", "2", "--json"]).json());
        assert!(history(&["page-history", "diff", "1", "--json"]).json());
        assert!(!history(&["page-history", "diff", "1"]).json());
    }

    #[test]
    fn rejects_invalid_versions_and_partial_diff_range() {
        for args in [
            &["page-history", "show", "42", "0"][..],
            &["page-history", "show", "42", "-1"],
            &["page-history", "show", "42", "x"],
            &["page-history", "list", "42", "--from-version", "0"],
            &["page-history", "diff", "42", "0", "1"],
            &["page-history", "diff", "42", "5"],
            &["page-history", "show", "42"],
            &["page-history"],
        ] {
            assert!(parse(args).is_err(), "{args:?} must be rejected");
        }
        let error = parse(&["page-history", "diff", "42", "5"]).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn page_history_rejects_max_chars_and_children_is_unchanged() {
        for args in [
            &["page-history", "show", "42", "5", "--max-chars", "10"][..],
            &["page-history", "diff", "42", "--max-chars", "10"],
            &["page-history", "list", "42", "--max-chars", "10"],
        ] {
            let error = parse(args).err().expect("--max-chars must be rejected");
            assert_eq!(error.kind(), ErrorKind::UnknownArgument);
        }
        match parse(&["children", "42", "--start", "3", "--limit", "5", "--json"])
            .unwrap()
            .command
        {
            Commands::Children(args) => {
                assert_eq!(args.start, 3);
                assert_eq!(args.limit, 5);
                assert!(args.json);
            }
            _ => panic!("expected children"),
        }
        assert!(parse(&["children", "--space", "DEV"]).is_ok());
        assert!(parse(&["children", "42", "--limit", "0"]).is_err());
    }

    #[test]
    fn existing_page_command_is_unchanged() {
        match parse(&["page", "42", "--format", "storage-html"])
            .unwrap()
            .command
        {
            Commands::Page(args) => assert_eq!(args.page_id_or_url, "42"),
            _ => panic!("expected page"),
        }
        assert!(parse(&["page", "42", "--json"]).is_ok());
        assert!(parse(&["page", "42", "--json", "--format", "plain"]).is_err());
        assert!(parse(&["page", "42", "--language", "ja"]).is_ok());
    }
}
