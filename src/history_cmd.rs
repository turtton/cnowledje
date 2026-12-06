use cnowledje::client::ConfluenceClient;
use cnowledje::config::load_config;
use cnowledje::cql::extract_page_id;
use cnowledje::error::ConfluenceError;
use cnowledje::page_history::{
    diff_versions, format_diff_text, format_list_human, format_show_markdown, list_versions,
    show_version,
};

use crate::cli::page_history::{PageHistoryArgs, PageHistorySubcommand};

/// Resolve the effective list size: an explicit `--limit` may not exceed
/// `max_limit`; the implicit default is `default_limit` capped by `max_limit`.
pub fn resolve_limit(
    requested: Option<u32>,
    default_limit: u32,
    max_limit: u32,
) -> Result<u32, ConfluenceError> {
    let limit = match requested {
        Some(limit) if limit > max_limit => {
            return Err(ConfluenceError::LimitExceeded {
                requested: limit,
                max: max_limit,
            })
        }
        Some(limit) => limit,
        None => default_limit.min(max_limit),
    };
    if limit == 0 {
        return Err(ConfluenceError::InvalidArguments(
            "limit must be greater than zero".into(),
        ));
    }
    Ok(limit)
}

pub async fn run_page_history(args: PageHistoryArgs) -> Result<(), ConfluenceError> {
    match args.command {
        PageHistorySubcommand::List(args) => {
            let config = load_config(args.profile.as_deref())?;
            let page_id = extract_page_id(&args.page_id_or_url)?;
            let limit = resolve_limit(args.limit, config.default_limit, config.max_limit)?;
            let client = ConfluenceClient::new(&config.base_url, &config.api_path, &config.token)?;
            let output = list_versions(&page_id, args.from_version, limit, |version, expand| {
                client.get_content_version(&page_id, version, expand)
            })
            .await?;
            if args.json {
                println!("{}", serde_json::to_string_pretty(&output)?);
            } else {
                print!("{}", format_list_human(&output));
            }
        }
        PageHistorySubcommand::Show(args) => {
            let config = load_config(args.profile.as_deref())?;
            let page_id = extract_page_id(&args.page_id_or_url)?;
            let client = ConfluenceClient::new(&config.base_url, &config.api_path, &config.token)?;
            let output = show_version(
                &config.base_url,
                &page_id,
                args.version,
                args.language.as_deref(),
                |version, expand| client.get_content_version(&page_id, version, expand),
            )
            .await?;
            if args.json {
                println!("{}", serde_json::to_string_pretty(&output)?);
            } else {
                print!("{}", format_show_markdown(&output));
            }
        }
        PageHistorySubcommand::Diff(args) => {
            let config = load_config(args.profile.as_deref())?;
            let page_id = extract_page_id(&args.page_id_or_url)?;
            let client = ConfluenceClient::new(&config.base_url, &config.api_path, &config.token)?;
            let range = args.from_version.zip(args.to_version);
            let output = diff_versions(
                &page_id,
                range,
                args.language.as_deref(),
                |version, expand| client.get_content_version(&page_id, version, expand),
            )
            .await?;
            if args.json {
                println!("{}", serde_json::to_string_pretty(&output)?);
            } else {
                print!("{}", format_diff_text(&output));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::resolve_limit;

    #[test]
    fn limit_defaults_and_caps() {
        assert_eq!(resolve_limit(None, 10, 50).unwrap(), 10);
        assert_eq!(resolve_limit(None, 80, 50).unwrap(), 50);
        assert_eq!(resolve_limit(Some(50), 10, 50).unwrap(), 50);
        assert_eq!(resolve_limit(Some(1), 10, 50).unwrap(), 1);
    }

    #[test]
    fn limit_errors() {
        let error = resolve_limit(Some(51), 10, 50).unwrap_err();
        assert_eq!(error.kind(), "limit_exceeded");
        assert_eq!(
            resolve_limit(Some(0), 10, 50).unwrap_err().kind(),
            "invalid_arguments"
        );
        assert_eq!(
            resolve_limit(None, 0, 50).unwrap_err().kind(),
            "invalid_arguments"
        );
        assert_eq!(
            resolve_limit(None, 10, 0).unwrap_err().kind(),
            "invalid_arguments"
        );
    }
}
