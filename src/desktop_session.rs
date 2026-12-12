//! Read-only Slack Desktop local session discovery (`xoxc-` tokens from Chromium LevelDB).
//!
//! Reads `~/Library/Application Support/Slack/Local Storage/leveldb` (macOS) or
//! `~/.config/Slack/Local Storage/leveldb` (Linux) via the optional `fs.read:` capability.
//! Decodes LevelDB `.ldb` SSTables (48-byte footer + index block + Snappy-compressed data
//! blocks) and `.log` WAL segments in pure Rust to extract `localConfig_v2` team entries
//! (`id`, `enterprise_id`, `url`, `token`), selecting the newest matching `xoxc-` token for
//! the active workspace.
use crate::slack_api::normalize_workspace_host;
use crate::slack_sections::decompress_snappy;
use openidea_plugin::{FileKind, host};
use serde_json::Value;

const LEVELDB_MAGIC: [u8; 8] = [0x57, 0xfb, 0x80, 0x8b, 0x24, 0x75, 0x47, 0xdb];
const MAX_LEVELDB_FILE_BYTES: u64 = 16 * 1024 * 1024;

pub const SLACK_LEVELDB_ROOTS: &[&str] = &[
    "~/Library/Application Support/Slack/Local Storage/leveldb",
    "~/.config/Slack/Local Storage/leveldb",
];

