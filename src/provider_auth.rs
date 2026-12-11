//! Just-in-time private link preview providers using OS Keychain secrets:
//! - **GitHub** (`github.com` → `api.github.com`): works unauthenticated for public repos,
//!   shows an inline `[Connect GitHub]` card for private repos, and authorizes in the user's
//!   default browser via RFC 8628 GitHub OAuth Device Flow, storing the token strictly in
//!   OpenIDEA's OS Keychain (`github_token`, injected only on egress to `api.github.com`).
//! - **Datadog** (`*.datadoghq.com` → `api.<site>`): previews live monitors & dashboards
//!   when `datadog_api_key` + `datadog_app_key` are connected in OS Keychain.
use crate::model::{DatadogOAuthMeta, LinkPreview};
use openidea_plugin::{HttpRequest, host};
use serde_json::Value;

pub const SECRET_GITHUB_TOKEN: &str = "github_token";
pub const SECRET_DATADOG_OAUTH_TOKEN: &str = "datadog_oauth_token";
pub const SECRET_DATADOG_REFRESH_TOKEN: &str = "datadog_refresh_token";
pub const SECRET_DATADOG_API_KEY: &str = "datadog_api_key";
pub const SECRET_DATADOG_APP_KEY: &str = "datadog_app_key";

/// GitHub's well-known public CLI OAuth Device Flow client ID (supports enterprise SAML SSO).
/// Users may override this with a custom OAuth App via the `githubOAuthClientId` setting.
pub const DEFAULT_GITHUB_DEVICE_CLIENT_ID: &str = "178c6fc778ccc68e1d6a";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitHubTarget {
    PullRequest {
        owner: String,
        repo: String,
        number: u64,
    },
    Issue {
        owner: String,
        repo: String,
        number: u64,
    },
    Commit {
        owner: String,
        repo: String,
        sha: String,
    },
    Repo {
        owner: String,
        repo: String,
    },
}

impl GitHubTarget {
    pub fn short_ref(&self) -> String {
        match self {
            Self::PullRequest {
                owner,
                repo,
                number,
            }
            | Self::Issue {
                owner,
                repo,
                number,
            } => format!("{owner}/{repo}#{number}"),
            Self::Commit { owner, repo, sha } => {
                let short: String = sha.chars().take(7).collect();
                format!("{owner}/{repo}@{short}")
            }
            Self::Repo { owner, repo } => format!("{owner}/{repo}"),
        }
    }

