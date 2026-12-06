//! GET-only access to page versions through the standard content endpoint.

use reqwest::Request;
use url::Url;

use super::{handle_response, ConfluenceClient};
use crate::error::ConfluenceError;
use crate::page_history::{parse_page_id, ContentVersion, VersionExpand};

impl ConfluenceClient {
    /// Build (without sending) the request for one version of a page.
    ///
    /// The latest version (`version == None`) carries no `status` or `version`
    /// query. An older version is requested as `status=historical&version=N`;
    /// `version=N` is never sent without `status=historical`. The page ID is
    /// reduced to its digits, so a URL argument never selects the host.
    pub fn content_version_request(
        &self,
        page_id: &str,
        version: Option<u32>,
        expand: VersionExpand,
    ) -> Result<Request, ConfluenceError> {
        let page_id = parse_page_id(page_id)?;
        let url: Url = self.api_url(&format!("/content/{page_id}"))?;
        let mut query = Vec::new();
        if let Some(version) = version {
            query.push(("status", "historical".to_string()));
            query.push(("version", version.to_string()));
        }
        query.push(("expand", expand.as_query().to_string()));
        Ok(self.client.get(url).query(&query).build()?)
    }

    /// Retrieve the latest (`None`) or a historical version of a page.
    pub async fn get_content_version(
        &self,
        page_id: &str,
        version: Option<u32>,
        expand: VersionExpand,
    ) -> Result<ContentVersion, ConfluenceError> {
        let request = self.content_version_request(page_id, version, expand)?;
        let response = self.client.execute(request).await?;
        handle_response(response, ConfluenceError::Unauthorized)
            .await
            .map_err(|error| match error {
                ConfluenceError::NotFound(_) => {
                    let target = match version {
                        Some(version) => format!("page {page_id} version {version}"),
                        None => format!("page {page_id}"),
                    };
                    ConfluenceError::NotFound(format!(
                        "{target} was not found, or is not visible to this token"
                    ))
                }
                other => other,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> ConfluenceClient {
        ConfluenceClient::new(
            "https://conf.example/confluence/",
            "/rest/api",
            "secret-token",
        )
        .unwrap()
    }

    fn query(request: &Request) -> Vec<(String, String)> {
        request
            .url()
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    #[test]
    fn latest_request_has_no_version_or_status() {
        let request = client()
            .content_version_request("42", None, VersionExpand::History)
            .unwrap();
        assert_eq!(request.method(), reqwest::Method::GET);
        assert_eq!(request.url().host_str(), Some("conf.example"));
        assert_eq!(request.url().path(), "/confluence/rest/api/content/42");
        assert_eq!(
            query(&request),
            vec![(
                "expand".to_string(),
                "version,history.previousVersion".to_string()
            )]
        );
    }

    #[test]
    fn historical_request_pairs_status_with_version() {
        let request = client()
            .content_version_request("42", Some(5), VersionExpand::Body)
            .unwrap();
        assert_eq!(request.method(), reqwest::Method::GET);
        assert_eq!(
            query(&request),
            vec![
                ("status".to_string(), "historical".to_string()),
                ("version".to_string(), "5".to_string()),
                ("expand".to_string(), "version,body.storage".to_string()),
            ]
        );
        let request = client()
            .content_version_request("42", Some(3), VersionExpand::HistoryAndBody)
            .unwrap();
        assert!(query(&request).contains(&(
            "expand".to_string(),
            "version,history.previousVersion,body.storage".to_string()
        )));
    }

    #[test]
    fn url_input_never_selects_the_host_and_empty_id_is_rejected() {
        let request = client()
            .content_version_request(
                "https://evil.example/pages/viewpage.action?pageId=77",
                None,
                VersionExpand::Body,
            )
            .unwrap();
        assert_eq!(request.url().host_str(), Some("conf.example"));
        assert_eq!(request.url().path(), "/confluence/rest/api/content/77");
        for bad in [
            "",
            "  ",
            "abc",
            "https://conf.example/display/SPACE/Title",
            "https://conf.example/pages/viewpage.action?pageId=",
        ] {
            assert!(client()
                .content_version_request(bad, None, VersionExpand::Body)
                .is_err());
        }
    }

    #[test]
    fn custom_api_path_is_kept() {
        let client = ConfluenceClient::new("https://conf.example", "/custom/api/", "t").unwrap();
        let request = client
            .content_version_request("9", None, VersionExpand::Body)
            .unwrap();
        assert_eq!(request.url().path(), "/custom/api/content/9");
    }
}
