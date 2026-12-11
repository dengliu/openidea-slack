//! Slack sidebar section synchronization:
//! 1. Slack Web API (`users.channelSections.list`) when permitted by the active token.
//! 2. Read-only sync from Slack Desktop's local IndexedDB Redux cache
//!    (`~/Library/Application Support/Slack/IndexedDB` on macOS, `~/.config/Slack/IndexedDB` on Linux)
//!    via optional `fs.read:` capability — extracting `orderedChannelSectionList`,
//!    `channelIdsByChannelSectionId`, `channel_sections` collapse preferences, and
//!    `all_notifications_prefs.channels.*.muted` using pure-Rust Snappy + V8 Structured Clone decoding.
use crate::model::{SectionFilter, SectionSort, SectionSource, SectionType, SidebarSection};
use openidea_plugin::{FileKind, host};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MAX_SNAPPY_UNCOMPRESSED: usize = 64 * 1024 * 1024;
const SLACK_INDEXEDDB_ROOTS: &[&str] = &[
    "~/Library/Application Support/Slack/IndexedDB/https_app.slack.com_0.indexeddb.blob",
    "~/.config/Slack/IndexedDB/https_app.slack.com_0.indexeddb.blob",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncedSectionConfig {
    pub sections: Vec<SidebarSection>,
    pub muted_channel_ids: BTreeSet<String>,
    pub source_label: String,
}

/// Parses the JSON payload of Slack's `users.channelSections.list` endpoint.
pub fn parse_api_channel_sections(v: &Value) -> Option<SyncedSectionConfig> {
    let list = v["channel_sections"].as_array()?;
    if list.is_empty() {
        return None;
    }
    let mut sections = Vec::with_capacity(list.len());
    for item in list {
        let id = item["channel_section_id"]
            .as_str()
            .or_else(|| item["id"].as_str())
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let raw_type = item["type"].as_str().unwrap_or("standard");
        let Some(kind) = map_slack_section_type(raw_type) else {
            continue;
        };
        let name = display_name_for_section(kind, item["name"].as_str().unwrap_or_default());
        let emoji = item["emoji"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let channel_ids = item["channel_ids_page"]["channel_ids"]
            .as_array()
            .or_else(|| item["channel_ids"].as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        sections.push(SidebarSection {
            id: id.to_owned(),
            kind,
            name,
            emoji,
            channel_ids,
            collapsed: false,
            filter: SectionFilter::All,
            sort: SectionSort::Alpha,
            source: SectionSource::SlackApi,
        });
    }
    if sections.is_empty() {
        return None;
    }
    Some(SyncedSectionConfig {
        sections,
        muted_channel_ids: BTreeSet::new(),
        source_label: "Slack API".into(),
    })
}

/// Reads Slack Desktop's local IndexedDB blobs (when optional `fs.read:` is granted)
/// and extracts the user's exact sidebar sections, channel memberships, collapse state,
/// and muted channel flags.
pub fn discover_slack_desktop_sections() -> Result<Option<SyncedSectionConfig>, String> {
    discover_slack_desktop_sections_in(SLACK_INDEXEDDB_ROOTS)
}

pub fn discover_slack_desktop_sections_in(
    roots: &[&str],
) -> Result<Option<SyncedSectionConfig>, String> {
    let mut candidates: Vec<(u64, u64, String)> = Vec::new();
    let mut any_denied = false;

    for root in roots {
        match collect_blob_files(root, 0, &mut candidates) {
            Ok(()) => {}
            Err(e) if e.contains("denied") || e.contains("Denied") => {
                any_denied = true;
            }
            Err(_) => {}
        }
    }

    if candidates.is_empty() {
        if any_denied {
            return Err("Grant optional Slack IndexedDB read access in Plugin Permissions to sync Slack App sections.".into());
        }
        return Ok(None);
    }

    // Prefer largest & most recently modified blobs (Slack's Redux state snapshot is the multi-MB blob).
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    for (_, _, path) in candidates.into_iter().take(4) {
        let Ok(raw) = host::fs::read_bytes(&path) else {
            continue;
        };
        if let Some(parsed) = parse_slack_idb_blob(&raw) {
            return Ok(Some(parsed));
        }
    }
    Ok(None)
}

fn collect_blob_files(
    dir: &str,
    depth: u8,
    out: &mut Vec<(u64, u64, String)>,
) -> Result<(), String> {
    if depth > 4 {
        return Ok(());
    }
    let entries = host::fs::read_dir(dir).map_err(|e| format!("{e:?}"))?;
    for entry in entries {
        let full = format!("{}/{}", dir.trim_end_matches('/'), entry.name);
        match entry.kind {
            FileKind::Directory => {
                let _ = collect_blob_files(&full, depth + 1, out);
            }
            FileKind::File => {
                if let Ok(st) = host::fs::stat(&full)
                    && st.size >= 4096
                {
                    out.push((st.size, st.modified.unwrap_or(0), full));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Parses a raw Slack Desktop IndexedDB blob (Snappy-compressed V8 Structured Clone payload).
pub fn parse_slack_idb_blob(raw: &[u8]) -> Option<SyncedSectionConfig> {
    // Chromium IDB blobs typically have a 3-byte wrapper header (e.g. 0xff 0x0f 0x...) before the Snappy stream.
    for offset in [3usize, 0usize] {
        if raw.len() <= offset {
            continue;
        }
        if let Ok(buf) = decompress_snappy(&raw[offset..])
            && let Some(cfg) = extract_sections_from_v8_buffer(&buf)
        {
            return Some(cfg);
        }
    }
    // Also support uncompressed V8 buffers directly (useful for unit tests and future Chromium changes).
    extract_sections_from_v8_buffer(raw)
}

/// Pure-Rust Snappy block decompressor using slice copies for fast Wasm execution.
pub fn decompress_snappy(src: &[u8]) -> Result<Vec<u8>, String> {
    let mut i = 0usize;
    let mut ulen = 0usize;
    let mut shift = 0u32;
    while i < src.len() {
        let b = src[i];
        i += 1;
        if shift >= 32 {
            return Err("snappy varint overflow".into());
        }
        ulen |= ((b & 0x7f) as usize) << shift;
        if (b & 0x80) == 0 {
            break;
        }
        shift += 7;
    }
    if ulen == 0 || ulen > MAX_SNAPPY_UNCOMPRESSED {
        return Err(format!("invalid snappy uncompressed length: {ulen}"));
    }
    let mut out = Vec::with_capacity(ulen.min(16 * 1024 * 1024));
    while i < src.len() {
        let tag = src[i];
        i += 1;
        match tag & 0x03 {
            0 => {
                let mut len = (tag >> 2) as usize;
                if len < 60 {
                    len += 1;
                } else {
                    let extra = len - 59;
                    if i + extra > src.len() {
                        return Err("snappy truncated literal length".into());
                    }
                    let mut n = 0usize;
                    for k in 0..extra {
                        n |= (src[i + k] as usize) << (8 * k);
                    }
                    i += extra;
                    len = n + 1;
                }
                if i + len > src.len() || out.len() + len > ulen {
                    return Err("snappy literal out of bounds".into());
                }
                out.extend_from_slice(&src[i..i + len]);
                i += len;
            }
            tag_type => {
                let (len, offset) = match tag_type {
                    1 => {
                        if i >= src.len() {
                            return Err("snappy truncated copy1".into());
                        }
                        let len = (((tag >> 2) & 0x07) as usize) + 4;
                        let offset = (((tag >> 5) as usize) << 8) | (src[i] as usize);
                        i += 1;
                        (len, offset)
                    }
                    2 => {
                        if i + 2 > src.len() {
                            return Err("snappy truncated copy2".into());
                        }
                        let len = ((tag >> 2) as usize) + 1;
                        let offset = u16::from_le_bytes([src[i], src[i + 1]]) as usize;
                        i += 2;
                        (len, offset)
                    }
                    _ => {
                        if i + 4 > src.len() {
                            return Err("snappy truncated copy4".into());
                        }
                        let len = ((tag >> 2) as usize) + 1;
                        let offset =
                            u32::from_le_bytes([src[i], src[i + 1], src[i + 2], src[i + 3]])
                                as usize;
                        i += 4;
                        (len, offset)
                    }
                };
                if offset == 0 || offset > out.len() || out.len() + len > ulen {
                    return Err("snappy copy out of bounds".into());
                }
                let start = out.len() - offset;
                if offset >= len {
                    out.extend_from_within(start..start + len);
                } else {
                    for k in 0..len {
                        let byte = out[start + k];
                        out.push(byte);
                    }
                }
            }
        }
    }
    if out.len() != ulen {
        return Err(format!(
            "snappy length mismatch: expected {ulen}, got {}",
            out.len()
        ));
    }
    Ok(out)
}

/// Extracts Slack section order, memberships, collapse prefs, and muted channels
/// from an uncompressed V8 Structured Clone buffer.
pub fn extract_sections_from_v8_buffer(buf: &[u8]) -> Option<SyncedSectionConfig> {
    let ordered_raw = extract_ordered_sections(buf)?;
    if ordered_raw.is_empty() {
        return None;
    }
    let memberships = extract_channel_memberships(buf).unwrap_or_default();
    let collapsed_map = extract_section_collapse_prefs(buf).unwrap_or_default();
    let muted_channel_ids = extract_muted_channels(buf).unwrap_or_default();

    let mut sections = Vec::new();
    for raw in ordered_raw {
        let Some(kind) = map_slack_section_type(&raw.raw_type) else {
            continue;
        };
        let name = display_name_for_section(kind, &raw.name);
        let channel_ids = memberships.get(&raw.id).cloned().unwrap_or_default();
        let collapsed = collapsed_map
            .get(&raw.id)
            .copied()
            .unwrap_or(matches!(kind, SectionType::UserGroup | SectionType::Channels));
        sections.push(SidebarSection {
            id: raw.id,
            kind,
            name,
            emoji: (!raw.emoji.is_empty()).then_some(raw.emoji),
            channel_ids,
            collapsed,
            filter: SectionFilter::All,
            sort: SectionSort::Alpha,
            source: SectionSource::SlackDesktop,
        });
    }

    if sections.is_empty() {
        return None;
    }

    Some(SyncedSectionConfig {
        sections,
        muted_channel_ids,
        source_label: "Slack App".into(),
    })
}

fn map_slack_section_type(raw: &str) -> Option<SectionType> {
    match raw {
        "stars" => Some(SectionType::Stars),
        "standard" => Some(SectionType::Standard),
        "slack_connect" => Some(SectionType::SlackConnect),
        "user_group" => Some(SectionType::UserGroup),
        "channels" => Some(SectionType::Channels),
        "direct_messages" => Some(SectionType::DirectMessages),
        // Hide non-chat system sections like temporary_channels / salesforce_records / recent_apps / agents.
        _ => None,
    }
}

fn display_name_for_section(kind: SectionType, raw_name: &str) -> String {
    let trimmed = raw_name.trim();
    match kind {
        SectionType::Stars => {
            if trimmed.is_empty() {
                "Starred".into()
            } else {
                trimmed.to_owned()
            }
        }
        SectionType::SlackConnect => "External connections".into(),
        SectionType::Channels => {
            if trimmed.is_empty() {
                "Channels".into()
            } else {
                trimmed.to_owned()
            }
        }
        SectionType::DirectMessages => {
            if trimmed.is_empty() {
                "Direct messages".into()
            } else {
                trimmed.to_owned()
            }
        }
        SectionType::Threads => "Active Threads".into(),
        SectionType::Standard | SectionType::UserGroup => {
            if trimmed.is_empty() {
                "Custom Section".into()
            } else {
                trimmed.to_owned()
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
struct RawSection {
    id: String,
    raw_type: String,
    name: String,
    emoji: String,
    next_id: Option<String>,
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_ordered_sections(buf: &[u8]) -> Option<Vec<RawSection>> {
    // 1. Prefer `orderedChannelSectionList` (exact V8 DenseJSArray of section objects).
    if let Some(pos) = find_bytes(buf, b"orderedChannelSectionListA") {
        let mut cur = V8Cursor::new(buf, pos + b"orderedChannelSectionList".len());
        if let Some(V8Val::Array(items)) = cur.read_value(0) {
            let mut out = Vec::new();
            for item in items {
                if let Some(sec) = raw_section_from_v8(&item) {
                    out.push(sec);
                }
            }
            if !out.is_empty() {
                return Some(out);
            }
        }
    }

    // 2. Fallback: parse `channelSectionById` and sort by its `nextChannelSectionId` linked list.
    if let Some(pos) = find_bytes(buf, b"channelSectionByIdo") {
        let mut cur = V8Cursor::new(buf, pos + b"channelSectionById".len());
        if let Some(V8Val::Object(map)) = cur.read_value(0) {
            let mut by_id: BTreeMap<String, RawSection> = BTreeMap::new();
            let mut pointed_to: BTreeSet<String> = BTreeSet::new();
            for (_, v) in map {
                if let Some(sec) = raw_section_from_v8(&v) {
                    if let Some(next) = &sec.next_id {
                        pointed_to.insert(next.clone());
                    }
                    by_id.insert(sec.id.clone(), sec);
                }
            }
            if by_id.is_empty() {
                return None;
            }
            let head = by_id
                .keys()
                .find(|id| !pointed_to.contains(*id))
                .cloned()
                .or_else(|| by_id.keys().next().cloned());
            let mut ordered = Vec::new();
            let mut visited = BTreeSet::new();
            let mut cursor = head;
            while let Some(id) = cursor {
                if !visited.insert(id.clone()) {
                    break;
                }
                if let Some(sec) = by_id.get(&id) {
                    cursor = sec.next_id.clone();
                    ordered.push(sec.clone());
                } else {
                    break;
                }
            }
            for (id, sec) in by_id {
                if !visited.contains(&id) {
                    ordered.push(sec);
                }
            }
            return Some(ordered);
        }
    }
    None
}

fn raw_section_from_v8(v: &V8Val) -> Option<RawSection> {
    let V8Val::Object(entries) = v else {
        return None;
    };
    let mut sec = RawSection::default();
    for (k, val) in entries {
        match k.as_str() {
            "id" => {
                if let V8Val::String(s) = val {
                    sec.id = s.clone();
                }
            }
            "type" => {
                if let V8Val::String(s) = val {
                    sec.raw_type = s.clone();
                }
            }
            "name" => {
                if let V8Val::String(s) = val {
                    sec.name = s.clone();
                }
            }
            "emoji" => {
                if let V8Val::String(s) = val {
                    sec.emoji = s.clone();
                }
            }
            "nextChannelSectionId" => {
                if let V8Val::String(s) = val
                    && !s.is_empty()
                {
                    sec.next_id = Some(s.clone());
                }
            }
            _ => {}
        }
    }
    if sec.id.is_empty() { None } else { Some(sec) }
}

fn extract_channel_memberships(buf: &[u8]) -> Option<BTreeMap<String, Vec<String>>> {
    let pos = find_bytes(buf, b"channelIdsByChannelSectionIdo")?;
    let mut cur = V8Cursor::new(buf, pos + b"channelIdsByChannelSectionId".len());
    let V8Val::Object(entries) = cur.read_value(0)? else {
        return None;
    };
    let mut out = BTreeMap::new();
    for (sec_id, val) in entries {
        if let V8Val::Array(arr) = val {
            let ids: Vec<String> = arr
                .into_iter()
                .filter_map(|v| match v {
                    V8Val::String(s) if !s.is_empty() => Some(s),
                    _ => None,
                })
                .collect();
            out.insert(sec_id, ids);
        }
    }
    Some(out)
}

fn extract_section_collapse_prefs(buf: &[u8]) -> Option<BTreeMap<String, bool>> {
    let pos = find_bytes(buf, b"channel_sectionso")?;
    let mut cur = V8Cursor::new(buf, pos + b"channel_sections".len());
    let V8Val::Object(entries) = cur.read_value(0)? else {
        return None;
    };
    let mut out = BTreeMap::new();
    for (sec_id, val) in entries {
        if let V8Val::Object(props) = val {
            for (k, v) in props {
                if k == "c" {
                    let collapsed = match v {
                        V8Val::String(s) => s == "1" || s == "true",
                        V8Val::Bool(b) => b,
                        V8Val::Int(n) => n != 0,
                        _ => false,
                    };
                    out.insert(sec_id.clone(), collapsed);
                }
            }
        }
    }
    Some(out)
}

fn extract_muted_channels(buf: &[u8]) -> Option<BTreeSet<String>> {
    let pos = find_bytes(buf, b"all_notifications_prefso")?;
    let mut cur = V8Cursor::new(buf, pos + b"all_notifications_prefs".len());
    let V8Val::Object(entries) = cur.read_value(0)? else {
        return None;
    };
    let mut out = BTreeSet::new();
    for (k, v) in entries {
        if k == "channels"
            && let V8Val::Object(ch_map) = v
        {
            for (cid, prefs) in ch_map {
                if let V8Val::Object(fields) = prefs {
                    for (fk, fv) in fields {
                        if fk == "muted" && matches!(fv, V8Val::Bool(true)) {
                            out.insert(cid.clone());
                        }
                    }
                }
            }
        }
    }
    Some(out)
}

#[derive(Clone, Debug)]
enum V8Val {
    String(String),
    Bool(bool),
    Int(i32),
    Null,
    Array(Vec<V8Val>),
    Object(Vec<(String, V8Val)>),
    Other,
}

struct V8Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> V8Cursor<'a> {
    fn new(buf: &'a [u8], pos: usize) -> Self {
        Self { buf, pos }
    }

    fn read_u8(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn read_varint(&mut self) -> Option<u64> {
        let mut out = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.read_u8()?;
            if shift >= 64 {
                return None;
            }
            out |= ((b & 0x7f) as u64) << shift;
            if (b & 0x80) == 0 {
                return Some(out);
            }
            shift += 7;
        }
    }

    fn read_string(&mut self, tag: u8) -> Option<String> {
        let len = self.read_varint()? as usize;
        if self.pos + len > self.buf.len() {
            return None;
        }
        let slice = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        if tag == b'c' {
            // V8 TwoByteString (UTF-16LE).
            let units: Vec<u16> = slice
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            Some(String::from_utf16_lossy(&units))
        } else {
            // V8 OneByteString (Latin-1 / ASCII) or UTF-8 string.
            Some(
                std::str::from_utf8(slice)
                    .map(str::to_owned)
                    .unwrap_or_else(|_| slice.iter().map(|&b| b as char).collect()),
            )
        }
    }

    fn read_value(&mut self, depth: u8) -> Option<V8Val> {
        if depth > 12 {
            return None;
        }
        let tag = self.read_u8()?;
        match tag {
            b'"' | b'S' | b'c' => Some(V8Val::String(self.read_string(tag)?)),
            b'T' => Some(V8Val::Bool(true)),
            b'F' => Some(V8Val::Bool(false)),
            b'0' | b'_' | b'-' => Some(V8Val::Null),
            b'I' => {
                let raw = self.read_varint()? as u32;
                let signed = ((raw >> 1) as i32) ^ (-((raw & 1) as i32));
                Some(V8Val::Int(signed))
            }
            b'U' => {
                let _ = self.read_varint()?;
                Some(V8Val::Other)
            }
            b'N' => {
                if self.pos + 8 > self.buf.len() {
                    return None;
                }
                self.pos += 8;
                Some(V8Val::Other)
            }
            b'^' => {
                // V8 ObjectReference — skip varint ID cleanly.
                let _ = self.read_varint()?;
                Some(V8Val::Other)
            }
            b'o' => {
                let mut props = Vec::new();
                for _ in 0..4096 {
                    let peek = *self.buf.get(self.pos)?;
                    if peek == b'{' {
                        self.pos += 1;
                        let _count = self.read_varint()?;
                        return Some(V8Val::Object(props));
                    }
                    let key = match self.read_value(depth + 1)? {
                        V8Val::String(s) => s,
                        V8Val::Int(n) => n.to_string(),
                        _ => String::new(),
                    };
                    let val = self.read_value(depth + 1)?;
                    props.push((key, val));
                }
                None
            }
            b'A' => {
                let len = self.read_varint()? as usize;
                let mut items = Vec::with_capacity(len.min(256));
                for _ in 0..len {
                    items.push(self.read_value(depth + 1)?);
                }
                // Consume optional extra properties until `$` (EndDenseJSArray).
                for _ in 0..256 {
                    let peek = *self.buf.get(self.pos)?;
                    if peek == b'$' {
                        self.pos += 1;
                        let _extra = self.read_varint()?;
                        let _arr_len = self.read_varint()?;
                        return Some(V8Val::Array(items));
                    }
                    let _k = self.read_value(depth + 1)?;
                    let _v = self.read_value(depth + 1)?;
                }
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_snappy_uncompressed(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut n = data.len();
        loop {
            let mut b = (n & 0x7f) as u8;
            n >>= 7;
            if n > 0 {
                b |= 0x80;
            }
            out.push(b);
            if n == 0 {
                break;
            }
        }
        for chunk in data.chunks(60) {
            out.push(((chunk.len() - 1) as u8) << 2);
            out.extend_from_slice(chunk);
        }
        out
    }

    fn v8_str(buf: &mut Vec<u8>, s: &str) {
        buf.push(b'"');
        let mut n = s.len();
        loop {
            let mut b = (n & 0x7f) as u8;
            n >>= 7;
            if n > 0 {
                b |= 0x80;
            }
            buf.push(b);
            if n == 0 {
                break;
            }
        }
        buf.extend_from_slice(s.as_bytes());
    }

    #[test]
    fn decompresses_snappy_literals_and_copies() {
        // Uncompressed len 12, literal "abcd" (4 bytes), copy1 len=8 offset=4 -> "abcdabcdabcd"
        let compressed = vec![12, 3 << 2, b'a', b'b', b'c', b'd', (4 << 2) | 1, 4];
        let out = decompress_snappy(&compressed).unwrap();
        assert_eq!(out, b"abcdabcdabcd");
    }

    #[test]
    fn extracts_slack_desktop_sections_memberships_collapse_and_mutes() {
        let mut v8 = Vec::new();
        // channel_sections collapse prefs
        v8_str(&mut v8, "channel_sections");
        v8.push(b'o');
        v8_str(&mut v8, "L_MY");
        v8.push(b'o');
        v8_str(&mut v8, "c");
        v8_str(&mut v8, "0");
        v8.extend_from_slice(&[b'{', 1]);
        v8_str(&mut v8, "L_UG");
        v8.push(b'o');
        v8_str(&mut v8, "c");
        v8_str(&mut v8, "1");
        v8.extend_from_slice(&[b'{', 1]);
        v8.extend_from_slice(&[b'{', 2]);

        // all_notifications_prefs muted channels
        v8_str(&mut v8, "all_notifications_prefs");
        v8.push(b'o');
        v8_str(&mut v8, "channels");
        v8.push(b'o');
        v8_str(&mut v8, "C_NOISY");
        v8.push(b'o');
        v8_str(&mut v8, "muted");
        v8.push(b'T');
        v8.extend_from_slice(&[b'{', 1]);
        v8.extend_from_slice(&[b'{', 1]);
        v8.extend_from_slice(&[b'{', 1]);

        // orderedChannelSectionList
        v8_str(&mut v8, "orderedChannelSectionList");
        v8.extend_from_slice(&[b'A', 4]);
        for (id, kind, name) in [
            ("L_STARS", "stars", ""),
            ("L_MY", "standard", "MyChannels"),
            ("L_EXT", "slack_connect", "Slack Connect"),
            ("L_UG", "user_group", "MAI General"),
        ] {
            v8.push(b'o');
            v8_str(&mut v8, "id");
            v8_str(&mut v8, id);
            v8_str(&mut v8, "type");
            v8_str(&mut v8, kind);
            v8_str(&mut v8, "name");
            v8_str(&mut v8, name);
            v8_str(&mut v8, "emoji");
            v8_str(&mut v8, "");
            v8.extend_from_slice(&[b'{', 4]);
        }
        v8.extend_from_slice(&[b'$', 0, 4]);

        // channelIdsByChannelSectionId
        v8_str(&mut v8, "channelIdsByChannelSectionId");
        v8.push(b'o');
        v8_str(&mut v8, "L_MY");
        v8.extend_from_slice(&[b'A', 2]);
        v8_str(&mut v8, "C1");
        v8_str(&mut v8, "C2");
        v8.extend_from_slice(&[b'$', 0, 2]);
        v8_str(&mut v8, "L_UG");
        v8.extend_from_slice(&[b'A', 1]);
        v8_str(&mut v8, "C3");
        v8.extend_from_slice(&[b'$', 0, 1]);
        v8.extend_from_slice(&[b'{', 2]);

        // Wrap with Chromium 3-byte prefix + Snappy stream
        let mut blob = vec![0xff, 0x0f, 0x01];
        blob.extend_from_slice(&encode_snappy_uncompressed(&v8));

        let parsed = parse_slack_idb_blob(&blob).expect("should parse IDB blob");
        assert_eq!(parsed.source_label, "Slack App");
        assert_eq!(parsed.sections.len(), 4);
        assert_eq!(parsed.sections[0].name, "Starred");
        assert_eq!(parsed.sections[1].name, "MyChannels");
        assert!(!parsed.sections[1].collapsed);
        assert_eq!(parsed.sections[1].channel_ids, vec!["C1", "C2"]);
        assert_eq!(parsed.sections[2].name, "External connections");
        assert_eq!(parsed.sections[3].name, "MAI General");
        assert!(parsed.sections[3].collapsed);
        assert_eq!(parsed.sections[3].channel_ids, vec!["C3"]);
        assert!(parsed.muted_channel_ids.contains("C_NOISY"));
    }
}