    pub fn api_url(&self) -> String {
        match self {
            Self::PullRequest {
                owner,
                repo,
                number,
            } => format!("https://api.github.com/repos/{owner}/{repo}/pulls/{number}"),
            Self::Issue {
                owner,
                repo,
                number,
            } => format!("https://api.github.com/repos/{owner}/{repo}/issues/{number}"),
            Self::Commit { owner, repo, sha } => {
                format!("https://api.github.com/repos/{owner}/{repo}/commits/{sha}")
            }
            Self::Repo { owner, repo } => format!("https://api.github.com/repos/{owner}/{repo}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatadogTarget {
    Monitor { host: String, id: String },
    Dashboard { host: String, id: String },
    Notebook { host: String, id: String },
    Incident { host: String, id: String },
    ShortLink { host: String, path: String },
    Resource { host: String, section: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatadogOAuthDiscovery {
    pub site: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: String,
    pub mcp_endpoint: String,
    pub scope: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatadogOAuthToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderFetchResult {
    /// Not a specialized private-link provider URL — caller should use generic OpenGraph/oEmbed.
    NotMatched,
    /// Successfully built a rich preview (or an inline `[Connect]` auth card).
    Preview(Box<LinkPreview>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceFlowStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval_sec: u32,
    pub expires_in_sec: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevicePollOutcome {
    Pending,
    SlowDown { new_interval_sec: u32 },
    Authorized { access_token: String },
    Denied(String),
    Expired,
}

/// Active non-blocking GitHub Device Flow tracked in memory (never written to disk).
#[derive(Clone, Debug)]
pub struct PendingGitHubAuth {
    pub client_id: String,
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval_sec: u32,
    pub polls_remaining: u32,
    pub tab_id: String,
    pub tab_key: String,
    pub url: String,
    pub message_ts: Option<String>,
}

/// Parses a GitHub URL (`https://github.com/...`, `http://github.com/...`, or bare `github.com/...`)
/// into a structured GitHub API target.
pub fn parse_github_url(url: &str) -> Option<GitHubTarget> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("https://www.github.com/"))
        .or_else(|| trimmed.strip_prefix("http://www.github.com/"))
        .or_else(|| trimmed.strip_prefix("github.com/"))
        .or_else(|| trimmed.strip_prefix("www.github.com/"))?;
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return None;
    }
    let owner = segs[0];
    let repo = segs[1];
    // Skip GitHub meta routes that aren't repositories.
    if matches!(
        owner.to_ascii_lowercase().as_str(),
        "login"
            | "settings"
            | "organizations"
            | "orgs"
            | "marketplace"
            | "explore"
            | "notifications"
            | "search"
            | "features"
            | "sponsors"
            | "topics"
    ) {
        return None;
    }
    if !is_valid_gh_segment(owner) || !is_valid_gh_segment(repo) {
        return None;
    }
    if segs.len() >= 4 && segs[2] == "pull" {
        if let Ok(number) = segs[3].parse::<u64>() {
            return Some(GitHubTarget::PullRequest {
                owner: owner.to_owned(),
                repo: repo.to_owned(),
                number,
            });
        }
    } else if segs.len() >= 4 && segs[2] == "issues" {
        if let Ok(number) = segs[3].parse::<u64>() {
            return Some(GitHubTarget::Issue {
                owner: owner.to_owned(),
                repo: repo.to_owned(),
                number,
            });
        }
    } else if segs.len() >= 4
        && segs[2] == "commit"
        && segs[3].len() >= 7
        && segs[3].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Some(GitHubTarget::Commit {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            sha: segs[3].to_owned(),
        });
    } else if segs.len() == 2 {
        return Some(GitHubTarget::Repo {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
        });
    }
    None
}

fn is_valid_gh_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Parses a Datadog tenant URL (`https://`, `http://`, or bare `*.datadoghq.com`, `*.datadoghq.eu`, `*.ddog-gov.com`).
pub fn parse_datadog_url(url: &str) -> Option<DatadogTarget> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    if rest.contains("://") {
        return None;
    }
    let (host_part, path_part) = rest.split_once('/')?;
    let host = host_part.split(':').next()?.to_ascii_lowercase();
    if !is_datadog_host(&host) {
        return None;
    }
    let path = path_part.split(['?', '#']).next().unwrap_or("");
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() >= 2 && segs[0] == "monitors" && segs[1].bytes().all(|b| b.is_ascii_digit()) {
        return Some(DatadogTarget::Monitor {
            host,
            id: segs[1].to_owned(),
        });
    }
    if segs.len() >= 2 && segs[0] == "dashboard" && !segs[1].is_empty() {
        return Some(DatadogTarget::Dashboard {
            host,
            id: segs[1].to_owned(),
        });
    }
    if segs.len() >= 2
        && (segs[0] == "notebook" || segs[0] == "notebooks")
        && segs[1].bytes().all(|b| b.is_ascii_digit())
    {
        return Some(DatadogTarget::Notebook {
            host,
            id: segs[1].to_owned(),
        });
    }
    if segs.len() >= 2 && segs[0] == "incidents" && !segs[1].is_empty() {
        return Some(DatadogTarget::Incident {
            host,
            id: segs[1].to_owned(),
        });
    }
    if !segs.is_empty() && (segs[0] == "s" || segs[0] == "u") {
        return Some(DatadogTarget::ShortLink {
            host,
            path: format!("/{}", path_part.trim_start_matches('/')),
        });
    }
    if let Some(first) = segs.first() {
        let section = match *first {
            "logs" => "Logs Explorer",
            "apm" => "APM",
            "notebook" | "notebooks" => "Notebook",
            "slo" => "SLO",
            "incidents" => "Incidents",
            "metric" | "metrics" => "Metrics",
            "synthetics" => "Synthetics",
            "infrastructure" | "orchestration" | "containers" => "Infrastructure",
            "rum" => "RUM",
            "monitors" => "Monitors",
            _ => "Datadog",
        };
        return Some(DatadogTarget::Resource {
            host,
            section: section.to_owned(),
        });
    }
    None
}

pub fn is_datadog_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    h == "datadoghq.com"
        || h.ends_with(".datadoghq.com")
        || h == "datadoghq.eu"
        || h.ends_with(".datadoghq.eu")
        || h == "ddog-gov.com"
        || h.ends_with(".ddog-gov.com")
}

/// Normalizes and validates a Datadog API site domain (e.g. `us3.datadoghq.com`).
pub fn normalize_datadog_site(raw: &str) -> Option<String> {
    let clean = raw
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("api.")
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    is_datadog_host(&clean).then_some(clean)
}

/// Infers the Datadog API site from a configured setting, regional hostname, or CSP header probe.
pub fn resolve_datadog_site(host: &str, configured_site: &str) -> String {
    if let Some(site) = normalize_datadog_site(configured_site) {
        return site;
    }
    let h = host.to_ascii_lowercase();
    for regional in [
        "us3.datadoghq.com",
        "us5.datadoghq.com",
        "ap1.datadoghq.com",
        "datadoghq.eu",
        "ddog-gov.com",
    ] {
        if h == regional || h.ends_with(&format!(".{regional}")) {
            return regional.to_owned();
        }
    }
    // Best-effort site detection from Datadog's CSP report-uri (`ddtags=site%3Aus3.datadoghq.com`).
    if let Ok(resp) = host::fetch(&HttpRequest {
        method: "HEAD".into(),
        url: format!("https://{h}/"),
        headers: Vec::new(),
        body: None,
        timeout_ms: Some(3_000),
    }) {
        for (k, v) in &resp.headers {
            if k.eq_ignore_ascii_case("content-security-policy")
                && let Some(site) = extract_dd_site_from_csp(v)
            {
                return site;
            }
        }
    }
    "datadoghq.com".into()
}

pub fn extract_dd_site_from_csp(header: &str) -> Option<String> {
    let lower = header.to_ascii_lowercase();
    for prefix in ["site%3a", "site:"] {
        if let Some(idx) = lower.find(prefix) {
            let rest = &lower[idx + prefix.len()..];
            let candidate: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
                .collect();
            if let Some(valid) = normalize_datadog_site(&candidate) {
                return Some(valid);
            }
        }
    }
    None
}

/// Extracts the Datadog dashboard ID (`abc-def-ghi`) from any Datadog dashboard URL.
pub fn extract_dashboard_id_from_url(url: &str) -> Option<String> {
    match parse_datadog_url(url)? {
        DatadogTarget::Dashboard { id, .. } => Some(id),
        _ => None,
    }
}

/// Attempts to fetch a specialized rich preview for GitHub or Datadog links.
/// Returns `ProviderFetchResult::NotMatched` for all other URLs.
pub fn fetch_provider_preview(
    url: &str,
    datadog_site: &str,
    datadog_oauth: Option<&DatadogOAuthMeta>,
) -> ProviderFetchResult {
    let mut discovered = None;
    fetch_provider_preview_with_dashboards(url, datadog_site, datadog_oauth, &[], &mut discovered)
}

/// Same as `fetch_provider_preview`, plus accepts recently-seen Datadog dashboard IDs to speed up
/// strict widget-title resolution on `/s/...` share links and reports any newly matched dashboard ID.
pub fn fetch_provider_preview_with_dashboards(
    url: &str,
    datadog_site: &str,
    datadog_oauth: Option<&DatadogOAuthMeta>,
    known_datadog_dashboards: &[String],
    discovered_dashboard: &mut Option<String>,
) -> ProviderFetchResult {
    if let Some(target) = parse_github_url(url) {
        return ProviderFetchResult::Preview(Box::new(fetch_github_preview(url, &target)));
    }
    if let Some(target) = parse_datadog_url(url) {
        return ProviderFetchResult::Preview(Box::new(fetch_datadog_preview(
            url,
            &target,
            datadog_site,
            datadog_oauth,
            known_datadog_dashboards,
            discovered_dashboard,
        )));
    }
    ProviderFetchResult::NotMatched
}

fn fetch_github_preview(url: &str, target: &GitHubTarget) -> LinkPreview {
    let has_token = host::secret_is_set(SECRET_GITHUB_TOKEN);
    let mut headers = vec![
        ("Accept".into(), "application/vnd.github+json".into()),
        ("X-GitHub-Api-Version".into(), "2022-11-28".into()),
        ("User-Agent".into(), "OpenIDEASlack/0.1".into()),
    ];
    if has_token {
        headers.push((
            "Authorization".into(),
            format!("Bearer {{{{secret:{SECRET_GITHUB_TOKEN}}}}}"),
        ));
    }

    let api_url = target.api_url();
    match host::fetch(&HttpRequest {
        method: "GET".into(),
        url: api_url,
        headers,
        body: None,
        timeout_ms: Some(8_000),
    }) {
        Ok(resp) if resp.status < 300 => {
            if let Ok(json) = serde_json::from_slice::<Value>(&resp.body)
                && let Some(card) = parse_github_api_response(url, target, &json)
            {
                return card;
            }
            github_auth_card(url, target, has_token)
        }
        Ok(resp) if matches!(resp.status, 401 | 403 | 404) => {
            github_auth_card(url, target, has_token)
        }
        Err(openidea_plugin::Error::Denied(_)) => LinkPreview {
            url: url.to_owned(),
            site_name: Some("GitHub".into()),
            title: Some(target.short_ref()),
            needs_permission: true,
            ..LinkPreview::default()
        },
        _ => github_auth_card(url, target, has_token),
    }
}

fn github_auth_card(url: &str, target: &GitHubTarget, already_connected: bool) -> LinkPreview {
    let ref_label = target.short_ref();
    let prompt = if already_connected {
        format!(
            "Re-authorize GitHub (or enable org SAML SSO for your token) to preview {ref_label}"
        )
    } else {
        format!("Sign in to GitHub to preview {ref_label}")
    };
    LinkPreview {
        url: url.to_owned(),
        site_name: Some("GitHub".into()),
        title: Some(ref_label),
        color: Some("#24292f".into()),
        auth_provider: Some("github".into()),
        auth_prompt: Some(prompt),
        ..LinkPreview::default()
    }
}

/// Parses a GitHub REST API v3 JSON payload for a PR, Issue, Commit, or Repository.
pub fn parse_github_api_response(
    url: &str,
    target: &GitHubTarget,
    v: &Value,
) -> Option<LinkPreview> {
    match target {
        GitHubTarget::PullRequest {
            owner,
            repo,
            number,
        } => {
            let title = v["title"].as_str()?.trim();
            let merged = v["merged"].as_bool().unwrap_or(false)
                || v["merged_at"].as_str().is_some_and(|s| !s.is_empty());
            let draft = v["draft"].as_bool().unwrap_or(false);
            let state = v["state"].as_str().unwrap_or("open");
            let (badge, color) = if merged {
                ("Merged", "#8250df")
            } else if draft {
                ("Draft", "#6e7781")
            } else if state == "closed" {
                ("Closed", "#cf222e")
            } else {
                ("Open", "#1a7f37")
            };
            let author = v["user"]["login"].as_str().map(|l| format!("@{l}"));
            let avatar = v["user"]["avatar_url"]
                .as_str()
                .filter(|s| s.starts_with("https://"))
                .map(compact_avatar_url);

            let mut fields = Vec::new();
            if let (Some(add), Some(del)) = (v["additions"].as_u64(), v["deletions"].as_u64()) {
                fields.push(format!("+{add} -{del}"));
            }
            if let Some(files) = v["changed_files"].as_u64() {
                fields.push(format!(
                    "{files} {}",
                    if files == 1 { "file" } else { "files" }
                ));
            }
            if let (Some(head), Some(base)) = (v["head"]["ref"].as_str(), v["base"]["ref"].as_str())
            {
                fields.push(format!("{head} -> {base}"));
            }

            Some(LinkPreview {
                url: url.to_owned(),
                title: Some(format!("#{number} {title}")),
                text: clean_excerpt(v["body"].as_str(), 180),
                site_name: Some("GitHub".into()),
                author_name: author,
                badge: Some(badge.into()),
                fields,
                color: Some(color.into()),
                footer: Some(format!("{owner}/{repo}")),
                thumb_url: avatar,
                ..LinkPreview::default()
            })
        }
        GitHubTarget::Issue {
            owner,
            repo,
            number,
        } => {
            let title = v["title"].as_str()?.trim();
            let state = v["state"].as_str().unwrap_or("open");
            let (badge, color) = if state == "closed" {
                ("Closed", "#8250df")
            } else {
                ("Open", "#1a7f37")
            };
            let author = v["user"]["login"].as_str().map(|l| format!("@{l}"));
            let avatar = v["user"]["avatar_url"]
                .as_str()
                .filter(|s| s.starts_with("https://"))
                .map(compact_avatar_url);
            let mut fields = Vec::new();
            if let Some(comments) = v["comments"].as_u64() {
                fields.push(format!(
                    "{comments} {}",
                    if comments == 1 { "comment" } else { "comments" }
                ));
            }
            if let Some(labels) = v["labels"].as_array() {
                for lbl in labels.iter().take(3) {
                    if let Some(name) = lbl["name"].as_str() {
                        fields.push(name.to_owned());
                    }
                }
            }
            Some(LinkPreview {
                url: url.to_owned(),
                title: Some(format!("#{number} {title}")),
                text: clean_excerpt(v["body"].as_str(), 180),
                site_name: Some("GitHub".into()),
                author_name: author,
                badge: Some(badge.into()),
                fields,
                color: Some(color.into()),
                footer: Some(format!("{owner}/{repo}")),
                thumb_url: avatar,
                ..LinkPreview::default()
            })
        }
        GitHubTarget::Commit { owner, repo, sha } => {
            let raw_msg = v["commit"]["message"].as_str()?;
            let first_line = raw_msg.lines().next().unwrap_or(raw_msg).trim();
            let short: String = sha.chars().take(7).collect();
            let author = v["author"]["login"]
                .as_str()
                .map(|l| format!("@{l}"))
                .or_else(|| v["commit"]["author"]["name"].as_str().map(str::to_owned));
            let avatar = v["author"]["avatar_url"]
                .as_str()
                .filter(|s| s.starts_with("https://"))
                .map(compact_avatar_url);
            let mut fields = Vec::new();
            if let (Some(add), Some(del)) = (
                v["stats"]["additions"].as_u64(),
                v["stats"]["deletions"].as_u64(),
            ) {
                fields.push(format!("+{add} -{del}"));
            }
            if let Some(files) = v["files"].as_array() {
                let n = files.len();
                fields.push(format!("{n} {}", if n == 1 { "file" } else { "files" }));
            }
            Some(LinkPreview {
                url: url.to_owned(),
                title: Some(format!("{short}: {first_line}")),
                site_name: Some("GitHub".into()),
                author_name: author,
                badge: Some("Commit".into()),
                fields,
                color: Some("#24292f".into()),
                footer: Some(format!("{owner}/{repo}")),
                thumb_url: avatar,
                ..LinkPreview::default()
            })
        }
        GitHubTarget::Repo { owner, repo } => {
            let full = v["full_name"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{owner}/{repo}"));
            let private = v["private"].as_bool().unwrap_or(false);
            let avatar = v["owner"]["avatar_url"]
                .as_str()
                .filter(|s| s.starts_with("https://"))
                .map(compact_avatar_url);
            let mut fields = Vec::new();
            if let Some(lang) = v["language"].as_str().filter(|s| !s.is_empty()) {
                fields.push(lang.to_owned());
            }
            if let Some(stars) = v["stargazers_count"].as_u64() {
                fields.push(format!("★ {stars}"));
            }
            Some(LinkPreview {
                url: url.to_owned(),
                title: Some(full),
                text: clean_excerpt(v["description"].as_str(), 180),
                site_name: Some("GitHub".into()),
                badge: Some(if private { "Private" } else { "Public" }.into()),
                fields,
                color: Some("#24292f".into()),
                thumb_url: avatar,
                ..LinkPreview::default()
            })
        }
    }
}

fn compact_avatar_url(raw: &str) -> String {
    if raw.contains('?') {
        format!("{raw}&s=96")
    } else {
        format!("{raw}?s=96")
    }
}

pub fn has_datadog_credentials() -> bool {
    host::secret_is_set(SECRET_DATADOG_OAUTH_TOKEN)
        || (host::secret_is_set(SECRET_DATADOG_API_KEY)
            && host::secret_is_set(SECRET_DATADOG_APP_KEY))
}

/// Discovers Datadog's official MCP OAuth 2.1 metadata (RFC 8414) for `site` (e.g. `us3.datadoghq.com`),
/// falling back cleanly to Datadog's standard OAuth 2.1 endpoints for that site.
pub fn discover_datadog_oauth(site: &str) -> DatadogOAuthDiscovery {
    let clean_site = normalize_datadog_site(site).unwrap_or_else(|| "datadoghq.com".into());
    let default_mcp = format!("https://mcp.{clean_site}/api/unstable/mcp-server/mcp");
    let default_auth = format!("https://{clean_site}/oauth2/v1/authorize");
    let default_token = format!("https://{clean_site}/api/v2/oauth2/token");
    let default_reg = format!("https://{clean_site}/api/v2/oauth2/register");

    if let Ok(resp) = host::fetch(&HttpRequest {
        method: "GET".into(),
        url: format!("https://mcp.{clean_site}/.well-known/oauth-authorization-server"),
        headers: vec![("Accept".into(), "application/json".into())],
        body: None,
        timeout_ms: Some(5_000),
    }) && resp.status < 300
        && let Ok(v) = serde_json::from_slice::<Value>(&resp.body)
    {
        let auth_ep = v["authorization_endpoint"]
            .as_str()
            .filter(|u| is_trusted_datadog_https_url(u))
            .map(str::to_owned)
            .unwrap_or(default_auth);
        let token_ep = v["token_endpoint"]
            .as_str()
            .filter(|u| is_trusted_datadog_https_url(u))
            .map(str::to_owned)
            .unwrap_or(default_token);
        let reg_ep = v["registration_endpoint"]
            .as_str()
            .filter(|u| is_trusted_datadog_https_url(u))
            .map(str::to_owned)
            .unwrap_or(default_reg);
        let scope = v["scopes_supported"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|s| s.as_str())
            .unwrap_or("mcp_all")
            .to_owned();
        return DatadogOAuthDiscovery {
            site: clean_site,
            authorization_endpoint: auth_ep,
            token_endpoint: token_ep,
            registration_endpoint: reg_ep,
            mcp_endpoint: default_mcp,
            scope,
        };
    }

    DatadogOAuthDiscovery {
        site: clean_site,
        authorization_endpoint: default_auth,
        token_endpoint: default_token,
        registration_endpoint: default_reg,
        mcp_endpoint: default_mcp,
        scope: "mcp_all".into(),
    }
}

fn is_trusted_datadog_https_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    is_datadog_host(host)
}

/// Registers an RFC 7591 public PKCE OAuth 2.1 client with Datadog (`token_endpoint_auth_method: "none"`).
pub fn register_datadog_oauth_client(
    registration_endpoint: &str,
    redirect_uri: &str,
    scope: &str,
) -> Result<String, String> {
    if !is_trusted_datadog_https_url(registration_endpoint) {
        return Err("Refused untrusted Datadog OAuth registration endpoint.".into());
    }
    let payload = serde_json::json!({
        "client_name": "OpenIDEA Slack Link Previews",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "scope": scope,
    });
    let resp = host::fetch(&HttpRequest {
        method: "POST".into(),
        url: registration_endpoint.to_owned(),
        headers: vec![
            ("Content-Type".into(), "application/json".into()),
            ("Accept".into(), "application/json".into()),
        ],
        body: Some(payload.to_string().into_bytes()),
        timeout_ms: Some(10_000),
    })
    .map_err(|e| format!("Datadog OAuth client registration failed: {e:?}"))?;

    if resp.status >= 400 {
        return Err(format!(
            "Datadog OAuth registration returned HTTP {}.",
            resp.status
        ));
    }
    let json: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Invalid Datadog registration JSON: {e}"))?;
    json["client_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "Datadog registration response missing client_id.".into())
}

/// Exchanges an OAuth 2.1 PKCE authorization code for Datadog access + refresh tokens.
pub fn exchange_datadog_oauth_code(
    token_endpoint: &str,
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
    resource: &str,
) -> Result<DatadogOAuthToken, String> {
    if !is_trusted_datadog_https_url(token_endpoint) {
        return Err("Refused untrusted Datadog OAuth token endpoint.".into());
    }
    let body = format!(
        "grant_type=authorization_code&client_id={}&code={}&redirect_uri={}&code_verifier={}&resource={}",
        crate::slack_api::url_encode(client_id),
        crate::slack_api::url_encode(code),
        crate::slack_api::url_encode(redirect_uri),
        crate::slack_api::url_encode(code_verifier),
        crate::slack_api::url_encode(resource),
    );
    let resp = host::fetch(&HttpRequest {
        method: "POST".into(),
        url: token_endpoint.to_owned(),
        headers: vec![
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
            ("Accept".into(), "application/json".into()),
        ],
        body: Some(body.into_bytes()),
        timeout_ms: Some(10_000),
    })
    .map_err(|e| format!("Datadog OAuth token exchange failed: {e:?}"))?;

    if resp.status >= 400 {
        let msg = serde_json::from_slice::<Value>(&resp.body)
            .ok()
            .and_then(|v| {
                v["error_description"]
                    .as_str()
                    .or_else(|| v["error"].as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| format!("HTTP {}", resp.status));
        return Err(format!("Datadog OAuth token exchange failed: {msg}"));
    }
    let json: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Invalid Datadog token JSON: {e}"))?;
    let access_token = json["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Datadog token response missing access_token.".to_owned())?
        .to_owned();
    let refresh_token = json["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(DatadogOAuthToken {
        access_token,
        refresh_token,
    })
}

/// Silently refreshes an expired Datadog OAuth 2.1 access token using `{{secret:datadog_refresh_token}}`
/// (expanded on egress by the OpenIDEA host without exposing the refresh token to plugin memory).
pub fn refresh_datadog_oauth_token(meta: &DatadogOAuthMeta) -> Result<DatadogOAuthToken, String> {
    if !is_trusted_datadog_https_url(&meta.token_endpoint)
        || meta.client_id.is_empty()
        || !host::secret_is_set(SECRET_DATADOG_REFRESH_TOKEN)
    {
        return Err("Datadog refresh token unavailable.".into());
    }
    let mut body = format!(
        "grant_type=refresh_token&client_id={}&refresh_token={{{{secret:{SECRET_DATADOG_REFRESH_TOKEN}}}}}",
        crate::slack_api::url_encode(&meta.client_id),
    );
    if !meta.mcp_endpoint.is_empty() {
        body.push_str("&resource=");
        body.push_str(&crate::slack_api::url_encode(&meta.mcp_endpoint));
    }
    let resp = host::fetch(&HttpRequest {
        method: "POST".into(),
        url: meta.token_endpoint.clone(),
        headers: vec![
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
            ("Accept".into(), "application/json".into()),
        ],
        body: Some(body.into_bytes()),
        timeout_ms: Some(10_000),
    })
    .map_err(|e| format!("Datadog OAuth refresh failed: {e:?}"))?;

    if resp.status >= 400 {
        return Err(format!(
            "Datadog OAuth refresh returned HTTP {}.",
            resp.status
        ));
    }
    let json: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Invalid Datadog refresh JSON: {e}"))?;
    let access_token = json["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Datadog refresh response missing access_token.".to_owned())?
        .to_owned();
    let refresh_token = json["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(DatadogOAuthToken {
        access_token,
        refresh_token,
    })
}

fn try_refresh_datadog_oauth_in_keychain(meta: &DatadogOAuthMeta) -> bool {
    match refresh_datadog_oauth_token(meta) {
        Ok(tok) => {
            if host::secret_set(SECRET_DATADOG_OAUTH_TOKEN, &tok.access_token).is_err() {
                return false;
            }
            if let Some(refresh) = &tok.refresh_token {
                let _ = host::secret_set(SECRET_DATADOG_REFRESH_TOKEN, refresh);
            }
            true
        }
        Err(_) => false,
    }
}

fn effective_datadog_meta(
    host_name: &str,
    configured_site: &str,
    oauth_meta: Option<&DatadogOAuthMeta>,
) -> DatadogOAuthMeta {
    if let Some(m) = oauth_meta
        && !m.site.is_empty()
        && !m.mcp_endpoint.is_empty()
    {
        return m.clone();
    }
    let site = resolve_datadog_site(host_name, configured_site);
    DatadogOAuthMeta {
        mcp_endpoint: format!("https://mcp.{site}/api/unstable/mcp-server/mcp"),
        token_endpoint: format!("https://{site}/api/v2/oauth2/token"),
        client_id: String::new(),
        site,
    }
}

fn fetch_datadog_preview(
    url: &str,
    target: &DatadogTarget,
    configured_site: &str,
    oauth_meta: Option<&DatadogOAuthMeta>,
    known_dashboards: &[String],
    discovered_dashboard: &mut Option<String>,
) -> LinkPreview {
    let has_oauth = host::secret_is_set(SECRET_DATADOG_OAUTH_TOKEN);
    let has_keys =
        host::secret_is_set(SECRET_DATADOG_API_KEY) && host::secret_is_set(SECRET_DATADOG_APP_KEY);
    if !has_oauth && !has_keys {
        let (host, label) = match target {
            DatadogTarget::Monitor { host, id } => (host.as_str(), format!("Monitor #{id}")),
            DatadogTarget::Dashboard { host, id } => (host.as_str(), format!("Dashboard {id}")),
            DatadogTarget::Notebook { host, id } => (host.as_str(), format!("Notebook #{id}")),
            DatadogTarget::Incident { host, id } => (host.as_str(), format!("Incident {id}")),
            DatadogTarget::ShortLink { host, .. } => {
                (host.as_str(), format!("Share Link ({host})"))
            }
            DatadogTarget::Resource { host, section } => {
                (host.as_str(), format!("{section} ({host})"))
            }
        };
        return datadog_auth_card(url, host, &label, false);
    }

    match target {
        DatadogTarget::Monitor { host, id } => {
            let meta = effective_datadog_meta(host, configured_site, oauth_meta);
            // 1. Direct REST API when legacy API keys are configured.
            let api_url = format!("https://api.{}/api/v1/monitor/{id}", meta.site);
            if has_keys
                && let Ok(json) = datadog_api_get_with_keys(&api_url)
                && let Some(mut card) = parse_datadog_monitor(url, id, &json)
            {
                if let Some(spec) =
                    crate::datadog_chart::extract_monitor_widget(&json, current_epoch_sec())
                {
                    enrich_datadog_widget_thumbnail(
                        &mut card,
                        None,
                        &meta,
                        true,
                        &spec,
                        &format!("mon-{id}"),
                    );
                }
                return card;
            }
            // 2. Datadog OAuth 2.1 + MCP Server (`search_datadog_monitors`, zero API keys!).
            if has_oauth {
                match McpSession::connect(&meta) {
                    Ok(mut sess) => {
                        match sess.call_tool(
                            "search_datadog_monitors",
                            serde_json::json!({ "query": format!("id:{id}") }),
                        ) {
                            Ok(val) => {
                                if let Some((mut card, raw_mon)) =
                                    parse_datadog_mcp_monitor_with_raw(url, id, &val)
                                {
                                    if let Some(mon_json) = raw_mon
                                        && let Some(spec) =
                                            crate::datadog_chart::extract_monitor_widget(
                                                &mon_json,
                                                current_epoch_sec(),
                                            )
                                    {
                                        enrich_datadog_widget_thumbnail(
                                            &mut card,
                                            Some(&mut sess),
                                            &meta,
                                            has_keys,
                                            &spec,
                                            &format!("mon-{id}"),
                                        );
                                    }
                                    return card;
                                }
                            }
                            Err(DatadogErr::Auth) => {
                                return datadog_auth_card(
                                    url,
                                    host,
                                    &format!("Monitor #{id}"),
                                    true,
                                );
                            }
                            Err(DatadogErr::Denied) => {
                                return datadog_permission_card(url, &format!("Monitor #{id}"));
                            }
                            Err(DatadogErr::Other) => {}
                        }
                    }
                    Err(DatadogErr::Auth) => {
                        return datadog_auth_card(url, host, &format!("Monitor #{id}"), true);
                    }
                    Err(DatadogErr::Denied) => {
                        return datadog_permission_card(url, &format!("Monitor #{id}"));
                    }
                    Err(DatadogErr::Other) => {}
                }
            }
            LinkPreview {
                url: url.to_owned(),
                site_name: Some("Datadog".into()),
                title: Some(format!("Datadog Monitor #{id}")),
                badge: Some("Monitor".into()),
                color: Some("#632ca6".into()),
                footer: Some(host.clone()),
                ..LinkPreview::default()
            }
        }
        DatadogTarget::Dashboard { host, id } => {
            *discovered_dashboard = Some(id.clone());
            let meta = effective_datadog_meta(host, configured_site, oauth_meta);
            let api_url = format!("https://api.{}/api/v1/dashboard/{id}", meta.site);
            if has_keys
                && let Ok(json) = datadog_api_get_with_keys(&api_url)
                && let Some(mut card) = parse_datadog_dashboard(url, id, &json)
            {
                if let Some(spec) = crate::datadog_chart::extract_dashboard_widget(url, &json) {
                    apply_focused_widget_metadata(&mut card, url, &spec);
                    let cache_key = dashboard_chart_cache_key(id, &spec);
                    enrich_datadog_widget_thumbnail(
                        &mut card, None, &meta, true, &spec, &cache_key,
                    );
                }
                return card;
            }
            if has_oauth {
                match McpSession::connect(&meta) {
                    Ok(mut sess) => {
                        match sess.call_tool(
                            "get_datadog_dashboard",
                            serde_json::json!({ "dashboard_id": id }),
                        ) {
                            Ok(val) => {
                                if let Some((mut card, raw_dash)) =
                                    parse_datadog_mcp_dashboard_with_raw(url, id, &val)
                                {
                                    if let Some(dash_json) = raw_dash
                                        && let Some(spec) =
                                            crate::datadog_chart::extract_dashboard_widget(
                                                url, &dash_json,
                                            )
                                    {
                                        apply_focused_widget_metadata(&mut card, url, &spec);
                                        let cache_key = dashboard_chart_cache_key(id, &spec);
                                        enrich_datadog_widget_thumbnail(
                                            &mut card,
                                            Some(&mut sess),
                                            &meta,
                                            has_keys,
                                            &spec,
                                            &cache_key,
                                        );
                                    }
                                    return card;
                                }
                            }
                            Err(DatadogErr::Auth) => {
                                return datadog_auth_card(
                                    url,
                                    host,
                                    &format!("Dashboard {id}"),
                                    true,
                                );
                            }
                            Err(DatadogErr::Denied) => {
                                return datadog_permission_card(url, &format!("Dashboard {id}"));
                            }
                            Err(DatadogErr::Other) => {}
                        }
                    }
                    Err(DatadogErr::Auth) => {
                        return datadog_auth_card(url, host, &format!("Dashboard {id}"), true);
                    }
                    Err(DatadogErr::Denied) => {
                        return datadog_permission_card(url, &format!("Dashboard {id}"));
                    }
                    Err(DatadogErr::Other) => {}
                }
            }
            LinkPreview {
                url: url.to_owned(),
                site_name: Some("Datadog".into()),
                title: Some(format!("Datadog Dashboard {id}")),
                badge: Some("Dashboard".into()),
                color: Some("#632ca6".into()),
                footer: Some(host.clone()),
                ..LinkPreview::default()
            }
        }
        DatadogTarget::Notebook { host, id } => {
            let meta = effective_datadog_meta(host, configured_site, oauth_meta);
            if has_oauth {
                let nb_id = id.parse::<u64>().ok();
                let args = match nb_id {
                    Some(n) => serde_json::json!({ "notebook_id": n }),
                    None => serde_json::json!({ "notebook_id": id }),
                };
                match call_datadog_mcp_tool(&meta, "get_datadog_notebook", args) {
                    Ok(val) => {
                        if let Some(card) = parse_datadog_mcp_generic(url, "Notebook", id, &val) {
                            return card;
                        }
                    }
                    Err(DatadogErr::Auth) => {
                        return datadog_auth_card(url, host, &format!("Notebook #{id}"), true);
                    }
                    Err(DatadogErr::Denied) => {
                        return datadog_permission_card(url, &format!("Notebook #{id}"));
                    }
                    Err(DatadogErr::Other) => {}
                }
            }
            LinkPreview {
                url: url.to_owned(),
                site_name: Some("Datadog".into()),
                title: Some(format!("Datadog Notebook #{id}")),
                badge: Some("Notebook".into()),
                color: Some("#632ca6".into()),
                footer: Some(host.clone()),
                ..LinkPreview::default()
            }
        }
        DatadogTarget::Incident { host, id } => {
            let meta = effective_datadog_meta(host, configured_site, oauth_meta);
            if has_oauth {
                match call_datadog_mcp_tool(
                    &meta,
                    "get_datadog_incident",
                    serde_json::json!({ "incident_id": id }),
                ) {
                    Ok(val) => {
                        if let Some(card) = parse_datadog_mcp_generic(url, "Incident", id, &val) {
                            return card;
                        }
                    }
                    Err(DatadogErr::Auth) => {
                        return datadog_auth_card(url, host, &format!("Incident {id}"), true);
                    }
                    Err(DatadogErr::Denied) => {
                        return datadog_permission_card(url, &format!("Incident {id}"));
                    }
                    Err(DatadogErr::Other) => {}
                }
            }
            LinkPreview {
                url: url.to_owned(),
                site_name: Some("Datadog".into()),
                title: Some(format!("Datadog Incident {id}")),
                badge: Some("Incident".into()),
                color: Some("#e01e5a".into()),
                footer: Some(host.clone()),
                ..LinkPreview::default()
            }
        }
        DatadogTarget::ShortLink { host, path } => {
            let meta = effective_datadog_meta(host, configured_site, oauth_meta);
            // 1. Try Datadog MCP `widgets` toolset (`get_widget`), which officially supports
            // URL resolution of Datadog `/s/...` and `/u/...` share links using OAuth 2.1!
            if has_oauth {
                match McpSession::connect(&meta) {
                    Ok(mut sess) => {
                        if let Some(card) = fetch_card_via_get_widget(
                            &mut sess,
                            url,
                            host,
                            None,
                            None,
                            known_dashboards,
                            discovered_dashboard,
                        ) {
                            return card;
                        }
                    }
                    Err(DatadogErr::Auth) => {
                        return datadog_auth_card(url, host, &format!("Share Link ({host})"), true);
                    }
                    Err(DatadogErr::Denied) => {
                        return datadog_permission_card(url, &format!("Share Link ({host})"));
                    }
                    Err(DatadogErr::Other) => {}
                }
            }
            // 2. Fallback: probe the shortlink directly with OAuth Bearer in case Datadog redirects it.
            if is_datadog_host(host)
                && has_oauth
                && let Ok(resp) = host::fetch(&HttpRequest {
                    method: "GET".into(),
                    url: format!("https://{host}{path}"),
                    headers: vec![
                        (
                            "Authorization".into(),
                            format!("Bearer {{{{secret:{SECRET_DATADOG_OAUTH_TOKEN}}}}}"),
                        ),
                        ("Accept".into(), "text/html,application/json".into()),
                    ],
                    body: None,
                    timeout_ms: Some(5_000),
                })
            {
                if let Some(loc) = resp
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("location"))
                    .map(|(_, v)| v.as_str())
                    && let Some(resolved) = parse_datadog_url(loc)
                    && !matches!(resolved, DatadogTarget::ShortLink { .. })
                {
                    let mut card = fetch_datadog_preview(
                        loc,
                        &resolved,
                        configured_site,
                        oauth_meta,
                        known_dashboards,
                        discovered_dashboard,
                    );
                    card.url = url.to_owned();
                    return card;
                }
                if resp.status < 300 {
                    let body = String::from_utf8_lossy(&resp.body);
                    if let Some(mut og) = crate::link_preview::parse_opengraph_html(url, &body) {
                        og.site_name.get_or_insert_with(|| "Datadog".into());
                        og.badge.get_or_insert_with(|| "Datadog".into());
                        og.color.get_or_insert_with(|| "#632ca6".into());
                        return og;
                    }
                }
            }
            LinkPreview {
                url: url.to_owned(),
                site_name: Some("Datadog".into()),
                title: Some(format!("Datadog Share Link ({host})")),
                text: Some(format!(
                    "Datadog /s/ shortlinks could not be resolved via OAuth on {}. Copy the browser address bar URL (/dashboard/... or /monitors/...) for live widget chart previews.",
                    meta.site
                )),
                badge: Some("Connected".into()),
                color: Some("#632ca6".into()),
                footer: Some(host.clone()),
                ..LinkPreview::default()
            }
        }
        DatadogTarget::Resource { host, section } => {
            let mut fields = Vec::new();
            if let Some(q) = extract_url_query_param(url, "query")
                && !q.is_empty()
            {
                let truncated: String = q.chars().take(60).collect();
                fields.push(truncated);
            }
            LinkPreview {
                url: url.to_owned(),
                site_name: Some("Datadog".into()),
                title: Some(format!("Datadog {section}")),
                badge: Some(section.clone()),
                fields,
                color: Some("#632ca6".into()),
                footer: Some(host.clone()),
                ..LinkPreview::default()
            }
        }
    }
}

fn extract_url_query_param(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next()?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == name
        {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn datadog_permission_card(url: &str, title: &str) -> LinkPreview {
    LinkPreview {
        url: url.to_owned(),
        site_name: Some("Datadog".into()),
        title: Some(title.to_owned()),
        color: Some("#632ca6".into()),
        needs_permission: true,
        ..LinkPreview::default()
    }
}

enum DatadogErr {
    Auth,
    Denied,
    Other,
}

fn datadog_api_get_with_keys(api_url: &str) -> Result<Value, DatadogErr> {
    let headers = vec![
        ("Accept".into(), "application/json".into()),
        (
            "DD-API-KEY".into(),
            format!("{{{{secret:{SECRET_DATADOG_API_KEY}}}}}"),
        ),
        (
            "DD-APPLICATION-KEY".into(),
            format!("{{{{secret:{SECRET_DATADOG_APP_KEY}}}}}"),
        ),
    ];
    match host::fetch(&HttpRequest {
        method: "GET".into(),
        url: api_url.to_owned(),
        headers,
        body: None,
        timeout_ms: Some(8_000),
    }) {
        Ok(resp) if resp.status < 300 => {
            serde_json::from_slice::<Value>(&resp.body).map_err(|_| DatadogErr::Other)
        }
        Ok(resp) if matches!(resp.status, 401 | 403) => Err(DatadogErr::Auth),
        Err(openidea_plugin::Error::Denied(_)) => Err(DatadogErr::Denied),
        _ => Err(DatadogErr::Other),
    }
}

/// Reusable Streamable HTTP JSON-RPC 2.0 session against Datadog's remote MCP Server.
struct McpSession {
    endpoint: String,
    session_id: Option<String>,
    next_id: u64,
    tools_cache: Option<Vec<Value>>,
}

fn ensure_widgets_toolset(endpoint: &str) -> String {
    if endpoint.contains("toolsets=") {
        endpoint.to_owned()
    } else if endpoint.contains('?') {
        format!("{endpoint}&toolsets=core,widgets")
    } else {
        format!("{endpoint}?toolsets=core,widgets")
    }
}

impl McpSession {
    fn connect(meta: &DatadogOAuthMeta) -> Result<Self, DatadogErr> {
        match Self::try_connect(meta) {
            Err(DatadogErr::Auth) if try_refresh_datadog_oauth_in_keychain(meta) => {
                Self::try_connect(meta)
            }
            other => other,
        }
    }

    fn try_connect(meta: &DatadogOAuthMeta) -> Result<Self, DatadogErr> {
        if !is_trusted_datadog_https_url(&meta.mcp_endpoint) {
            return Err(DatadogErr::Other);
        }
        let endpoint = ensure_widgets_toolset(&meta.mcp_endpoint);
        let init_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "openidea-slack", "version": "0.1.0" }
            }
        });
        let init_resp = host::fetch(&HttpRequest {
            method: "POST".into(),
            url: endpoint.clone(),
            headers: vec![
                (
                    "Authorization".into(),
                    format!("Bearer {{{{secret:{SECRET_DATADOG_OAUTH_TOKEN}}}}}"),
                ),
                ("Content-Type".into(), "application/json".into()),
                (
                    "Accept".into(),
                    "application/json, text/event-stream".into(),
                ),
                ("MCP-Protocol-Version".into(), "2025-03-26".into()),
            ],
            body: Some(init_req.to_string().into_bytes()),
            timeout_ms: Some(8_000),
        });
        let session_id = match init_resp {
            Ok(r) if matches!(r.status, 401 | 403) => return Err(DatadogErr::Auth),
            Ok(r) if r.status < 300 => r
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("mcp-session-id"))
                .map(|(_, v)| v.clone()),
            Err(openidea_plugin::Error::Denied(_)) => return Err(DatadogErr::Denied),
            _ => None,
        };
        Ok(Self {
            endpoint,
            session_id,
            next_id: 2,
            tools_cache: None,
        })
    }

    fn post_rpc(&mut self, method: &str, params: Value) -> Result<Value, DatadogErr> {
        let id = self.next_id;
        self.next_id += 1;
        let req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut headers = vec![
            (
                "Authorization".into(),
                format!("Bearer {{{{secret:{SECRET_DATADOG_OAUTH_TOKEN}}}}}"),
            ),
            ("Content-Type".into(), "application/json".into()),
            (
                "Accept".into(),
                "application/json, text/event-stream".into(),
            ),
            ("MCP-Protocol-Version".into(), "2025-03-26".into()),
        ];
        if let Some(sid) = &self.session_id {
            headers.push(("Mcp-Session-Id".into(), sid.clone()));
        }
        let resp = match host::fetch(&HttpRequest {
            method: "POST".into(),
            url: self.endpoint.clone(),
            headers,
            body: Some(req.to_string().into_bytes()),
            timeout_ms: Some(10_000),
        }) {
            Ok(r) if matches!(r.status, 401 | 403) => return Err(DatadogErr::Auth),
            Ok(r) if r.status < 300 => r,
            Err(openidea_plugin::Error::Denied(_)) => return Err(DatadogErr::Denied),
            _ => return Err(DatadogErr::Other),
        };
        parse_mcp_jsonrpc_body(&resp.body).ok_or(DatadogErr::Other)
    }

    fn call_tool(&mut self, tool_name: &str, arguments: Value) -> Result<Value, DatadogErr> {
        self.post_rpc(
            "tools/call",
            serde_json::json!({
                "name": tool_name,
                "arguments": arguments,
            }),
        )
    }

    fn tool_schema(&mut self, tool_name: &str) -> Option<Value> {
        if self.tools_cache.is_none() {
            let list = self
                .post_rpc("tools/list", serde_json::json!({}))
                .ok()
                .and_then(|v| v["result"]["tools"].as_array().cloned())
                .unwrap_or_default();
            self.tools_cache = Some(list);
        }
        self.tools_cache.as_ref().and_then(|tools| {
            tools
                .iter()
                .find(|t| t["name"].as_str() == Some(tool_name))
                .and_then(|t| t.get("inputSchema").cloned())
        })
    }

    fn has_tool(&mut self, tool_name: &str) -> bool {
        self.tool_schema(tool_name).is_some()
    }
}