/// Zero-dependency macOS one-liner that decrypts Slack Desktop's `d` (`xoxd-...`) cookie
/// using the OS Keychain (`Slack Safe Storage`) + `/usr/bin/openssl` and copies it directly
/// to the clipboard without ever printing the secret to stdout.
pub const MACOS_COOKIE_SYNC_COMMAND: &str = concat!(
    "python3 -c 'import hashlib,os,re,shutil,sqlite3,subprocess,tempfile;",
    "pw=subprocess.check_output([\"security\",\"find-generic-password\",\"-w\",\"-s\",\"Slack Safe Storage\"]).strip();",
    "key=hashlib.pbkdf2_hmac(\"sha1\",pw,b\"saltysalt\",1003,16).hex();",
    "td=tempfile.mkdtemp();",
    "tmp=os.path.join(td,\"c.db\");",
    "shutil.copy2(os.path.expanduser(\"~/Library/Application Support/Slack/Cookies\"),tmp);",
    "con=sqlite3.connect(tmp);",
    "enc=con.execute(\"SELECT encrypted_value FROM cookies WHERE name=? ORDER BY last_access_utc DESC LIMIT 1\",(\"d\",)).fetchone()[0];",
    "con.close();",
    "shutil.rmtree(td,ignore_errors=True);",
    "pt=subprocess.check_output([\"/usr/bin/openssl\",\"enc\",\"-aes-128-cbc\",\"-d\",\"-K\",key,\"-iv\",\"20\"*16],input=enc[3:]);",
    "tok=re.search(rb\"xoxd-[A-Za-z0-9%_+/=-]+\",pt).group(0);",
    "subprocess.run([\"pbcopy\"],input=tok,check=True);",
    "print(\"Copied Slack Desktop d cookie to clipboard — now click Connect from Clipboard in OpenIDEA.\")'",
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredDesktopTeam {
    pub team_id: String,
    pub enterprise_id: Option<String>,
    pub name: Option<String>,
    pub url: Option<String>,
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopTokenDiscovery {
    pub teams: Vec<DiscoveredDesktopTeam>,
    pub permission_denied: bool,
}

/// Scans local Slack Desktop LevelDB files and returns the best matching `xoxc-` token
/// for the active workspace (`team_id`, `search_team_id`, `enterprise_id`, or `team_url`).
pub fn discover_slack_desktop_token(
    target_team_id: Option<&str>,
    target_search_team_id: Option<&str>,
    target_enterprise_id: Option<&str>,
    target_team_url: Option<&str>,
) -> Result<Option<DiscoveredDesktopTeam>, String> {
    discover_slack_desktop_token_in(
        SLACK_LEVELDB_ROOTS,
        target_team_id,
        target_search_team_id,
        target_enterprise_id,
        target_team_url,
    )
}

pub fn discover_slack_desktop_token_in(
    roots: &[&str],
    target_team_id: Option<&str>,
    target_search_team_id: Option<&str>,
    target_enterprise_id: Option<&str>,
    target_team_url: Option<&str>,
) -> Result<Option<DiscoveredDesktopTeam>, String> {
    let (primary, _) = discover_slack_desktop_tokens_in(
        roots,
        target_team_id,
        target_search_team_id,
        target_enterprise_id,
        target_team_url,
    )?;
    Ok(primary)
}

/// Discovers both the best workspace/primary Slack Desktop `xoxc-` token AND (on Enterprise Grid)
/// the matching org-scoped `E...` `xoxc-` token required by org-level `search.modules.*` endpoints.
pub fn discover_slack_desktop_tokens_in(
    roots: &[&str],
    target_team_id: Option<&str>,
    target_search_team_id: Option<&str>,
    target_enterprise_id: Option<&str>,
    target_team_url: Option<&str>,
) -> Result<(Option<DiscoveredDesktopTeam>, Option<DiscoveredDesktopTeam>), String> {
    let discovery = scan_leveldb_roots(roots);
    if discovery.teams.is_empty() {
        if discovery.permission_denied {
            return Err(
                "Grant optional Slack Local Storage read access in Plugin Permissions to auto-detect xoxc- from Slack Desktop."
                    .into(),
            );
        }
        return Ok((None, None));
    }
    let primary = select_best_desktop_team(
        &discovery.teams,
        target_team_id,
        target_search_team_id,
        target_enterprise_id,
        target_team_url,
    )
    .cloned();
    let org = select_best_desktop_org_team(
        &discovery.teams,
        target_team_id,
        target_enterprise_id,
        target_team_url,
    )
    .cloned();
    Ok((primary, org))
}

/// Lightweight check (no secret value returned) reporting whether a valid `xoxc-` entry
/// can currently be auto-detected from Slack Desktop's local LevelDB directory.
pub fn has_auto_detectable_desktop_token() -> bool {
    !scan_leveldb_roots(SLACK_LEVELDB_ROOTS).teams.is_empty()
}

pub fn scan_leveldb_roots(roots: &[&str]) -> DesktopTokenDiscovery {
    let mut files: Vec<(u64, u64, bool, String)> = Vec::new();
    let mut any_denied = false;

    for root in roots {
        match host::fs::read_dir(root) {
            Ok(entries) => {
                for entry in entries {
                    if entry.kind != FileKind::File {
                        continue;
                    }
                    let is_log = entry.name.ends_with(".log");
                    let is_ldb = entry.name.ends_with(".ldb") || entry.name.ends_with(".sst");
                    if !is_log && !is_ldb {
                        continue;
                    }
                    let full = format!("{}/{}", root.trim_end_matches('/'), entry.name);
                    let Ok(st) = host::fs::stat(&full) else {
                        continue;
                    };
                    if st.size == 0 || st.size > MAX_LEVELDB_FILE_BYTES {
                        continue;
                    }
                    // LevelDB file numbers (`004174.ldb`) increase monotonically; `.log` WAL is
                    // always newer than already-compacted `.ldb` files with lower sequence numbers.
                    let seq = parse_leveldb_seq(&entry.name);
                    files.push((seq, st.modified.unwrap_or(0), is_log, full));
                }
            }
            Err(e) => {
                let msg = format!("{e:?}");
                if msg.contains("denied") || msg.contains("Denied") {
                    any_denied = true;
                }
            }
        }
    }

    // Sort newest first: highest sequence number, then highest mtime, `.log` before `.ldb`.
    files.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });

    let mut seen_team_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut teams = Vec::new();
    for (_, _, is_log, path) in files.into_iter().take(12) {
        let Ok(raw) = host::fs::read_bytes(&path) else {
            continue;
        };
        let parsed = if is_log {
            extract_teams_from_bytes(&raw)
        } else {
            extract_teams_from_ldb(&raw)
        };
        for team in parsed {
            // Preserve the newest token per team_id (since files are ordered newest-first).
            if seen_team_ids.insert(team.team_id.clone()) {
                teams.push(team);
            }
        }
    }

    DesktopTokenDiscovery {
        teams,
        permission_denied: any_denied,
    }
}

