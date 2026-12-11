//! Just-in-time private link preview providers using OS Keychain secrets:
//! - **GitHub** (`github.com` → `api.github.com`): works unauthenticated for public repos,
//!   shows an inline `[Connect GitHub]` card for private repos, and authorizes in the user's
//!   default browser via RFC 8628 GitHub OAuth Device Flow, storing the token strictly in
//!   OpenIDEA's OS Keychain (`github_token`, injected only on egress to `api.github.com`).
//! - **Datadog** (`*.datadoghq.com` → `api.<site>`): previews live monitors & dashboards
//!   when `datadog_api_key` + `datadog_app_key` are connected in OS Keychain.
use crate::model::LinkPreview;
use openidea_plugin::{HttpRequest, host};
use serde_json::Value;

pub const SECRET_GITHUB_TOKEN: &str = "github_token";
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
    ShortLink { host: String, path: String },
    Resource { host: String, section: String },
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
    if !segs.is_empty() && segs[0] == "s" {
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

/// Attempts to fetch a specialized rich preview for GitHub or Datadog links.
/// Returns `ProviderFetchResult::NotMatched` for all other URLs.
pub fn fetch_provider_preview(url: &str, datadog_site: &str) -> ProviderFetchResult {
    if let Some(target) = parse_github_url(url) {
        return ProviderFetchResult::Preview(Box::new(fetch_github_preview(url, &target)));
    }
    if let Some(target) = parse_datadog_url(url) {
        return ProviderFetchResult::Preview(Box::new(fetch_datadog_preview(
            url,
            &target,
            datadog_site,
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

fn fetch_datadog_preview(url: &str, target: &DatadogTarget, configured_site: &str) -> LinkPreview {
    let has_keys =
        host::secret_is_set(SECRET_DATADOG_API_KEY) && host::secret_is_set(SECRET_DATADOG_APP_KEY);
    match target {
        DatadogTarget::ShortLink { host, path } => {
            if !has_keys {
                return datadog_auth_card(url, host, &format!("Share Link ({host})"), false);
            }
            // Best-effort probe of the /s/ share link with Datadog API keys in case it redirects
            // to a /monitors/ or /dashboard/ URL we can fetch live via API.
            if is_datadog_host(host)
                && let Ok(resp) = host::fetch(&HttpRequest {
                    method: "GET".into(),
                    url: format!("https://{host}{path}"),
                    headers: vec![
                        (
                            "DD-API-KEY".into(),
                            format!("{{{{secret:{SECRET_DATADOG_API_KEY}}}}}"),
                        ),
                        (
                            "DD-APPLICATION-KEY".into(),
                            format!("{{{{secret:{SECRET_DATADOG_APP_KEY}}}}}"),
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
                    let mut card = fetch_datadog_preview(loc, &resolved, configured_site);
                    card.url = url.to_owned();
                    return card;
                }
                if resp.status < 300 {
                    let body = String::from_utf8_lossy(&resp.body);
                    if let Some(mut og) = crate::link_preview::parse_opengraph_html(url, &body) {
                        og.site_name.get_or_insert_with(|| "Datadog".into());
                        og.color.get_or_insert_with(|| "#632ca6".into());
                        return og;
                    }
                }
            }
            LinkPreview {
                url: url.to_owned(),
                site_name: Some("Datadog".into()),
                title: Some(format!("Datadog Share Link ({host})")),
                text: Some(
                    "Datadog /s/ shortlinks require browser SSO to resolve; paste a /monitors/ or /dashboard/ URL for live API previews.".into(),
                ),
                badge: Some("Datadog".into()),
                color: Some("#632ca6".into()),
                footer: Some(host.clone()),
                ..LinkPreview::default()
            }
        }
        DatadogTarget::Resource { host, section } => {
            if !has_keys {
                return datadog_auth_card(url, host, &format!("{section} ({host})"), false);
            }
            LinkPreview {
                url: url.to_owned(),
                site_name: Some("Datadog".into()),
                title: Some(format!("Datadog {section}")),
                badge: Some(section.clone()),
                color: Some("#632ca6".into()),
                footer: Some(host.clone()),
                ..LinkPreview::default()
            }
        }
        DatadogTarget::Monitor { host, id } => {
            if !has_keys {
                return datadog_auth_card(url, host, &format!("Monitor #{id}"), false);
            }
            let site = resolve_datadog_site(host, configured_site);
            let api_url = format!("https://api.{site}/api/v1/monitor/{id}");
            match datadog_api_get(&api_url) {
                Ok(json) => parse_datadog_monitor(url, id, &json).unwrap_or_else(|| {
                    datadog_auth_card(url, host, &format!("Monitor #{id}"), true)
                }),
                Err(DatadogErr::Auth) => {
                    datadog_auth_card(url, host, &format!("Monitor #{id}"), true)
                }
                Err(DatadogErr::Denied) => LinkPreview {
                    url: url.to_owned(),
                    site_name: Some("Datadog".into()),
                    title: Some(format!("Monitor #{id}")),
                    color: Some("#632ca6".into()),
                    needs_permission: true,
                    ..LinkPreview::default()
                },
            }
        }
        DatadogTarget::Dashboard { host, id } => {
            if !has_keys {
                return datadog_auth_card(url, host, &format!("Dashboard {id}"), false);
            }
            let site = resolve_datadog_site(host, configured_site);
            let api_url = format!("https://api.{site}/api/v1/dashboard/{id}");
            match datadog_api_get(&api_url) {
                Ok(json) => parse_datadog_dashboard(url, id, &json).unwrap_or_else(|| {
                    datadog_auth_card(url, host, &format!("Dashboard {id}"), true)
                }),
                Err(DatadogErr::Auth) => {
                    datadog_auth_card(url, host, &format!("Dashboard {id}"), true)
                }
                Err(DatadogErr::Denied) => LinkPreview {
                    url: url.to_owned(),
                    site_name: Some("Datadog".into()),
                    title: Some(format!("Dashboard {id}")),
                    color: Some("#632ca6".into()),
                    needs_permission: true,
                    ..LinkPreview::default()
                },
            }
        }
    }
}

/// Validates saved Datadog API keys against `https://api.<site>/api/v1/validate`.
pub fn validate_datadog_keys(host_name: &str, configured_site: &str) -> Result<String, String> {
    let site = resolve_datadog_site(host_name, configured_site);
    let api_url = format!("https://api.{site}/api/v1/validate");
    match host::fetch(&HttpRequest {
        method: "GET".into(),
        url: api_url,
        headers: vec![
            (
                "DD-API-KEY".into(),
                format!("{{{{secret:{SECRET_DATADOG_API_KEY}}}}}"),
            ),
            (
                "DD-APPLICATION-KEY".into(),
                format!("{{{{secret:{SECRET_DATADOG_APP_KEY}}}}}"),
            ),
            ("Accept".into(), "application/json".into()),
        ],
        body: None,
        timeout_ms: Some(8_000),
    }) {
        Ok(resp) if resp.status < 300 => Ok(site),
        Ok(resp) if matches!(resp.status, 401 | 403) => Err(format!(
            "Datadog rejected the keys for {site} (HTTP {}). Check your API/App keys or set `datadogSite` in settings.",
            resp.status
        )),
        Ok(resp) => Err(format!(
            "Datadog validation failed (HTTP {}) for {site}.",
            resp.status
        )),
        Err(openidea_plugin::Error::Denied(_)) => Err(format!(
            "Network permission for api.{site} was declined — allow it to validate Datadog previews."
        )),
        Err(err) => Err(format!("Could not reach api.{site}: {err:?}")),
    }
}

enum DatadogErr {
    Auth,
    Denied,
}

fn datadog_api_get(api_url: &str) -> Result<Value, DatadogErr> {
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
            serde_json::from_slice::<Value>(&resp.body).map_err(|_| DatadogErr::Auth)
        }
        Err(openidea_plugin::Error::Denied(_)) => Err(DatadogErr::Denied),
        _ => Err(DatadogErr::Auth),
    }
}

fn datadog_auth_card(url: &str, host: &str, label: &str, already_connected: bool) -> LinkPreview {
    let prompt = if already_connected {
        format!("Reconnect Datadog API keys (or verify datadogSite setting) to preview {label}")
    } else {
        format!("Connect Datadog API keys to preview {label} on {host}")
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
    let state = v["overall_state"].as_str().unwrap_or("Unknown");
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
    // Collapse consecutive whitespace and strip leading HTML comments / markdown image tags.
    let collapsed: String = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("<!--") && !l.starts_with("!["))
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
}