/// Uses Datadog's official MCP `widgets` toolset (`get_widget`) to resolve a share link (`/s/...`, `/u/...`)
/// or dashboard widget directly into a `LinkPreview` with live chart thumbnail.
fn fetch_card_via_get_widget(
    sess: &mut McpSession,
    url: &str,
    host_name: &str,
    dashboard_id: Option<&str>,
    widget_id: Option<&str>,
    known_dashboards: &[String],
    discovered_dashboard: &mut Option<String>,
) -> Option<LinkPreview> {
    let schema = sess.tool_schema("get_widget")?;
    let (from_sec, to_sec) = crate::datadog_chart::extract_time_range_sec(url);
    let args = crate::datadog_chart::build_get_widget_args(
        Some(&schema),
        url,
        dashboard_id,
        widget_id,
        from_sec,
        to_sec,
    );
    let rpc = sess.call_tool("get_widget", args).ok()?;
    let res = crate::datadog_chart::parse_widget_tool_result(&rpc)?;

    let widget_type = res
        .widget_type
        .clone()
        .unwrap_or_else(|| "timeseries".into());

    // Datadog `/s/...` share links strip the dashboard widget title (`widget_definition.title == ""`).
    // Look up the exact real dashboard widget title via known dashboards, `search_datadog_dashboards` +
    // `get_datadog_dashboard`, and `search_datadog_widgets` (`source_type: custom`) with strict matching.
    let resolved_title = if res.has_explicit_title {
        res.title.clone()
    } else {
        resolve_widget_title_strict(sess, &res, &widget_type, known_dashboards)
            .map(|(t, matched_dash)| {
                if let Some(did) = matched_dash {
                    *discovered_dashboard = Some(did);
                }
                t
            })
            .or_else(|| res.title.clone())
            .or_else(|| {
                res.queries
                    .first()
                    .and_then(|q| crate::datadog_chart::prettify_datadog_query_title(q))
            })
    };
    let title = resolved_title.unwrap_or_else(|| format!("Datadog Widget ({host_name})"));

    let mut card = LinkPreview {
        url: url.to_owned(),
        title: Some(title.clone()),
        text: None,
        site_name: Some("Datadog".into()),
        badge: Some(pretty_widget_badge(&widget_type)),
        color: Some("#632ca6".into()),
        footer: Some(host_name.to_owned()),
        ..LinkPreview::default()
    };

    if let Some(img_data) = res.image_data_url {
        let cache_key = format!("v2-img-{}", url_hash_hex(url));
        card.image_url = Some(format!("datadog-chart://{cache_key}"));
        card.image_data_url = Some(img_data);
        return Some(card);
    }
    if let Some(img_url) = res.image_url
        && is_trusted_datadog_https_url(&img_url)
        && let Ok(data_url) = crate::link_preview::fetch_thumbnail_data_url(&img_url)
    {
        card.image_url = Some(img_url);
        card.image_data_url = Some(data_url);
        return Some(card);
    }

    let eff_from = if res.from_sec > 0 {
        res.from_sec
    } else {
        from_sec
    };
    let eff_to = if res.to_sec > 0 { res.to_sec } else { to_sec };

    if let Some(table) = &res.table {
        let svg_data_url =
            crate::datadog_chart::render_table_svg_data_url(&title, table, eff_from, eff_to);
        let cache_key = format!("v2-tbl-{}", url_hash_hex(url));
        let mut fields = vec![
            format!("{} rows", table.rows.len()),
            format!("{} columns", table.columns.len()),
        ];
        if eff_from > 0 && eff_to > eff_from {
            let secs = eff_to - eff_from;
            if secs >= 86_400 {
                fields.push(format!("{}d", (secs as f64 / 86_400.0).round() as i64));
            } else if secs >= 3600 {
                fields.push(format!("{}h", (secs as f64 / 3600.0).round() as i64));
            } else {
                fields.push(format!("{}m", (secs / 60).max(1)));
            }
        }
        card.fields = fields;
        card.image_url = Some(format!("datadog-chart://{cache_key}"));
        card.image_data_url = Some(svg_data_url);
        return Some(card);
    }

    if !res.series.is_empty() {
        let spec = crate::datadog_chart::WidgetSpec {
            id: widget_id.map(str::to_owned),
            title,
            widget_type,
            display_type: res.display_type.unwrap_or_else(|| "line".into()),
            palette: res.palette,
            data_source: "metrics".into(),
            queries: Vec::new(),
            markers: res.markers,
            from_sec: eff_from,
            to_sec: eff_to,
            unit_hint: None,
        };
        let cache_key = format!("v2-widget-{}", url_hash_hex(url));
        crate::datadog_chart::attach_widget_preview(&mut card, &spec, &res.series, &cache_key);
        return Some(card);
    }

    None
}