fn parse_leveldb_seq(filename: &str) -> u64 {
    filename
        .split('.')
        .next()
        .and_then(|stem| stem.parse::<u64>().ok())
        .unwrap_or(0)
}

/// Decodes a LevelDB `.ldb` SSTable (decompressing Snappy data blocks) and extracts all
/// `localConfig_v2` `teams` entries containing `xoxc-` tokens.
pub fn extract_teams_from_ldb(data: &[u8]) -> Vec<DiscoveredDesktopTeam> {
    let mut out = Vec::new();
    let blocks = decode_ldb_data_blocks(data);
    if blocks.is_empty() {
        return extract_teams_from_bytes(data);
    }
    for block in blocks {
        out.extend(extract_teams_from_bytes(&block));
    }
    if out.is_empty() {
        out = extract_teams_from_bytes(data);
    }
    out
}

fn read_varint64(buf: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let mut val = 0u64;
    let mut shift = 0u32;
    while pos < buf.len() && shift <= 63 {
        let b = buf[pos];
        pos += 1;
        val |= ((b & 0x7f) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some((val, pos));
        }
        shift += 7;
    }
    None
}

fn read_block(data: &[u8], offset: u64, size: u64) -> Option<Vec<u8>> {
    let off = usize::try_from(offset).ok()?;
    let sz = usize::try_from(size).ok()?;
    let end = off.checked_add(sz)?;
    if end >= data.len() {
        return None;
    }
    let comp_type = data[end];
    let slice = &data[off..end];
    match comp_type {
        0 => Some(slice.to_vec()),
        1 => decompress_snappy(slice).ok(),
        _ => None,
    }
}

fn decode_ldb_data_blocks(data: &[u8]) -> Vec<Vec<u8>> {
    if data.len() < 48 || data[data.len() - 8..] != LEVELDB_MAGIC {
        return Vec::new();
    }
    let footer = &data[data.len() - 48..data.len() - 8];
    let Some((_meta_off, p)) = read_varint64(footer, 0) else {
        return Vec::new();
    };
    let Some((_meta_sz, p)) = read_varint64(footer, p) else {
        return Vec::new();
    };
    let Some((idx_off, p)) = read_varint64(footer, p) else {
        return Vec::new();
    };
    let Some((idx_sz, _)) = read_varint64(footer, p) else {
        return Vec::new();
    };
    let Some(idx_block) = read_block(data, idx_off, idx_sz) else {
        return Vec::new();
    };
    if idx_block.len() < 4 {
        return Vec::new();
    }
    let n_restarts = u32::from_le_bytes([
        idx_block[idx_block.len() - 4],
        idx_block[idx_block.len() - 3],
        idx_block[idx_block.len() - 2],
        idx_block[idx_block.len() - 1],
    ]) as usize;
    let footer_bytes = 4usize.saturating_add(n_restarts.saturating_mul(4));
    if footer_bytes > idx_block.len() {
        return Vec::new();
    }
    let limit = idx_block.len() - footer_bytes;
    let mut pos = 0usize;
    let mut blocks = Vec::new();
    while pos < limit {
        let Some((_shared, p)) = read_varint64(&idx_block, pos) else {
            break;
        };
        let Some((non_shared, p)) = read_varint64(&idx_block, p) else {
            break;
        };
        let Some((val_len, p)) = read_varint64(&idx_block, p) else {
            break;
        };
        let key_end = match p.checked_add(non_shared as usize) {
            Some(v) if v <= limit => v,
            _ => break,
        };
        let val_end = match key_end.checked_add(val_len as usize) {
            Some(v) if v <= limit => v,
            _ => break,
        };
        let val = &idx_block[key_end..val_end];
        pos = val_end;
        if let Some((boff, vp)) = read_varint64(val, 0)
            && let Some((bsz, _)) = read_varint64(val, vp)
            && let Some(raw_block) = read_block(data, boff, bsz)
        {
            blocks.push(raw_block);
        }
    }
    blocks
}