/// Resolves the original dashboard widget title (e.g. `System Node Pod-Slot Recovery (Top 10 aks-system-* Nodes)`
/// or `Fleet pv-cleanup Health Summary (Last 1h)`) for Datadog `/s/...` share links whose
/// `widget_definition.title` is empty.
/// 0) Checks recently seen/known Datadog dashboards first (instant 1-call match for sibling widgets!).
/// 1) Searches live dashboards via `search_datadog_dashboards` + `get_datadog_dashboard` (taking up to
///    2 candidates per query + an empty-query sweep so generic cluster names don't crowd out results).
/// 2) Falls back to `search_datadog_widgets` (`source_type: custom`), requiring strict query +
///    tag/marker/alias corroboration so unrelated dashboards sharing a metric name never false-match.
fn resolve_widget_title_strict(
    sess: &mut McpSession,
    res: &crate::datadog_chart::WidgetToolResult,
    widget_type: &str,
    known_dashboards: &[String],
) -> Option<(String, Option<String>)> {
    let mut best_title: Option<String> = None;
    let mut best_dash: Option<String> = None;
    let mut best_score: usize = 0;
    let mut scanned_dash_ids: Vec<String> = Vec::new();

    let check_dashboard = |sess: &mut McpSession,
                           dash_id: &str,
                           best_title: &mut Option<String>,
                           best_dash: &mut Option<String>,
                           best_score: &mut usize| {
        if let Ok(rpc) = sess.call_tool(
            "get_datadog_dashboard",
            serde_json::json!({
                "dashboard_id": dash_id,
                "telemetry": { "intent": "Read widget title from dashboard matching shared link" }
            }),
        ) && let Some((Some(dash_json), _)) = extract_mcp_result_payload(&rpc)
            && let Some(widgets) = dash_json["widgets"].as_array()
        {
            let prev = *best_score;
            scan_dashboard_widgets_for_match(widgets, res, widget_type, best_title, best_score);
            if *best_score > prev {
                *best_dash = Some(dash_id.to_owned());
            }
        }
    };

    // 0. Check recently seen / known Datadog dashboards first (e.g. sibling widgets from the same dashboard).
    for dash_id in known_dashboards.iter().take(4) {
        if scanned_dash_ids.iter().any(|x| x == dash_id) {
            continue;
        }
        scanned_dash_ids.push(dash_id.clone());
        check_dashboard(
            sess,
            dash_id,
            &mut best_title,
            &mut best_dash,
            &mut best_score,
        );
        if best_score >= 24 {
            return best_title.map(|t| (t, best_dash));
        }
    }

    // 1. Live dashboard discovery (`search_datadog_dashboards` -> `get_datadog_dashboard`).
    // Cap candidates *per query* (2 each, up to 6 total) so a noisy cluster tag never crowds out
    // workload tags, marker terms, or the empty-query recent-dashboards sweep.
    let dash_queries = extract_dashboard_search_queries(res);
    let mut candidate_dash_ids: Vec<String> = Vec::new();
    for dq in dash_queries.into_iter().take(4) {
        let args = serde_json::json!({
            "query": dq,
            "telemetry": { "intent": "Find dashboard containing shared Datadog widget to resolve title" }
        });
        if let Ok(rpc) = sess.call_tool("search_datadog_dashboards", args) {
            let mut added_for_query = 0usize;
            for did in extract_dashboard_ids_from_rpc(&rpc) {
                if !scanned_dash_ids.iter().any(|x| x == &did)
                    && !candidate_dash_ids.iter().any(|x| x == &did)
                {
                    candidate_dash_ids.push(did);
                    added_for_query += 1;
                    if added_for_query >= 2 || candidate_dash_ids.len() >= 6 {
                        break;
                    }
                }
            }
        }
        if candidate_dash_ids.len() >= 6 {
            break;
        }
    }

    for dash_id in candidate_dash_ids.into_iter().take(6) {
        scanned_dash_ids.push(dash_id.clone());
        check_dashboard(
            sess,
            &dash_id,
            &mut best_title,
            &mut best_dash,
            &mut best_score,
        );
        if best_score >= 24 {
            return best_title.map(|t| (t, best_dash));
        }
    }

    // 2. Fallback: custom widget index (`search_datadog_widgets`) with strict corroboration.
    if let Some(schema) = sess.tool_schema("search_datadog_widgets") {
        let search_terms = extract_widget_search_terms(res);
        let props = schema["properties"].as_object();
        let has_source_type = props.is_some_and(|p| p.contains_key("source_type"));
        let has_limit = props.is_some_and(|p| p.contains_key("limit"));
        let has_telemetry = props.is_some_and(|p| p.contains_key("telemetry"));

        for query_str in search_terms.into_iter().take(3) {
            let mut args = serde_json::Map::new();
            args.insert("query".into(), Value::String(query_str));
            if has_source_type {
                args.insert("source_type".into(), Value::String("custom".into()));
            }
            if has_limit {
                args.insert("limit".into(), Value::Number(20.into()));
            }
            if has_telemetry {
                args.insert(
                    "telemetry".into(),
                    serde_json::json!({
                        "intent": "Resolve dashboard widget title for pasted Datadog share link"
                    }),
                );
            }
            let Ok(rpc) = sess.call_tool("search_datadog_widgets", Value::Object(args)) else {
                continue;
            };
            let Some((Some(json), _)) = extract_mcp_result_payload(&rpc) else {
                continue;
            };
            let Some(items) = json["data"].as_array() else {
                continue;
            };
            for item in items {
                let Some(cand_title) = item["title"]
                    .as_str()
                    .or_else(|| item["attributes"]["title"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let def = item
                    .get("widget_definition")
                    .or_else(|| item.get("definition"))
                    .or_else(|| item.pointer("/attributes/widget_definition"))
                    .or_else(|| item.pointer("/attributes/definition"))
                    .unwrap_or(item);
                let score = score_widget_definition_strict(def, res, widget_type);
                if score > best_score {
                    best_score = score;
                    best_title = Some(cand_title.to_owned());
                    best_dash = item["dashboard_id"]
                        .as_str()
                        .or_else(|| item["attributes"]["dashboard_id"].as_str())
                        .map(str::to_owned);
                }
            }
            if best_score >= 24 {
                break;
            }
        }
    }

    (best_score >= 16)
        .then_some(best_title.map(|t| (t, best_dash)))
        .flatten()
}

fn scan_dashboard_widgets_for_match(
    widgets: &[Value],
    target: &crate::datadog_chart::WidgetToolResult,
    target_type: &str,
    best_title: &mut Option<String>,
    best_score: &mut usize,
) {
    for w in widgets {
        let def = w.get("definition").unwrap_or(w);
        if let Some(title) = def["title"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let score = score_widget_definition_strict(def, target, target_type);
            if score > *best_score {
                *best_score = score;
                *best_title = Some(title.to_owned());
            }
        }
        if let Some(nested) = def["widgets"].as_array() {
            scan_dashboard_widgets_for_match(nested, target, target_type, best_title, best_score);
        }
    }
}

fn extract_dashboard_ids_from_rpc(rpc: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    let Some((json_opt, raw_opt)) = extract_mcp_result_payload(rpc) else {
        return ids;
    };
    if let Some(v) = json_opt {
        let arr = v["dashboards"]
            .as_array()
            .or_else(|| v["data"].as_array())
            .or_else(|| v.as_array());
        if let Some(items) = arr {
            for item in items {
                if let Some(id) = item["dashboard_id"]
                    .as_str()
                    .or_else(|| item["id"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    && !ids.iter().any(|x| x == id)
                {
                    ids.push(id.to_owned());
                }
            }
        }
    }
    if let Some(text) = raw_opt {
        for line in text.lines() {
            let trimmed = line.trim().trim_start_matches('-').trim();
            if let Some(rest) = trimmed.strip_prefix("dashboard_id:") {
                let id = rest.trim().trim_matches(['"', '\'']);
                if !id.is_empty() && !ids.iter().any(|x| x == id) {
                    ids.push(id.to_owned());
                }
            }
        }
    }
    ids
}

fn extract_dashboard_search_queries(res: &crate::datadog_chart::WidgetToolResult) -> Vec<String> {
    let mut out = Vec::new();
    // 1. Distinctive non-generic tag values from queries (e.g. `pv-cleanup`, `local-path-storage`, `falcon-phx-ca`).
    for q in &res.queries {
        if let Some((_, after)) = q.split_once('{')
            && let Some((scope, _)) = after.split_once('}')
        {
            for pair in scope.split(',') {
                let (k, v) = pair.split_once(':').unwrap_or(("", pair));
                let val = v.trim().trim_matches('*').trim_matches('-');
                if val.len() >= 4
                    && !val.starts_with('$')
                    && !matches!(
                        val,
                        "true" | "false" | "prod" | "staging" | "default" | "kube-system"
                    )
                    && !out.iter().any(|x| x == val)
                {
                    // Prioritize workload/cronjob/namespace/service names before cluster/node names.
                    if matches!(
                        k.trim(),
                        "kube_cronjob"
                            | "kube_deployment"
                            | "kube_namespace"
                            | "service"
                            | "kube_job"
                    ) {
                        out.insert(0, val.to_owned());
                    } else {
                        out.push(val.to_owned());
                    }
                }
            }
        }
    }
    // 2. Distinctive words from markers or formula aliases (helps when queries only mention node/cluster tags).
    for m in &res.markers {
        if let Some(lbl) = m.label.as_deref()
            && let Some(clean) = lbl.split('(').next().map(str::trim)
            && clean.len() >= 5
            && !out.iter().any(|x| x == clean)
        {
            out.push(clean.to_owned());
            break;
        }
    }
    // 3. Always include empty query as final fallback to scan the org's most recent dashboards!
    out.push(String::new());
    out
}

fn extract_widget_search_terms(res: &crate::datadog_chart::WidgetToolResult) -> Vec<String> {
    let mut terms = Vec::new();
    let mut metric_names = Vec::new();
    let mut tag_tokens = Vec::new();

    for q in &res.queries {
        let before_brace = q.split('{').next().unwrap_or(q);
        let metric = before_brace
            .rsplit(':')
            .next()
            .unwrap_or(before_brace)
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '_' && c != '-');
        if !metric.is_empty() && !metric_names.iter().any(|m| m == metric) {
            metric_names.push(metric.to_owned());
        }
        if let Some((_, after)) = q.split_once('{')
            && let Some((scope, _)) = after.split_once('}')
        {
            for pair in scope.split(',') {
                let raw_val = pair
                    .split_once(':')
                    .map(|(_, v)| v)
                    .unwrap_or(pair)
                    .trim()
                    .trim_matches('*')
                    .trim_matches('-');
                if raw_val.len() >= 4
                    && !raw_val.starts_with('$')
                    && !matches!(raw_val, "true" | "false" | "prod" | "staging" | "default")
                    && !tag_tokens.iter().any(|t| t == raw_val)
                {
                    tag_tokens.push(raw_val.to_owned());
                }
            }
        }
    }

    if let Some(tag) = tag_tokens.first() {
        terms.push(tag.clone());
    }
    if let Some(m_lbl) = res
        .markers
        .first()
        .and_then(|m| m.label.as_deref())
        .and_then(|l| l.split('(').next())
        .map(str::trim)
        .filter(|s| s.len() >= 5)
        && !terms.iter().any(|t| t == m_lbl)
    {
        terms.push(m_lbl.to_owned());
    }
    if let Some(alias) = res.formula_aliases.first().filter(|a| a.len() >= 4) {
        let clean = alias.split('(').next().unwrap_or(alias).trim();
        if !clean.is_empty() && !terms.iter().any(|t| t == clean) {
            terms.push(clean.to_owned());
        }
    }
    terms
}

/// Strictly scores how well a candidate dashboard widget's definition matches the shared widget.
/// Requires BOTH metric overlap AND corroborating structure (matching tag token, marker, or formula alias)
/// so an unrelated widget that happens to use a common Kubernetes metric can never false-match.
fn score_widget_definition_strict(
    def: &Value,
    target: &crate::datadog_chart::WidgetToolResult,
    target_type: &str,
) -> usize {
    if !def["type"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case(target_type))
    {
        return 0;
    }

    let cand_dump = def.to_string().to_ascii_lowercase();
    let mut metric_hits = 0usize;
    let mut corroboration = 0usize;

    for q in &target.queries {
        let before_brace = q.split('{').next().unwrap_or(q);
        let metric = before_brace
            .rsplit(':')
            .next()
            .unwrap_or(before_brace)
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '_' && c != '-')
            .to_ascii_lowercase();
        if !metric.is_empty() && cand_dump.contains(&metric) {
            metric_hits += 1;
        }
        if let Some((_, after)) = q.split_once('{')
            && let Some((scope, _)) = after.split_once('}')
        {
            for pair in scope.split(',') {
                let raw_val = pair
                    .split_once(':')
                    .map(|(_, v)| v)
                    .unwrap_or(pair)
                    .trim()
                    .trim_matches('*')
                    .trim_matches('-')
                    .to_ascii_lowercase();
                // Note: dashboard definitions often use `$cluster` instead of `falcon-phx-ca`,
                // so matching non-cluster tag filters like `aks-system` or `pv-cleanup` is strong evidence!
                if raw_val.len() >= 4 && !raw_val.starts_with('$') && cand_dump.contains(&raw_val) {
                    corroboration += 8;
                }
            }
        }
    }
    for alias in &target.formula_aliases {
        if cand_dump.contains(&alias.to_ascii_lowercase()) {
            corroboration += 10;
        }
    }
    for m in &target.markers {
        if let Some(lbl) = &m.label
            && cand_dump.contains(&lbl.to_ascii_lowercase())
        {
            corroboration += 12;
        }
    }

    // Must match at least one metric AND at least one corroborating tag/alias/marker!
    if metric_hits == 0 || corroboration == 0 {
        return 0;
    }
    metric_hits * 8 + corroboration
}

fn url_hash_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// Calls a single tool on Datadog's official remote MCP Server using the OS Keychain OAuth 2.1 Bearer token.
fn call_datadog_mcp_tool(
    meta: &DatadogOAuthMeta,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, DatadogErr> {
    let mut sess = McpSession::connect(meta)?;
    sess.call_tool(tool_name, arguments)
}

fn current_epoch_sec() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(1_796_970_000)
}

fn dashboard_chart_cache_key(dash_id: &str, spec: &crate::datadog_chart::WidgetSpec) -> String {
    let wid = spec.id.as_deref().unwrap_or("primary");
    format!("dash-{dash_id}-{wid}-{}-{}", spec.from_sec, spec.to_sec)
}

fn apply_focused_widget_metadata(
    card: &mut LinkPreview,
    url: &str,
    spec: &crate::datadog_chart::WidgetSpec,
) {
    if extract_url_query_param(url, "tile_focus").is_some()
        || extract_url_query_param(url, "fullscreen_widget").is_some()
    {
        let dash_title = card.title.take();
        card.title = Some(spec.title.clone());
        if let Some(dt) = dash_title
            && dt != spec.title
        {
            card.footer = Some(dt);
        }
        card.badge = Some(pretty_widget_badge(&spec.widget_type));
    }
}

fn pretty_widget_badge(wt: &str) -> String {
    match wt {
        "timeseries" => "Timeseries".into(),
        "query_value" => "Query Value".into(),
        "query_table" => "Table".into(),
        "toplist" => "Toplist".into(),
        "change" => "Change".into(),
        "distribution" => "Distribution".into(),
        "heatmap" => "Heatmap".into(),
        other if !other.is_empty() => {
            let mut c = other.chars();
            match c.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), c.as_str()),
                None => "Widget".into(),
            }
        }
        _ => "Widget".into(),
    }
}

/// Enriches a Datadog dashboard/monitor `LinkPreview` with a chart thumbnail:
/// 1) Prefers Datadog's official Graph Snapshot API (`GET /api/v1/graph/snapshot` via keys or
///    Datadog MCP `execute_code` calling `SnapshotsApi.getGraphSnapshot`), returning Datadog's native PNG.
/// 2) Seamlessly falls back to querying live timeseries via Datadog MCP `get_datadog_metric`
///    (with dynamic `tools/list` schema matching) and rendering a crisp high-DPI Datadog SVG chart.
fn enrich_datadog_widget_thumbnail(
    card: &mut LinkPreview,
    mut session: Option<&mut McpSession>,
    meta: &DatadogOAuthMeta,
    has_keys: bool,
    spec: &crate::datadog_chart::WidgetSpec,
    cache_key: &str,
) {
    let (start_sec, end_sec) = if spec.from_sec > 0 && spec.to_sec > spec.from_sec {
        (spec.from_sec, spec.to_sec)
    } else {
        let now = current_epoch_sec();
        (now - 4 * 3600, now)
    };
    let mut effective_spec = spec.clone();
    effective_spec.from_sec = start_sec;
    effective_spec.to_sec = end_sec;

    // Tier 0: Datadog MCP `widgets` toolset (`get_widget`), if available — directly returns
    // interactive widget chart data or native images for dashboards & share links.
    let mut all_series = Vec::new();
    if let Some(ref mut sess) = session
        && let Some(gw_schema) = sess.tool_schema("get_widget")
    {
        let dash_id = parse_datadog_url(&card.url).and_then(|t| match t {
            DatadogTarget::Dashboard { id, .. } => Some(id),
            _ => None,
        });
        let args = crate::datadog_chart::build_get_widget_args(
            Some(&gw_schema),
            &card.url,
            dash_id.as_deref(),
            effective_spec.id.as_deref(),
            start_sec,
            end_sec,
        );
        if let Ok(rpc) = sess.call_tool("get_widget", args)
            && let Some(res) = crate::datadog_chart::parse_widget_tool_result(&rpc)
        {
            if let Some(img_data) = res.image_data_url {
                card.image_url = Some(format!("datadog-chart://{cache_key}"));
                card.image_data_url = Some(img_data);
                return;
            }
            if let Some(img_url) = res.image_url
                && is_trusted_datadog_https_url(&img_url)
                && let Ok(data_url) = crate::link_preview::fetch_thumbnail_data_url(&img_url)
            {
                card.image_url = Some(img_url);
                card.image_data_url = Some(data_url);
                return;
            }
            if let Some(table) = &res.table {
                let eff_from = if res.from_sec > 0 {
                    res.from_sec
                } else {
                    start_sec
                };
                let eff_to = if res.to_sec > 0 { res.to_sec } else { end_sec };
                let svg_data_url = crate::datadog_chart::render_table_svg_data_url(
                    &effective_spec.title,
                    table,
                    eff_from,
                    eff_to,
                );
                card.text = None;
                card.badge = Some("Table".into());
                card.fields = vec![
                    format!("{} rows", table.rows.len()),
                    format!("{} columns", table.columns.len()),
                ];
                card.image_url = Some(format!("datadog-chart://{cache_key}"));
                card.image_data_url = Some(svg_data_url);
                return;
            }
            if !res.series.is_empty() {
                if effective_spec.markers.is_empty() && !res.markers.is_empty() {
                    effective_spec.markers = res.markers;
                }
                if let Some(dt) = res.display_type {
                    effective_spec.display_type = dt;
                }
                if effective_spec.palette.is_none() && res.palette.is_some() {
                    effective_spec.palette = res.palette;
                }
                if res.from_sec > 0 && res.to_sec > res.from_sec {
                    effective_spec.from_sec = res.from_sec;
                    effective_spec.to_sec = res.to_sec;
                }
                all_series.extend(res.series);
            }
        }
    }

    // Tier 1: Official Datadog Graph Snapshot API (native Datadog server-rendered PNG),
    // plus optional inline metric timeseries returned by `execute_code` if snapshots are restricted.
    if all_series.is_empty()
        && let Some(first_q) = effective_spec.queries.first()
    {
        let mut snap_url: Option<String> = None;

        // 1a. Direct `/api/v1/graph/snapshot` when API+App keys are configured.
        if has_keys {
            snap_url = fetch_graph_snapshot_via_keys(
                &meta.site,
                first_q,
                start_sec,
                end_sec,
                &effective_spec.title,
            );
        }

        // 1b. Datadog MCP `execute_code`: tries `getGraphSnapshot` first, and if unavailable
        // queries `dd.metrics.queryMetrics` in the same round-trip using the user's OAuth identity!
        if snap_url.is_none()
            && let Some(ref mut sess) = session
            && sess.has_tool("execute_code")
        {
            let (s_url, code_series) = fetch_graph_snapshot_or_series_via_mcp_code(
                sess,
                first_q,
                start_sec,
                end_sec,
                &effective_spec.title,
            );
            snap_url = s_url;
            all_series.extend(code_series);
        }

        if let Some(url_str) = snap_url
            && is_trusted_datadog_https_url(&url_str)
            && let Ok(png_data_url) = crate::link_preview::fetch_thumbnail_data_url(&url_str)
        {
            card.image_url = Some(url_str);
            card.image_data_url = Some(png_data_url);
            return;
        }
    }

    // Tier 2: Live Datadog MCP `get_datadog_metric` timeseries + high-DPI Datadog SVG chart thumbnail.
    if all_series.is_empty()
        && let Some(ref mut sess) = session
        && effective_spec.data_source == "metrics"
        && !effective_spec.queries.is_empty()
    {
        let schema = sess.tool_schema("get_datadog_metric");
        for q in effective_spec.queries.iter().take(2) {
            let args = crate::datadog_chart::build_metric_tool_args(
                schema.as_ref(),
                q,
                start_sec,
                end_sec,
            );
            if let Ok(rpc) = sess.call_tool("get_datadog_metric", args) {
                all_series.extend(crate::datadog_chart::parse_metric_series(&rpc));
            }
        }
    }

    crate::datadog_chart::attach_widget_preview(card, &effective_spec, &all_series, cache_key);
}