/// Scans an uncompressed LevelDB block or `.log` segment for Slack `localConfig_v2` JSON
/// payloads and extracts every valid `xoxc-` team entry.
pub fn extract_teams_from_bytes(buf: &[u8]) -> Vec<DiscoveredDesktopTeam> {
    let mut out = Vec::new();
    let needles: &[&[u8]] = &[b"{\"teams\":{", b"{\"lastActiveTeamId\":"];
    for needle in needles {
        let mut search_from = 0usize;
        while search_from < buf.len() {
            let Some(rel) = find_subslice(&buf[search_from..], needle) else {
                break;
            };
            let start = search_from + rel;
            if let Some(json_slice) = extract_balanced_json_object(&buf[start..])
                && let Ok(text) = std::str::from_utf8(json_slice)
                && let Ok(val) = serde_json::from_str::<Value>(text)
            {
                collect_teams_from_config_json(&val, &mut out);
                search_from = start + json_slice.len();
            } else {
                search_from = start + needle.len();
            }
        }
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_balanced_json_object(buf: &[u8]) -> Option<&[u8]> {
    if buf.first() != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let max_scan = buf.len().min(2 * 1024 * 1024);
    for (i, &b) in buf[..max_scan].iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&buf[..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn collect_teams_from_config_json(val: &Value, out: &mut Vec<DiscoveredDesktopTeam>) {
    let Some(teams_map) = val["teams"].as_object() else {
        return;
    };
    for (key_tid, team) in teams_map {
        let Some(token) = team["token"].as_str() else {
            continue;
        };
        if !token.starts_with("xoxc-") || token.len() < 40 {
            continue;
        }
        let team_id = team["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(key_tid)
            .to_owned();
        if out.iter().any(|t| t.team_id == team_id) {
            continue;
        }
        out.push(DiscoveredDesktopTeam {
            team_id,
            enterprise_id: team["enterprise_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            name: team["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            url: team["url"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            token: token.to_owned(),
        });
    }
}

/// Selects the best matching Slack Desktop `xoxc-` entry for the active OpenIDEA workspace.
///
/// Preference order:
/// 1. Exact workspace `T...` match (`target_search_team_id` or `target_team_id` starting with `T`)
/// 2. Exact `target_team_id` match (e.g., Enterprise Grid `E...` org token)
/// 3. Exact host match against `target_team_url`
/// 4. Member workspace belonging to `target_enterprise_id`
/// 5. Single-workspace fallback when only 1 workspace exists in Slack Desktop.
pub fn select_best_desktop_team<'a>(
    teams: &'a [DiscoveredDesktopTeam],
    target_team_id: Option<&str>,
    target_search_team_id: Option<&str>,
    target_enterprise_id: Option<&str>,
    target_team_url: Option<&str>,
) -> Option<&'a DiscoveredDesktopTeam> {
    if teams.is_empty() {
        return None;
    }
    // 1. Exact `T...` workspace token match (Slack RTM works best on a workspace-scoped `T...` token
    //    when available, or the exact org `E...` token if no `T...` match exists).
    if let Some(tid) = target_search_team_id.filter(|s| s.starts_with('T'))
        && let Some(found) = teams.iter().find(|t| t.team_id == tid)
    {
        return Some(found);
    }
    if let Some(tid) = target_team_id.filter(|s| !s.is_empty())
        && let Some(found) = teams.iter().find(|t| t.team_id == tid)
    {
        return Some(found);
    }
    // 2. Host match against `team_url`.
    if let Some(target_host) = target_team_url.and_then(normalize_workspace_host)
        && let Some(found) = teams.iter().find(|t| {
            t.url
                .as_deref()
                .and_then(normalize_workspace_host)
                .is_some_and(|h| h == target_host)
        })
    {
        return Some(found);
    }
    // 3. Same Enterprise Grid org (`enterprise_id` match).
    if let Some(eid) = target_enterprise_id.filter(|s| !s.is_empty())
        && let Some(found) = teams
            .iter()
            .find(|t| t.enterprise_id.as_deref() == Some(eid) || t.team_id == eid)
    {
        return Some(found);
    }
    // 4. Fallback: only 1 workspace in Slack Desktop.
    if teams.len() == 1 {
        return teams.first();
    }
    None
}

/// Selects the Enterprise Grid org-scoped `E...` `xoxc-` token from Slack Desktop LevelDB.
/// Slack's org-level `search.modules.*` endpoints (`files`, `people`, `channels`) require an
/// `E...` org token on Enterprise Grid (`T...` workspace tokens answer `team_is_restricted`).
pub fn select_best_desktop_org_team<'a>(
    teams: &'a [DiscoveredDesktopTeam],
    target_team_id: Option<&str>,
    target_enterprise_id: Option<&str>,
    target_team_url: Option<&str>,
) -> Option<&'a DiscoveredDesktopTeam> {
    let org_teams: Vec<&DiscoveredDesktopTeam> = teams
        .iter()
        .filter(|t| t.team_id.starts_with('E'))
        .collect();
    if org_teams.is_empty() {
        return None;
    }
    if let Some(eid) = target_enterprise_id.filter(|s| s.starts_with('E'))
        && let Some(found) = org_teams.iter().find(|t| t.team_id == eid)
    {
        return Some(*found);
    }
    if let Some(tid) = target_team_id.filter(|s| s.starts_with('E'))
        && let Some(found) = org_teams.iter().find(|t| t.team_id == tid)
    {
        return Some(*found);
    }
    if let Some(target_host) = target_team_url.and_then(normalize_workspace_host)
        && let Some(found) = org_teams.iter().find(|t| {
            t.url
                .as_deref()
                .and_then(normalize_workspace_host)
                .is_some_and(|h| h == target_host)
        })
    {
        return Some(*found);
    }
    if org_teams.len() == 1 {
        return org_teams.first().copied();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_varint64(mut v: u64, out: &mut Vec<u8>) {
        while v >= 0x80 {
            out.push(((v as u8) & 0x7f) | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }

    /// Minimal valid Snappy literal-only compressor for constructing realistic LevelDB SSTable tests.
    fn snappy_compress_literals(src: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        encode_varint64(src.len() as u64, &mut out);
        let mut pos = 0;
        while pos < src.len() {
            let chunk = (src.len() - pos).min(60);
            out.push(((chunk - 1) as u8) << 2);
            out.extend_from_slice(&src[pos..pos + chunk]);
            pos += chunk;
        }
        out
    }

    /// Builds a valid LevelDB `.ldb` SSTable containing one Snappy-compressed data block.
    fn build_test_ldb(data_block_payload: &[u8]) -> Vec<u8> {
        let mut file = Vec::new();
        let data_off = 0u64;
        let compressed = snappy_compress_literals(data_block_payload);
        let data_sz = compressed.len() as u64;
        file.extend_from_slice(&compressed);
        file.push(1); // Snappy compression
        file.extend_from_slice(&[0u8; 4]); // CRC placeholder

        // Build uncompressed index block pointing to data block 0.
        let idx_off = file.len() as u64;
        let mut val_handle = Vec::new();
        encode_varint64(data_off, &mut val_handle);
        encode_varint64(data_sz, &mut val_handle);
        let mut idx_block = Vec::new();
        encode_varint64(0, &mut idx_block); // shared
        encode_varint64(1, &mut idx_block); // non_shared
        encode_varint64(val_handle.len() as u64, &mut idx_block);
        idx_block.push(b'z'); // separator key
        idx_block.extend_from_slice(&val_handle);
        idx_block.extend_from_slice(&0u32.to_le_bytes()); // restart[0] = 0
        idx_block.extend_from_slice(&1u32.to_le_bytes()); // num_restarts = 1
        let idx_sz = idx_block.len() as u64;
        file.extend_from_slice(&idx_block);
        file.push(0); // Uncompressed
        file.extend_from_slice(&[0u8; 4]); // CRC placeholder

        // 48-byte LevelDB footer (metaindex handle 0,0 + index handle + padding + magic).
        let mut footer = Vec::with_capacity(48);
        encode_varint64(0, &mut footer);
        encode_varint64(0, &mut footer);
        encode_varint64(idx_off, &mut footer);
        encode_varint64(idx_sz, &mut footer);
        footer.resize(40, 0);
        footer.extend_from_slice(&LEVELDB_MAGIC);
        file.extend_from_slice(&footer);
        file
    }

    #[test]
    fn extracts_snappy_ldb_teams_and_selects_matching_workspace() {
        let cfg = serde_json::json!({
            "teams": {
                "E06TQF57079": {
                    "id": "E06TQF57079",
                    "name": "Microsoft AI",
                    "url": "https://microsoft-ai.enterprise.slack.com/",
                    "token": "xoxc-111111111111-222222222222-333333333333-orgtokenabcdef0123456789"
                },
                "T0A6WG3B371": {
                    "id": "T0A6WG3B371",
                    "enterprise_id": "E06TQF57079",
                    "name": "Microsoft AI Core",
                    "url": "https://microsoft-ai.slack.com/",
                    "token": "xoxc-111111111111-222222222222-444444444444-teamtokenabcdef012345678"
                },
                "T_OTHER": {
                    "id": "T_OTHER",
                    "name": "Hobby Club",
                    "url": "https://hobby.slack.com/",
                    "token": "xoxc-999999999999-888888888888-777777777777-hobbytokenabcdef01234567"
                }
            }
        });
        let mut payload = b"\x00\x01_https://app.slack.com\x00\x01localConfig_v2\x01".to_vec();
        payload.extend_from_slice(cfg.to_string().as_bytes());
        let ldb = build_test_ldb(&payload);

        let teams = extract_teams_from_ldb(&ldb);
        assert_eq!(teams.len(), 3);

        // Prefers exact `T...` workspace token when search_team_id is known.
        let best_ws = select_best_desktop_team(
            &teams,
            Some("E06TQF57079"),
            Some("T0A6WG3B371"),
            Some("E06TQF57079"),
            Some("https://microsoft-ai.enterprise.slack.com/"),
        )
        .unwrap();
        assert_eq!(best_ws.team_id, "T0A6WG3B371");
        assert!(best_ws.token.contains("teamtoken"));

        // Falls back to exact org `E...` match when no `T...` search_team_id is provided.
        let best_org = select_best_desktop_team(
            &teams,
            Some("E06TQF57079"),
            None,
            Some("E06TQF57079"),
            Some("https://microsoft-ai.enterprise.slack.com/"),
        )
        .unwrap();
        assert_eq!(best_org.team_id, "E06TQF57079");
        assert!(best_org.token.contains("orgtoken"));

        // `select_best_desktop_org_team` ALWAYS locates the Enterprise `E...` org token for
        // org-level `search.modules.*` calls even when a `T...` workspace token is active.
        let dedicated_org = select_best_desktop_org_team(
            &teams,
            Some("T0A6WG3B371"),
            Some("E06TQF57079"),
            Some("https://microsoft-ai.slack.com/"),
        )
        .unwrap();
        assert_eq!(dedicated_org.team_id, "E06TQF57079");
        assert!(dedicated_org.token.contains("orgtoken"));

        // Matches by URL host for unrelated workspaces.
        let hobby =
            select_best_desktop_team(&teams, None, None, None, Some("https://hobby.slack.com/"))
                .unwrap();
        assert_eq!(hobby.team_id, "T_OTHER");
    }

    #[test]
    fn macos_cookie_sync_command_is_single_line_valid_shell_quoted_python() {
        assert!(!MACOS_COOKIE_SYNC_COMMAND.contains('\n'));
        let body = MACOS_COOKIE_SYNC_COMMAND
            .strip_prefix("python3 -c '")
            .and_then(|s| s.strip_suffix('\''))
            .expect("must be wrapped in python3 -c '...'");
        assert!(
            !body.contains('\''),
            "single quotes inside body break shell quoting: {body}"
        );
        assert!(
            !body.contains("try:"),
            "compound statements after ';' cause Python SyntaxError: {body}"
        );
    }
}