fn fetch_graph_snapshot_via_keys(
    site: &str,
    metric_query: &str,
    start_sec: i64,
    end_sec: i64,
    title: &str,
) -> Option<String> {
    let url = format!(
        "https://api.{site}/api/v1/graph/snapshot?metric_query={}&start={start_sec}&end={end_sec}&title={}&width=600&height=240",
        crate::slack_api::url_encode(metric_query),
        crate::slack_api::url_encode(title),
    );
    let json = datadog_api_get_with_keys(&url).ok()?;
    json["snapshot_url"]
        .as_str()
        .filter(|u| is_trusted_datadog_https_url(u))
        .map(str::to_owned)
}

fn fetch_graph_snapshot_or_series_via_mcp_code(
    sess: &mut McpSession,
    metric_query: &str,
    start_sec: i64,
    end_sec: i64,
    title: &str,
) -> (Option<String>, Vec<crate::datadog_chart::ChartSeries>) {
    let Ok(q_json) = serde_json::to_string(metric_query) else {
        return (None, Vec::new());
    };
    let Ok(t_json) = serde_json::to_string(title) else {
        return (None, Vec::new());
    };
    let code = format!(
        "const out = {{ snapshot_url: null, series: [] }};\n\
         try {{\n\
           const snapApi = dd.snapshots || dd.v1?.snapshots;\n\
           if (snapApi && typeof snapApi.getGraphSnapshot === 'function') {{\n\
             const r = await snapApi.getGraphSnapshot({{ metricQuery: {q_json}, start: {start_sec}, end: {end_sec}, title: {t_json}, width: 600, height: 240 }});\n\
             out.snapshot_url = r?.snapshotUrl || r?.snapshot_url || null;\n\
           }}\n\
         }} catch (_e) {{}}\n\
         if (!out.snapshot_url) {{\n\
           try {{\n\
             const mApi = dd.metrics || dd.v1?.metrics;\n\
             if (mApi && typeof mApi.queryMetrics === 'function') {{\n\
               const m = await mApi.queryMetrics({{ from: {start_sec}, to: {end_sec}, query: {q_json} }});\n\
               out.series = (m?.series || []).slice(0, 10).map(s => ({{ scope: s.scope || s.displayName || s.metric || 'Metric', pointlist: s.pointlist || [] }}));\n\
             }}\n\
           }} catch (_e) {{}}\n\
         }}\n\
         return out;"
    );
    let schema = sess.tool_schema("execute_code");
    let code_key = schema
        .as_ref()
        .and_then(|s| s["properties"].as_object())
        .and_then(|props| {
            props
                .keys()
                .find(|k| matches!(k.as_str(), "code" | "script" | "source"))
                .cloned()
        })
        .unwrap_or_else(|| "code".into());
    let mut args = serde_json::Map::new();
    args.insert(code_key, Value::String(code));
    let Ok(rpc) = sess.call_tool("execute_code", Value::Object(args)) else {
        return (None, Vec::new());
    };
    let Some((Some(v), _)) = extract_mcp_result_payload(&rpc) else {
        return (None, Vec::new());
    };
    let snap = v["snapshot_url"]
        .as_str()
        .or_else(|| v["snapshotUrl"].as_str())
        .or_else(|| v["result"]["snapshot_url"].as_str())
        .filter(|u| is_trusted_datadog_https_url(u))
        .map(str::to_owned);
    let series = crate::datadog_chart::parse_series_from_json(&v);
    (snap, series)
}

/// Parses an MCP Streamable HTTP response (either direct JSON-RPC or SSE `data: {...}` frames).
pub fn parse_mcp_jsonrpc_body(body: &[u8]) -> Option<Value> {
    if let Ok(v) = serde_json::from_slice::<Value>(body) {
        return Some(v);
    }
    let text = std::str::from_utf8(body).ok()?;
    let mut last_json = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(data) = trimmed.strip_prefix("data:")
            && let Ok(v) = serde_json::from_str::<Value>(data.trim())
        {
            if v.get("result").is_some() || v.get("error").is_some() {
                return Some(v);
            }
            last_json = Some(v);
        }
    }
    last_json
}

fn extract_mcp_result_payload(rpc: &Value) -> Option<(Option<Value>, Option<String>)> {
    let result = rpc.get("result")?;
    if result["isError"].as_bool() == Some(true) {
        return None;
    }
    if let Some(sc) = result.get("structuredContent")
        && !sc.is_null()
    {
        return Some((Some(sc.clone()), None));
    }
    let text = result["content"]
        .as_array()?
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        return None;
    }
    let parsed = serde_json::from_str::<Value>(text.trim()).ok();
    Some((parsed, Some(text)))
}

pub fn parse_datadog_mcp_monitor(url: &str, id: &str, rpc: &Value) -> Option<LinkPreview> {
    parse_datadog_mcp_monitor_with_raw(url, id, rpc).map(|(card, _)| card)
}

fn parse_datadog_mcp_monitor_with_raw(
    url: &str,
    id: &str,
    rpc: &Value,
) -> Option<(LinkPreview, Option<Value>)> {
    let (json, raw_text) = extract_mcp_result_payload(rpc)?;
    if let Some(v) = json {
        let target_obj = v
            .as_array()
            .and_then(|arr| arr.first())
            .or_else(|| v["monitors"].as_array().and_then(|arr| arr.first()))
            .or_else(|| v["data"].as_array().and_then(|arr| arr.first()))
            .unwrap_or(&v);
        if let Some(card) = parse_datadog_monitor(url, id, target_obj) {
            return Some((card, Some(target_obj.clone())));
        }
    }
    let text = raw_text?;
    let first_line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?
        .trim_start_matches('#')
        .trim()
        .to_owned();
    Some((
        LinkPreview {
            url: url.to_owned(),
            title: Some(first_line),
            text: clean_excerpt(Some(&text), 180),
            site_name: Some("Datadog".into()),
            badge: Some("Monitor".into()),
            color: Some("#632ca6".into()),
            footer: Some(format!("Monitor #{id}")),
            ..LinkPreview::default()
        },
        None,
    ))
}

pub fn parse_datadog_mcp_dashboard(url: &str, id: &str, rpc: &Value) -> Option<LinkPreview> {
    parse_datadog_mcp_dashboard_with_raw(url, id, rpc).map(|(card, _)| card)
}

fn parse_datadog_mcp_dashboard_with_raw(
    url: &str,
    id: &str,
    rpc: &Value,
) -> Option<(LinkPreview, Option<Value>)> {
    let (json, raw_text) = extract_mcp_result_payload(rpc)?;
    if let Some(v) = json
        && let Some(card) = parse_datadog_dashboard(url, id, &v)
    {
        return Some((card, Some(v)));
    }
    let text = raw_text?;
    let first_line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?
        .trim_start_matches('#')
        .trim()
        .to_owned();
    Some((
        LinkPreview {
            url: url.to_owned(),
            title: Some(first_line),
            text: clean_excerpt(Some(&text), 180),
            site_name: Some("Datadog".into()),
            badge: Some("Dashboard".into()),
            color: Some("#632ca6".into()),
            footer: Some(format!("Dashboard {id}")),
            ..LinkPreview::default()
        },
        None,
    ))
}

fn parse_datadog_mcp_generic(url: &str, kind: &str, id: &str, rpc: &Value) -> Option<LinkPreview> {
    let (json, raw_text) = extract_mcp_result_payload(rpc)?;
    if let Some(v) = json {
        let attrs = v
            .get("data")
            .and_then(|d| d.get("attributes"))
            .unwrap_or(&v);
        let title = attrs["name"]
            .as_str()
            .or_else(|| attrs["title"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(t) = title {
            let badge = attrs["state"]
                .as_str()
                .or_else(|| attrs["severity"].as_str())
                .or_else(|| attrs["status"].as_str())
                .unwrap_or(kind)
                .to_owned();
            return Some(LinkPreview {
                url: url.to_owned(),
                title: Some(t),
                text: clean_excerpt(
                    attrs["summary"]
                        .as_str()
                        .or_else(|| attrs["description"].as_str()),
                    180,
                ),
                site_name: Some("Datadog".into()),
                author_name: attrs["author"]["handle"]
                    .as_str()
                    .or_else(|| attrs["author_handle"].as_str())
                    .map(str::to_owned),
                badge: Some(badge),
                color: Some("#632ca6".into()),
                footer: Some(format!("{kind} {id}")),
                ..LinkPreview::default()
            });
        }
    }
    let text = raw_text?;
    let first_line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?
        .trim_start_matches('#')
        .trim()
        .to_owned();
    Some(LinkPreview {
        url: url.to_owned(),
        title: Some(first_line),
        text: clean_excerpt(Some(&text), 180),
        site_name: Some("Datadog".into()),
        badge: Some(kind.to_owned()),
        color: Some("#632ca6".into()),
        footer: Some(format!("{kind} {id}")),
        ..LinkPreview::default()
    })
}

fn datadog_auth_card(url: &str, host: &str, label: &str, already_connected: bool) -> LinkPreview {
    let prompt = if already_connected {
        format!("Datadog session expired — sign in again in your browser to preview {label}")
    } else {
        format!(
            "Sign in to Datadog in your browser to preview {label} on {host} (OAuth 2.1 — no API keys needed)"
        )
    };
    LinkPreview {
        url: url.to_owned(),
        site_name: Some("Datadog".into()),
        title: Some(label.to_owned()),
        color: Some("#632ca6".into()),
        auth_provider: Some("datadog".into()),
        auth_prompt: Some(prompt),
        ..LinkPreview::default()
    }
}

pub fn parse_datadog_monitor(url: &str, id: &str, v: &Value) -> Option<LinkPreview> {
    let name = v["name"].as_str()?.trim();
    let state = v["overall_state"]
        .as_str()
        .or_else(|| v["status"].as_str())
        .unwrap_or("Unknown");
    let color = match state {
        "Alert" => "#e01e5a",
        "Warn" => "#ecb22e",
        "OK" => "#2eb67d",
        _ => "#632ca6",
    };
    let mut fields = Vec::new();
    if let Some(mtype) = v["type"].as_str() {
        fields.push(mtype.to_owned());
    }
    if let Some(tags) = v["tags"].as_array() {
        for t in tags.iter().take(3) {
            if let Some(s) = t.as_str() {
                fields.push(s.to_owned());
            }
        }
    }
    Some(LinkPreview {
        url: url.to_owned(),
        title: Some(name.to_owned()),
        text: clean_excerpt(v["message"].as_str(), 180),
        site_name: Some("Datadog".into()),
        badge: Some(state.to_owned()),
        fields,
        color: Some(color.into()),
        footer: Some(format!("Monitor #{id}")),
        ..LinkPreview::default()
    })
}

pub fn parse_datadog_dashboard(url: &str, id: &str, v: &Value) -> Option<LinkPreview> {
    let title = v["title"].as_str()?.trim();
    let mut fields = Vec::new();
    if let Some(layout) = v["layout_type"].as_str() {
        fields.push(layout.to_owned());
    }
    if let Some(widgets) = v["widgets"].as_array() {
        fields.push(format!("{} widgets", widgets.len()));
    }
    Some(LinkPreview {
        url: url.to_owned(),
        title: Some(title.to_owned()),
        text: clean_excerpt(v["description"].as_str(), 180),
        site_name: Some("Datadog".into()),
        author_name: v["author_handle"].as_str().map(str::to_owned),
        badge: Some("Dashboard".into()),
        fields,
        color: Some("#632ca6".into()),
        footer: Some(format!("Dashboard {id}")),
        ..LinkPreview::default()
    })
}

/// Starts RFC 8628 GitHub OAuth Device Flow (`POST https://github.com/login/device/code`).
pub fn begin_github_device_flow(client_id: &str) -> Result<DeviceFlowStart, String> {
    let cid = if client_id.trim().is_empty() {
        DEFAULT_GITHUB_DEVICE_CLIENT_ID
    } else {
        client_id.trim()
    };
    let body = format!(
        "client_id={}&scope=repo+read:org",
        crate::slack_api::url_encode(cid)
    );
    let resp = host::fetch(&HttpRequest {
        method: "POST".into(),
        url: "https://github.com/login/device/code".into(),
        headers: vec![
            ("Accept".into(), "application/json".into()),
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
            ("User-Agent".into(), "OpenIDEASlack/0.1".into()),
        ],
        body: Some(body.into_bytes()),
        timeout_ms: Some(10_000),
    })
    .map_err(|e| format!("GitHub Device Flow request failed: {e:?}"))?;

    if resp.status >= 400 {
        return Err(format!("GitHub Device Flow HTTP {}", resp.status));
    }
    let json: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Invalid GitHub Device Flow JSON: {e}"))?;
    if let Some(err) = json["error"].as_str() {
        let desc = json["error_description"].as_str().unwrap_or(err);
        return Err(desc.to_owned());
    }
    let device_code = json["device_code"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Missing device_code from GitHub")?
        .to_owned();
    let user_code = json["user_code"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Missing user_code from GitHub")?
        .to_owned();
    let verification_uri = json["verification_uri"]
        .as_str()
        .filter(|s| s.starts_with("https://"))
        .unwrap_or("https://github.com/login/device")
        .to_owned();
    let interval_sec = json["interval"].as_u64().unwrap_or(5).clamp(5, 30) as u32;
    let expires_in_sec = json["expires_in"].as_u64().unwrap_or(900).clamp(60, 1800) as u32;

    Ok(DeviceFlowStart {
        device_code,
        user_code,
        verification_uri,
        interval_sec,
        expires_in_sec,
    })
}

/// Polls GitHub OAuth Device Flow (`POST https://github.com/login/oauth/access_token`).
pub fn poll_github_device_token(
    client_id: &str,
    device_code: &str,
    current_interval_sec: u32,
) -> Result<DevicePollOutcome, String> {
    let cid = if client_id.trim().is_empty() {
        DEFAULT_GITHUB_DEVICE_CLIENT_ID
    } else {
        client_id.trim()
    };
    let body = format!(
        "client_id={}&device_code={}&grant_type=urn:ietf:params:oauth:grant-type:device_code",
        crate::slack_api::url_encode(cid),
        crate::slack_api::url_encode(device_code),
    );
    let resp = host::fetch(&HttpRequest {
        method: "POST".into(),
        url: "https://github.com/login/oauth/access_token".into(),
        headers: vec![
            ("Accept".into(), "application/json".into()),
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
            ("User-Agent".into(), "OpenIDEASlack/0.1".into()),
        ],
        body: Some(body.into_bytes()),
        timeout_ms: Some(10_000),
    })
    .map_err(|e| format!("GitHub token poll failed: {e:?}"))?;

    if resp.status >= 400 {
        return Err(format!("GitHub token poll HTTP {}", resp.status));
    }
    let json: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Invalid GitHub token JSON: {e}"))?;

    if let Some(tok) = json["access_token"].as_str().filter(|s| !s.is_empty()) {
        return Ok(DevicePollOutcome::Authorized {
            access_token: tok.to_owned(),
        });
    }
    match json["error"].as_str().unwrap_or("unknown") {
        "authorization_pending" => Ok(DevicePollOutcome::Pending),
        "slow_down" => {
            let next = json["interval"]
                .as_u64()
                .map(|n| n as u32)
                .unwrap_or_else(|| current_interval_sec.saturating_add(5))
                .clamp(5, 60);
            Ok(DevicePollOutcome::SlowDown {
                new_interval_sec: next,
            })
        }
        "expired_token" => Ok(DevicePollOutcome::Expired),
        "access_denied" => Ok(DevicePollOutcome::Denied(
            "GitHub authorization was cancelled in the browser.".into(),
        )),
        other => {
            let desc = json["error_description"].as_str().unwrap_or(other);
            Ok(DevicePollOutcome::Denied(desc.to_owned()))
        }
    }
}

fn clean_excerpt(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    // Collapse consecutive whitespace, skip boilerplate section headings (`## Summary`,
    // `### Description`, etc.), and strip markdown heading prefixes / HTML comments / images.
    let collapsed: String = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("<!--") && !l.starts_with("!["))
        .filter_map(|l| {
            let trimmed_heading = l.trim_start_matches('#').trim();
            if l.starts_with('#')
                && matches!(
                    trimmed_heading.to_ascii_lowercase().trim_end_matches(':'),
                    "summary"
                        | "description"
                        | "overview"
                        | "context"
                        | "background"
                        | "changes"
                        | "what"
                        | "why"
                )
            {
                return None;
            }
            let cleaned = trimmed_heading
                .trim_start_matches("- ")
                .trim_start_matches("* ")
                .trim();
            (!cleaned.is_empty()).then_some(cleaned)
        })
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut chars = collapsed.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        Some(format!("{}…", truncated.trim_end()))
    } else {
        Some(truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_pr_issue_commit_and_repo_urls() {
        assert_eq!(
            parse_github_url("https://github.com/infinity-microsoft/mango/pull/57331/files?w=1"),
            Some(GitHubTarget::PullRequest {
                owner: "infinity-microsoft".into(),
                repo: "mango".into(),
                number: 57331,
            })
        );
        assert_eq!(
            parse_github_url("https://github.com/l0ng-ai/openidea/issues/9450#issuecomment-1"),
            Some(GitHubTarget::Issue {
                owner: "l0ng-ai".into(),
                repo: "openidea".into(),
                number: 9450,
            })
        );
        assert_eq!(
            parse_github_url("https://github.com/dengliu/openidea-slack/commit/ca688d3abc"),
            Some(GitHubTarget::Commit {
                owner: "dengliu".into(),
                repo: "openidea-slack".into(),
                sha: "ca688d3abc".into(),
            })
        );
        assert_eq!(
            parse_github_url("https://github.com/dengliu/openidea-slack"),
            Some(GitHubTarget::Repo {
                owner: "dengliu".into(),
                repo: "openidea-slack".into(),
            })
        );
        assert_eq!(
            parse_github_url("http://github.com/infinity-microsoft/mango/pull/57331"),
            Some(GitHubTarget::PullRequest {
                owner: "infinity-microsoft".into(),
                repo: "mango".into(),
                number: 57331,
            })
        );
        assert_eq!(
            parse_github_url("github.com/infinity-microsoft/mango/pull/57331"),
            Some(GitHubTarget::PullRequest {
                owner: "infinity-microsoft".into(),
                repo: "mango".into(),
                number: 57331,
            })
        );
        assert_eq!(parse_github_url("https://github.com/login/device"), None);
    }

    #[test]
    fn parses_datadog_urls_and_csp_site() {
        assert_eq!(
            parse_datadog_url("https://msi.datadoghq.com/monitors/29684901?group=service"),
            Some(DatadogTarget::Monitor {
                host: "msi.datadoghq.com".into(),
                id: "29684901".into(),
            })
        );
        assert_eq!(
            parse_datadog_url("https://msi.datadoghq.com/dashboard/abc-def-123/overview"),
            Some(DatadogTarget::Dashboard {
                host: "msi.datadoghq.com".into(),
                id: "abc-def-123".into(),
            })
        );
        assert_eq!(
            parse_datadog_url("https://msi.datadoghq.com/s/bfce9af8/2h7-85e-asn"),
            Some(DatadogTarget::ShortLink {
                host: "msi.datadoghq.com".into(),
                path: "/s/bfce9af8/2h7-85e-asn".into(),
            })
        );
        assert_eq!(
            parse_datadog_url("msi.datadoghq.com/logs?query=service%3Amango"),
            Some(DatadogTarget::Resource {
                host: "msi.datadoghq.com".into(),
                section: "Logs Explorer".into(),
            })
        );
        assert_eq!(
            extract_dd_site_from_csp(
                "report-uri https://logs.datadoghq.com/?ddtags=site%3Aus3.datadoghq.com"
            ),
            Some("us3.datadoghq.com".into())
        );
    }

    #[test]
    fn formats_github_pr_and_datadog_monitor_cards() {
        let pr_json = serde_json::json!({
            "number": 57331,
            "title": "fix(local-path-provisioner): bound runtime",
            "state": "open",
            "draft": false,
            "merged": false,
            "additions": 12,
            "deletions": 0,
            "changed_files": 2,
            "body": "Ensures cleanup CronJob uses Replace policy.",
            "user": { "login": "dengliu", "avatar_url": "https://avatars.githubusercontent.com/u/1" },
            "head": { "ref": "fix/pv-cleanup" },
            "base": { "ref": "main" }
        });
        let target = GitHubTarget::PullRequest {
            owner: "infinity-microsoft".into(),
            repo: "mango".into(),
            number: 57331,
        };
        let card = parse_github_api_response(
            "https://github.com/infinity-microsoft/mango/pull/57331",
            &target,
            &pr_json,
        )
        .unwrap();
        assert_eq!(
            card.title.as_deref(),
            Some("#57331 fix(local-path-provisioner): bound runtime")
        );
        assert_eq!(card.badge.as_deref(), Some("Open"));
        assert_eq!(card.author_name.as_deref(), Some("@dengliu"));
        assert_eq!(
            card.fields,
            vec!["+12 -0", "2 files", "fix/pv-cleanup -> main"]
        );
        assert_eq!(
            card.thumb_url.as_deref(),
            Some("https://avatars.githubusercontent.com/u/1?s=96")
        );

        let mon_json = serde_json::json!({
            "name": "[Cost] Log ingestion surge",
            "overall_state": "Alert",
            "type": "metric alert",
            "message": "Log volume exceeded 5x baseline.",
            "tags": ["service:souschef-falcon", "env:prod"]
        });
        let mon = parse_datadog_monitor(
            "https://msi.datadoghq.com/monitors/29684901",
            "29684901",
            &mon_json,
        )
        .unwrap();
        assert_eq!(mon.badge.as_deref(), Some("Alert"));
        assert_eq!(mon.color.as_deref(), Some("#e01e5a"));
        assert!(mon.fields.contains(&"service:souschef-falcon".to_owned()));
    }

    #[test]
    fn strict_widget_scoring_matches_real_dashboard_widgets_and_rejects_unrelated_ones() {
        let pod_target = crate::datadog_chart::WidgetToolResult {
            title: None,
            has_explicit_title: false,
            description: None,
            widget_type: Some("timeseries".into()),
            display_type: Some("line".into()),
            palette: Some("dog_classic".into()),
            queries: vec![
                "sum:kubernetes_state.pod.count{kube_node:aks-system-*,kube_cluster_name:falcon-phx-ca} by {kube_node}".into(),
            ],
            formula_aliases: Vec::new(),
            image_data_url: None,
            image_url: None,
            series: Vec::new(),
            table: None,
            markers: vec![
                crate::datadog_chart::ChartMarker {
                    value: 250.0,
                    label: Some("Allocatable pod cap (250)".into()),
                    color: "#e01e5a".into(),
                },
                crate::datadog_chart::ChartMarker {
                    value: 200.0,
                    label: Some("80% saturation (200)".into()),
                    color: "#d97706".into(),
                },
            ],
            from_sec: 1794378947,
            to_sec: 1796970947,
        };

        let real_def = serde_json::json!({
            "type": "timeseries",
            "title": "System Node Pod-Slot Recovery (Top 10 aks-system-* Nodes)",
            "markers": [
                { "label": "Allocatable pod cap (250)", "value": "y = 250" },
                { "label": "80% saturation (200)", "value": "y = 200" }
            ],
            "requests": [{
                "queries": [{
                    "query": "sum:kubernetes_state.pod.count{kube_node:aks-system-*,$cluster} by {kube_node}"
                }]
            }]
        });
        let unrelated_def = serde_json::json!({
            "type": "timeseries",
            "title": "Workspaces per Node",
            "requests": [{
                "queries": [{
                    "query": "sum:kubernetes_state.pod.count{env:prod} by {host}"
                }]
            }]
        });
        assert!(score_widget_definition_strict(&real_def, &pod_target, "timeseries") >= 24);
        assert_eq!(
            score_widget_definition_strict(&unrelated_def, &pod_target, "timeseries"),
            0
        );

        let queries = extract_dashboard_search_queries(&pod_target);
        assert!(queries.iter().any(|q| q == "aks-system"));
        assert!(queries.iter().any(|q| q == "Allocatable pod cap"));
        assert!(queries.last().is_some_and(String::is_empty));
        assert_eq!(
            extract_dashboard_id_from_url(
                "https://msi.datadoghq.com/dashboard/vdq-ztf-xnj?live=false"
            ),
            Some("vdq-ztf-xnj".into())
        );
    }
}
