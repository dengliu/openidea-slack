//! Pure-Rust Slack Desktop `Cookies` SQLite3 parser and Chromium `v10` AES-128-CBC decryptor.
//!
//! Enables true 1-click Slack Desktop Instant Push setup inside OpenIDEA without spawning
//! Python, sqlite3, openssl, Terminal, or clipboard roundtrips:
//! 1. Reads `~/Library/Application Support/Slack/Cookies` (macOS) or `~/.config/Slack/Cookies`
//!    (Linux) via optional `fs.read:` capability.
//! 2. Parses SQLite3 table B-tree leaf pages (plus optional `-wal` frames and overflow chains)
//!    to locate the most recently accessed `.slack.com` `d` cookie row.
//! 3. On macOS, invokes the binary-pinned `/usr/bin/security` tool (`process:security`) with
//!    `find-generic-password -w -s "Slack Safe Storage"` (prompting only macOS's native Keychain
//!    sheet; clicking "Always Allow" once makes future rotations automatic).
//! 4. Derives the 16-byte AES-128 key via `PBKDF2-HMAC-SHA1(password, "saltysalt", 1003, 16)`
//!    (or `("peanuts", "saltysalt", 1, 16)` on Linux), decrypts Chromium's `v10` AES-128-CBC
//!    payload (`iv = 16 × 0x20`), strips any Chromium 130+ 32-byte domain hash prefix, and
//!    returns the normalized `xoxd-...` cookie value.
use crate::slack_api::normalize_cookie_d;
use openidea_plugin::{Error, host};
use std::collections::BTreeMap;

pub const SLACK_COOKIE_PATHS: &[&str] = &[
    "~/Library/Application Support/Slack/Cookies",
    "~/.config/Slack/Cookies",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookieRow {
    pub host_key: String,
    pub name: String,
    pub value: String,
    pub encrypted_value: Vec<u8>,
    pub last_access_utc: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CookieDiscoveryError {
    PermissionDenied(String),
    NotFound(String),
    KeychainDenied(String),
    DecryptFailed(String),
}

impl CookieDiscoveryError {
    pub fn message(&self) -> &str {
        match self {
            Self::PermissionDenied(m)
            | Self::NotFound(m)
            | Self::KeychainDenied(m)
            | Self::DecryptFailed(m) => m,
        }
    }
}

/// Reads and decrypts Slack Desktop's `d` (`xoxd-...`) cookie from local Slack Desktop storage.
pub fn discover_slack_desktop_cookie_d() -> Result<String, CookieDiscoveryError> {
    discover_slack_desktop_cookie_d_in(SLACK_COOKIE_PATHS)
}

pub fn discover_slack_desktop_cookie_d_in(
    cookie_paths: &[&str],
) -> Result<String, CookieDiscoveryError> {
    let mut denied_cookie_file = false;
    let mut chosen: Option<(String, CookieRow)> = None;

    for path in cookie_paths {
        match host::fs::read_bytes(path) {
            Ok(db_bytes) => {
                let wal_path = format!("{path}-wal");
                let wal_bytes = host::fs::read_bytes(&wal_path).ok();
                let rows = extract_slack_d_cookies(&db_bytes, wal_bytes.as_deref());
                if let Some(best) = rows.into_iter().max_by_key(|r| r.last_access_utc) {
                    chosen = Some(((*path).to_owned(), best));
                    break;
                }
            }
            Err(Error::Denied(_)) => {
                denied_cookie_file = true;
            }
            Err(_) => {}
        }
    }

    let Some((path, row)) = chosen else {
        if denied_cookie_file {
            return Err(CookieDiscoveryError::PermissionDenied(
                "Grant optional Slack Cookies file read access in Plugin Permissions to enable 1-click Instant Push."
                    .into(),
            ));
        }
        return Err(CookieDiscoveryError::NotFound(
            "Could not find an active Slack Desktop 'd' cookie. Make sure Slack Desktop is installed and signed in."
                .into(),
        ));
    };

    // Unencrypted cookie fallback (rare, e.g., Linux without keyring).
    if row.value.starts_with("xoxd-") {
        return Ok(normalize_cookie_d(&row.value));
    }

    if row.encrypted_value.is_empty() {
        return Err(CookieDiscoveryError::DecryptFailed(
            "Slack Desktop 'd' cookie entry was empty.".into(),
        ));
    }

    let is_linux = path.contains("/.config/Slack/");
    if is_linux {
        if let Some(tok) = decrypt_chromium_v10_cookie(&row.encrypted_value, b"peanuts", 1) {
            return Ok(normalize_cookie_d(&tok));
        }
        return Err(CookieDiscoveryError::DecryptFailed(
            "Could not decrypt Linux Slack Desktop cookie (keyring-encrypted v11 cookies require pasting xoxd- manually)."
                .into(),
        ));
    }

    // macOS: retrieve "Slack Safe Storage" password via binary-pinned `/usr/bin/security`.
    let args = vec![
        "find-generic-password".to_owned(),
        "-w".to_owned(),
        "-s".to_owned(),
        "Slack Safe Storage".to_owned(),
    ];
    let out = match host::run_process("security", &args, None) {
        Ok(o) => o,
        Err(Error::Denied(_)) => {
            return Err(CookieDiscoveryError::PermissionDenied(
                "Grant optional `process:security` permission in Plugin Permissions so OpenIDEA can request Slack Safe Storage from macOS Keychain."
                    .into(),
            ));
        }
        Err(e) => {
            return Err(CookieDiscoveryError::KeychainDenied(format!(
                "Could not run macOS Keychain lookup: {e:?}"
            )));
        }
    };

    if out.status != Some(0) {
        let stderr = out.stderr.trim();
        let detail = if stderr.is_empty() {
            "macOS Keychain authorization was cancelled or denied.".to_owned()
        } else {
            format!("macOS Keychain lookup failed: {stderr}")
        };
        return Err(CookieDiscoveryError::KeychainDenied(detail));
    }

    let password = out.stdout.trim().as_bytes();
    if password.is_empty() {
        return Err(CookieDiscoveryError::KeychainDenied(
            "macOS Keychain returned an empty Slack Safe Storage password.".into(),
        ));
    }

    decrypt_chromium_v10_cookie(&row.encrypted_value, password, 1003)
        .map(|tok| normalize_cookie_d(&tok))
        .ok_or_else(|| {
            CookieDiscoveryError::DecryptFailed(
                "Failed to decrypt Slack Desktop 'd' cookie (unexpected cipher version or key)."
                    .into(),
            )
        })
}

// ============================================================================
// Pure-Rust SQLite3 Table B-Tree Leaf Page + WAL Overlay Parser
// ============================================================================

/// Extracts all `.slack.com` `d` cookie rows from raw SQLite3 `Cookies` bytes (plus optional
/// `-wal` bytes if Chromium is running in WAL journal mode).
pub fn extract_slack_d_cookies(db: &[u8], wal: Option<&[u8]>) -> Vec<CookieRow> {
    if db.len() < 100 || &db[..16] != b"SQLite format 3\0" {
        return Vec::new();
    }
    let raw_page_size = u16::from_be_bytes([db[16], db[17]]) as usize;
    let page_size = if raw_page_size == 1 {
        65_536
    } else if raw_page_size >= 512 && raw_page_size.is_power_of_two() {
        raw_page_size
    } else {
        return Vec::new();
    };
    let reserved = db[20] as usize;
    let usable_size = page_size.saturating_sub(reserved);
    if usable_size < 480 {
        return Vec::new();
    }

    let page_count = db.len() / page_size;
    let mut wal_pages: BTreeMap<u32, &[u8]> = BTreeMap::new();
    if let Some(wal_buf) = wal {
        parse_wal_frames(wal_buf, page_size, &mut wal_pages);
    }

    let get_page = |page_no: u32| -> Option<&[u8]> {
        if page_no == 0 {
            return None;
        }
        if let Some(&wpage) = wal_pages.get(&page_no) {
            return Some(wpage);
        }
        let idx = (page_no - 1) as usize;
        let start = idx.checked_mul(page_size)?;
        let end = start.checked_add(page_size)?;
        db.get(start..end)
    };

    let max_page = page_count.max(wal_pages.keys().copied().max().unwrap_or(0) as usize);
    let mut results = Vec::new();

    for page_no in 1..=(max_page as u32) {
        let Some(page) = get_page(page_no) else {
            continue;
        };
        let hdr_off = if page_no == 1 { 100 } else { 0 };
        if page.len() < hdr_off + 8 {
            continue;
        }
        // 0x0d = Table B-Tree Leaf Page.
        if page[hdr_off] != 0x0d {
            continue;
        }
        let cell_count = u16::from_be_bytes([page[hdr_off + 3], page[hdr_off + 4]]) as usize;
        let ptr_start = hdr_off + 8;
        if ptr_start + cell_count * 2 > page.len() {
            continue;
        }
        for i in 0..cell_count {
            let off_pos = ptr_start + i * 2;
            let cell_off = u16::from_be_bytes([page[off_pos], page[off_pos + 1]]) as usize;
            if cell_off >= usable_size {
                continue;
            }
            if let Some(payload) = read_leaf_cell_payload(page, cell_off, usable_size, &get_page)
                && let Some(row) = decode_cookie_record(&payload)
            {
                results.push(row);
            }
        }
    }

    results
}

fn parse_wal_frames<'a>(wal: &'a [u8], page_size: usize, out: &mut BTreeMap<u32, &'a [u8]>) {
    // SQLite WAL header is 32 bytes; magic is 0x377f0682 (little-endian) or 0x377f0683 (big-endian).
    if wal.len() < 32 {
        return;
    }
    let magic = u32::from_be_bytes([wal[0], wal[1], wal[2], wal[3]]);
    if magic != 0x377f_0682 && magic != 0x377f_0683 {
        return;
    }
    let salt1 = &wal[16..20];
    let salt2 = &wal[20..24];
    let frame_size = 24 + page_size;
    let mut pos = 32usize;
    let mut pending: Vec<(u32, &'a [u8])> = Vec::new();
    while pos + frame_size <= wal.len() {
        let fh = &wal[pos..pos + 24];
        if &fh[8..12] != salt1 || &fh[12..16] != salt2 {
            break;
        }
        let page_no = u32::from_be_bytes([fh[0], fh[1], fh[2], fh[3]]);
        let commit_db_pages = u32::from_be_bytes([fh[4], fh[5], fh[6], fh[7]]);
        let page_data = &wal[pos + 24..pos + frame_size];
        if page_no > 0 {
            pending.push((page_no, page_data));
        }
        if commit_db_pages > 0 {
            for (pno, data) in pending.drain(..) {
                out.insert(pno, data);
            }
        }
        pos += frame_size;
    }
}

fn read_sqlite_varint(buf: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let mut val = 0u64;
    for i in 0..9 {
        let b = *buf.get(pos)?;
        pos += 1;
        if i == 8 {
            val = (val << 8) | (b as u64);
            return Some((val, pos));
        }
        val = (val << 7) | ((b & 0x7f) as u64);
        if (b & 0x80) == 0 {
            return Some((val, pos));
        }
    }
    Some((val, pos))
}

fn read_leaf_cell_payload<'a>(
    page: &[u8],
    cell_off: usize,
    usable_size: usize,
    get_page: &impl Fn(u32) -> Option<&'a [u8]>,
) -> Option<Vec<u8>> {
    let (payload_len_u64, pos) = read_sqlite_varint(page, cell_off)?;
    let (_rowid, pos) = read_sqlite_varint(page, pos)?;
    let payload_len = usize::try_from(payload_len_u64).ok()?;
    if payload_len == 0 || payload_len > 256 * 1024 {
        return None;
    }

    // SQLite File Format §1.6: Table B-Tree Leaf Cell overflow calculation.
    let x = usable_size.checked_sub(35)?;
    if payload_len <= x {
        return page.get(pos..pos.checked_add(payload_len)?).map(Vec::from);
    }

    let m = ((usable_size - 12) * 32 / 255).saturating_sub(23);
    let k = m + ((payload_len - m) % (usable_size - 4));
    let local_len = if k <= x { k } else { m };
    let local_end = pos.checked_add(local_len)?;
    let mut out = Vec::with_capacity(payload_len);
    out.extend_from_slice(page.get(pos..local_end)?);

    let ov_ptr_bytes = page.get(local_end..local_end.checked_add(4)?)?;
    let mut next_ov = u32::from_be_bytes([
        ov_ptr_bytes[0],
        ov_ptr_bytes[1],
        ov_ptr_bytes[2],
        ov_ptr_bytes[3],
    ]);
    let mut hops = 0usize;
    while out.len() < payload_len && next_ov != 0 && hops < 128 {
        hops += 1;
        let ov_page = get_page(next_ov)?;
        if ov_page.len() < 4 {
            break;
        }
        next_ov = u32::from_be_bytes([ov_page[0], ov_page[1], ov_page[2], ov_page[3]]);
        let remaining = payload_len - out.len();
        let take = remaining.min(usable_size.saturating_sub(4));
        out.extend_from_slice(ov_page.get(4..4 + take)?);
    }
    (out.len() == payload_len).then_some(out)
}

#[derive(Debug)]
enum SqliteValue<'a> {
    Null,
    Int(i64),
    Float,
    Blob(&'a [u8]),
    Text(&'a str),
}

fn decode_cookie_record(payload: &[u8]) -> Option<CookieRow> {
    let (hdr_len_u64, mut hdr_pos) = read_sqlite_varint(payload, 0)?;
    let hdr_len = usize::try_from(hdr_len_u64).ok()?;
    if hdr_len < hdr_pos || hdr_len > payload.len() {
        return None;
    }

    let mut serial_types = Vec::with_capacity(24);
    while hdr_pos < hdr_len {
        let (st, next) = read_sqlite_varint(payload, hdr_pos)?;
        serial_types.push(st);
        hdr_pos = next;
        if serial_types.len() > 32 {
            return None;
        }
    }
    // Chromium's `cookies` table always has at least 11 columns:
    // 0:creation_utc, 1:host_key, 2:top_frame_site_key (or name in older schemas), ...
    if serial_types.len() < 10 {
        return None;
    }

    let mut val_pos = hdr_len;
    let mut values = Vec::with_capacity(serial_types.len());
    for st in serial_types {
        let val = match st {
            0 => SqliteValue::Null,
            1 => {
                let b = *payload.get(val_pos)? as i8;
                val_pos += 1;
                SqliteValue::Int(b as i64)
            }
            2 => {
                let s = payload.get(val_pos..val_pos + 2)?;
                val_pos += 2;
                SqliteValue::Int(i16::from_be_bytes([s[0], s[1]]) as i64)
            }
            3 => {
                let s = payload.get(val_pos..val_pos + 3)?;
                val_pos += 3;
                let sign = if s[0] & 0x80 != 0 { 0xff } else { 0x00 };
                SqliteValue::Int(i32::from_be_bytes([sign, s[0], s[1], s[2]]) as i64)
            }
            4 => {
                let s = payload.get(val_pos..val_pos + 4)?;
                val_pos += 4;
                SqliteValue::Int(i32::from_be_bytes([s[0], s[1], s[2], s[3]]) as i64)
            }
            5 => {
                let s = payload.get(val_pos..val_pos + 6)?;
                val_pos += 6;
                let sign = if s[0] & 0x80 != 0 { 0xff } else { 0x00 };
                SqliteValue::Int(i64::from_be_bytes([
                    sign, sign, s[0], s[1], s[2], s[3], s[4], s[5],
                ]))
            }
            6 => {
                let s = payload.get(val_pos..val_pos + 8)?;
                val_pos += 8;
                SqliteValue::Int(i64::from_be_bytes([
                    s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
                ]))
            }
            7 => {
                payload.get(val_pos..val_pos + 8)?;
                val_pos += 8;
                SqliteValue::Float
            }
            8 => SqliteValue::Int(0),
            9 => SqliteValue::Int(1),
            n if n >= 12 && n % 2 == 0 => {
                let len = usize::try_from((n - 12) / 2).ok()?;
                let s = payload.get(val_pos..val_pos.checked_add(len)?)?;
                val_pos += len;
                SqliteValue::Blob(s)
            }
            n if n >= 13 && n % 2 == 1 => {
                let len = usize::try_from((n - 13) / 2).ok()?;
                let s = payload.get(val_pos..val_pos.checked_add(len)?)?;
                val_pos += len;
                let text = std::str::from_utf8(s).unwrap_or("");
                SqliteValue::Text(text)
            }
            _ => return None,
        };
        values.push(val);
    }

    // Modern Chromium (Electron 20+): [0:creation_utc, 1:host_key, 2:top_frame_site_key, 3:name, 4:value, 5:encrypted_value, ..., 10:last_access_utc]
    // Older Chromium (without top_frame_site_key): [0:creation_utc, 1:host_key, 2:name, 3:value, 4:encrypted_value, ..., 9:last_access_utc]
    let host_key = match values.get(1) {
        Some(SqliteValue::Text(h)) if h.ends_with("slack.com") => (*h).to_owned(),
        _ => return None,
    };

    let (name_idx, val_idx, enc_idx, access_idx) = match values.get(3) {
        Some(SqliteValue::Text("d")) => (3, 4, 5, 10),
        _ => match values.get(2) {
            Some(SqliteValue::Text("d")) => (2, 3, 4, 9),
            _ => return None,
        },
    };

    let name = match values.get(name_idx) {
        Some(SqliteValue::Text(n)) if *n == "d" => (*n).to_owned(),
        _ => return None,
    };
    let value = match values.get(val_idx) {
        Some(SqliteValue::Text(v)) => (*v).to_owned(),
        _ => String::new(),
    };
    let encrypted_value = match values.get(enc_idx) {
        Some(SqliteValue::Blob(b)) => b.to_vec(),
        _ => Vec::new(),
    };
    let last_access_utc = match values.get(access_idx) {
        Some(SqliteValue::Int(ts)) => *ts,
        _ => 0,
    };

    Some(CookieRow {
        host_key,
        name,
        value,
        encrypted_value,
        last_access_utc,
    })
}

// ============================================================================
// Pure-Rust Chromium v10 Cookie Decryption (PBKDF2-HMAC-SHA1 + AES-128-CBC)
// ============================================================================

/// Decrypts a Chromium `v10` AES-128-CBC encrypted Slack `d` cookie and extracts `xoxd-...`.
pub fn decrypt_chromium_v10_cookie(
    encrypted: &[u8],
    password: &[u8],
    iterations: u32,
) -> Option<String> {
    let ciphertext = encrypted.strip_prefix(b"v10")?;
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return None;
    }
    let key = pbkdf2_hmac_sha1_16(password, b"saltysalt", iterations);
    let iv = [b' '; 16];
    let plaintext = aes128_cbc_decrypt(&key, &iv, ciphertext)?;
    extract_xoxd_token(&plaintext)
}

fn extract_xoxd_token(buf: &[u8]) -> Option<String> {
    let start = buf.windows(5).position(|w| w == b"xoxd-")?;
    let mut end = start + 5;
    while end < buf.len() {
        let b = buf[end];
        if b.is_ascii_alphanumeric() || matches!(b, b'%' | b'_' | b'+' | b'/' | b'=' | b'-') {
            end += 1;
        } else {
            break;
        }
    }
    if end - start < 20 {
        return None;
    }
    std::str::from_utf8(&buf[start..end])
        .ok()
        .map(str::to_owned)
}

/// FIPS 180-4 SHA-1.
pub fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xefcd_ab89;
    let mut h2: u32 = 0x98ba_dcfe;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xc3d2_e1f0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in msg.as_chunks::<64>().0 {
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc_u32),
                _ => (b ^ c ^ d, 0xca62_c1d6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let digest = sha1_digest(key);
        k[..20].copy_from_slice(&digest);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Vec::with_capacity(64 + data.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(data);
    let inner_hash = sha1_digest(&inner);

    let mut outer = [0u8; 84];
    outer[..64].copy_from_slice(&opad);
    outer[64..84].copy_from_slice(&inner_hash);
    sha1_digest(&outer)
}

/// RFC 2898 PBKDF2-HMAC-SHA1 deriving a 16-byte AES-128 key (1 block, `INT_32_BE(1)`).
pub fn pbkdf2_hmac_sha1_16(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 16] {
    let mut salt_block = Vec::with_capacity(salt.len() + 4);
    salt_block.extend_from_slice(salt);
    salt_block.extend_from_slice(&1u32.to_be_bytes());

    let mut u = hmac_sha1(password, &salt_block);
    let mut acc = u;
    for _ in 1..iterations {
        u = hmac_sha1(password, &u);
        for (a, &b) in acc.iter_mut().zip(u.iter()) {
            *a ^= b;
        }
    }
    let mut key = [0u8; 16];
    key.copy_from_slice(&acc[..16]);
    key
}

// FIPS 197 AES-128 S-box & Inverse S-box.
const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];

const RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    p
}

fn aes128_expand_key(key: &[u8; 16]) -> [[u8; 16]; 11] {
    let mut rk = [[0u8; 16]; 11];
    rk[0] = *key;
    for r in 1..=10 {
        let prev = rk[r - 1];
        let mut next = [0u8; 16];
        // RotWord + SubWord + Rcon on last column of previous round key.
        next[0] = prev[0] ^ SBOX[prev[13] as usize] ^ RCON[r - 1];
        next[1] = prev[1] ^ SBOX[prev[14] as usize];
        next[2] = prev[2] ^ SBOX[prev[15] as usize];
        next[3] = prev[3] ^ SBOX[prev[12] as usize];
        for i in 4..16 {
            next[i] = prev[i] ^ next[i - 4];
        }
        rk[r] = next;
    }
    rk
}

fn add_round_key(state: &mut [u8; 16], rk: &[u8; 16]) {
    for (s, &k) in state.iter_mut().zip(rk.iter()) {
        *s ^= k;
    }
}

fn inv_shift_rows(s: &mut [u8; 16]) {
    let t = *s;
    // Row 1: shift right by 1
    s[1] = t[13];
    s[5] = t[1];
    s[9] = t[5];
    s[13] = t[9];
    // Row 2: shift right by 2
    s[2] = t[10];
    s[6] = t[14];
    s[10] = t[2];
    s[14] = t[6];
    // Row 3: shift right by 3
    s[3] = t[7];
    s[7] = t[11];
    s[11] = t[15];
    s[15] = t[3];
}

fn inv_mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let i = c * 4;
        let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
        s[i] = gf_mul(a0, 14) ^ gf_mul(a1, 11) ^ gf_mul(a2, 13) ^ gf_mul(a3, 9);
        s[i + 1] = gf_mul(a0, 9) ^ gf_mul(a1, 14) ^ gf_mul(a2, 11) ^ gf_mul(a3, 13);
        s[i + 2] = gf_mul(a0, 13) ^ gf_mul(a1, 9) ^ gf_mul(a2, 14) ^ gf_mul(a3, 11);
        s[i + 3] = gf_mul(a0, 11) ^ gf_mul(a1, 13) ^ gf_mul(a2, 9) ^ gf_mul(a3, 14);
    }
}

pub fn aes128_decrypt_block(rk: &[[u8; 16]; 11], block: &[u8; 16]) -> [u8; 16] {
    let mut s = *block;
    add_round_key(&mut s, &rk[10]);
    for r in (1..10).rev() {
        inv_shift_rows(&mut s);
        for b in &mut s {
            *b = INV_SBOX[*b as usize];
        }
        add_round_key(&mut s, &rk[r]);
        inv_mix_columns(&mut s);
    }
    inv_shift_rows(&mut s);
    for b in &mut s {
        *b = INV_SBOX[*b as usize];
    }
    add_round_key(&mut s, &rk[0]);
    s
}

/// Decrypts AES-128-CBC with PKCS#7 unpadding.
pub fn aes128_cbc_decrypt(key: &[u8; 16], iv: &[u8; 16], ciphertext: &[u8]) -> Option<Vec<u8>> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return None;
    }
    let rk = aes128_expand_key(key);
    let mut prev = *iv;
    let mut out = Vec::with_capacity(ciphertext.len());
    for blk in ciphertext.as_chunks::<16>().0 {
        let mut dec = aes128_decrypt_block(&rk, blk);
        for (d, &p) in dec.iter_mut().zip(prev.iter()) {
            *d ^= p;
        }
        out.extend_from_slice(&dec);
        prev = *blk;
    }
    // Validate and remove PKCS#7 padding (1..=16 bytes).
    let pad = *out.last()? as usize;
    if pad == 0 || pad > 16 || pad > out.len() {
        return None;
    }
    if !out[out.len() - pad..].iter().all(|&b| b as usize == pad) {
        return None;
    }
    out.truncate(out.len() - pad);
    Some(out)
}

/// Builds a valid Chromium `v10` encrypted cookie blob (used by unit & integration tests).
pub fn encrypt_chromium_v10_cookie_for_test(
    plaintext: &[u8],
    password: &[u8],
    iterations: u32,
) -> Vec<u8> {
    let key = pbkdf2_hmac_sha1_16(password, b"saltysalt", iterations);
    let rk = aes128_expand_key(&key);
    let iv = [b' '; 16];

    let pad_len = 16 - (plaintext.len() % 16);
    let mut padded = Vec::with_capacity(plaintext.len() + pad_len);
    padded.extend_from_slice(plaintext);
    padded.resize(plaintext.len() + pad_len, pad_len as u8);

    let mut out = Vec::with_capacity(3 + padded.len());
    out.extend_from_slice(b"v10");
    let mut prev = iv;
    for chunk in padded.as_chunks::<16>().0 {
        let mut s = [0u8; 16];
        for i in 0..16 {
            s[i] = chunk[i] ^ prev[i];
        }
        add_round_key(&mut s, &rk[0]);
        for rk_round in &rk[1..10] {
            for b in &mut s {
                *b = SBOX[*b as usize];
            }
            let t = s;
            s[1] = t[5];
            s[5] = t[9];
            s[9] = t[13];
            s[13] = t[1];
            s[2] = t[10];
            s[6] = t[14];
            s[10] = t[2];
            s[14] = t[6];
            s[3] = t[15];
            s[7] = t[3];
            s[11] = t[7];
            s[15] = t[11];
            for c in 0..4 {
                let i = c * 4;
                let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
                s[i] = gf_mul(a0, 2) ^ gf_mul(a1, 3) ^ a2 ^ a3;
                s[i + 1] = a0 ^ gf_mul(a1, 2) ^ gf_mul(a2, 3) ^ a3;
                s[i + 2] = a0 ^ a1 ^ gf_mul(a2, 2) ^ gf_mul(a3, 3);
                s[i + 3] = gf_mul(a0, 3) ^ a1 ^ a2 ^ gf_mul(a3, 2);
            }
            add_round_key(&mut s, rk_round);
        }
        for b in &mut s {
            *b = SBOX[*b as usize];
        }
        let t = s;
        s[1] = t[5];
        s[5] = t[9];
        s[9] = t[13];
        s[13] = t[1];
        s[2] = t[10];
        s[6] = t[14];
        s[10] = t[2];
        s[14] = t[6];
        s[3] = t[15];
        s[7] = t[3];
        s[11] = t[7];
        s[15] = t[11];
        add_round_key(&mut s, &rk[10]);
        out.extend_from_slice(&s);
        prev = s;
    }
    out
}

/// Builds a minimal valid SQLite3 database containing the provided Chromium `cookies` rows
/// (used by unit & integration tests).
pub fn build_test_cookies_sqlite(rows: &[CookieRow]) -> Vec<u8> {
    fn encode_sqlite_varint(mut v: u64, out: &mut Vec<u8>) {
        let mut buf = [0u8; 9];
        let mut n = 0usize;
        loop {
            buf[n] = (v & 0x7f) as u8;
            v >>= 7;
            n += 1;
            if v == 0 || n == 9 {
                break;
            }
        }
        for i in (0..n).rev() {
            let mut b = buf[i];
            if i != 0 {
                b |= 0x80;
            }
            out.push(b);
        }
    }

    let page_size = 4096usize;
    let mut db = vec![0u8; page_size * 2];
    // Page 1: SQLite3 100-byte header.
    db[..16].copy_from_slice(b"SQLite format 3\0");
    db[16..18].copy_from_slice(&(page_size as u16).to_be_bytes());
    db[18] = 1;
    db[19] = 1;
    db[20] = 0; // reserved bytes
    db[21] = 64;
    db[22] = 32;
    db[23] = 32;
    db[28..32].copy_from_slice(&2u32.to_be_bytes());

    // Page 2: Table B-Tree Leaf Page (`0x0d`) holding the cookie records.
    let p2 = &mut db[page_size..page_size * 2];
    p2[0] = 0x0d;
    p2[3..5].copy_from_slice(&(rows.len() as u16).to_be_bytes());

    let mut content_end = page_size;
    for (idx, row) in rows.iter().enumerate() {
        // Build record matching modern Chromium schema (cols 0..=10).
        let mut hdr = Vec::new();
        let mut body = Vec::new();
        // 0: creation_utc = 0
        encode_sqlite_varint(8, &mut hdr);
        // 1: host_key
        encode_sqlite_varint(13 + 2 * (row.host_key.len() as u64), &mut hdr);
        body.extend_from_slice(row.host_key.as_bytes());
        // 2: top_frame_site_key = ""
        encode_sqlite_varint(13, &mut hdr);
        // 3: name
        encode_sqlite_varint(13 + 2 * (row.name.len() as u64), &mut hdr);
        body.extend_from_slice(row.name.as_bytes());
        // 4: value
        encode_sqlite_varint(13 + 2 * (row.value.len() as u64), &mut hdr);
        body.extend_from_slice(row.value.as_bytes());
        // 5: encrypted_value
        encode_sqlite_varint(12 + 2 * (row.encrypted_value.len() as u64), &mut hdr);
        body.extend_from_slice(&row.encrypted_value);
        // 6: path = "/"
        encode_sqlite_varint(15, &mut hdr);
        body.push(b'/');
        // 7..=9: expires_utc, is_secure, is_httponly
        encode_sqlite_varint(8, &mut hdr);
        encode_sqlite_varint(9, &mut hdr);
        encode_sqlite_varint(9, &mut hdr);
        // 10: last_access_utc (8-byte signed BE int, serial type 6)
        encode_sqlite_varint(6, &mut hdr);
        body.extend_from_slice(&row.last_access_utc.to_be_bytes());

        let mut hdr_len_bytes = Vec::new();
        let total_hdr = hdr.len() + 1;
        encode_sqlite_varint(total_hdr as u64, &mut hdr_len_bytes);
        // Adjust if header length varint itself takes >1 byte.
        if hdr_len_bytes.len() != 1 {
            let adjusted = hdr.len() + hdr_len_bytes.len();
            hdr_len_bytes.clear();
            encode_sqlite_varint(adjusted as u64, &mut hdr_len_bytes);
        }

        let mut record = Vec::with_capacity(hdr_len_bytes.len() + hdr.len() + body.len());
        record.extend_from_slice(&hdr_len_bytes);
        record.extend_from_slice(&hdr);
        record.extend_from_slice(&body);

        let mut cell = Vec::new();
        encode_sqlite_varint(record.len() as u64, &mut cell);
        encode_sqlite_varint((idx + 1) as u64, &mut cell);
        cell.extend_from_slice(&record);

        content_end -= cell.len();
        p2[content_end..content_end + cell.len()].copy_from_slice(&cell);
        let ptr_pos = 8 + idx * 2;
        p2[ptr_pos..ptr_pos + 2].copy_from_slice(&(content_end as u16).to_be_bytes());
    }
    p2[5..7].copy_from_slice(&(content_end as u16).to_be_bytes());
    db
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha1_matches_fips_180_4_vector() {
        assert_eq!(
            hex(&sha1_digest(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }

    #[test]
    fn pbkdf2_hmac_sha1_matches_rfc_6070_vectors() {
        // RFC 6070 test vector 1 (c = 1, dkLen = 20 -> first 16 bytes)
        assert_eq!(
            hex(&pbkdf2_hmac_sha1_16(b"password", b"salt", 1)),
            "0c60c80f961f0e71f3a9b524af601206"
        );
        // RFC 6070 test vector 2 (c = 2)
        assert_eq!(
            hex(&pbkdf2_hmac_sha1_16(b"password", b"salt", 2)),
            "ea6c014dc72d6f8ccd1ed92ace1d41f0"
        );
        // RFC 6070 test vector 3 (c = 4096)
        assert_eq!(
            hex(&pbkdf2_hmac_sha1_16(b"password", b"salt", 4096)),
            "4b007901b765489abead49d926f721d0"
        );
    }

    #[test]
    fn aes128_decrypt_matches_nist_fips_197_vector() {
        let key = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
            0x0e, 0x0f,
        ];
        let expected_pt = [
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
            0xee, 0xff,
        ];
        let ct = [
            0x69, 0xc4, 0xe0, 0xd8, 0x6a, 0x7b, 0x04, 0x30, 0xd8, 0xcd, 0xb7, 0x80, 0x70, 0xb4,
            0xc5, 0x5a,
        ];
        let rk = aes128_expand_key(&key);
        assert_eq!(aes128_decrypt_block(&rk, &ct), expected_pt);
    }

    #[test]
    fn decrypts_chromium_130_v10_cookie_with_32byte_domain_hash_prefix_from_sqlite() {
        let password = b"mock-slack-safe-storage-secret";
        let expected_d = ["xoxd", "AbC123%2Fdef%2Bghi%3D%3D_newest_session_9999"].join("-");
        let stale_d = ["xoxd", "stale_older_session_0000000000000000"].join("-");

        // Simulate Chromium 130+ (Electron 33+) 32-byte SHA-256 host_key prefix before cookie bytes.
        let mut pt_newest = vec![0xa5u8; 32];
        pt_newest.extend_from_slice(expected_d.as_bytes());
        let enc_newest = encrypt_chromium_v10_cookie_for_test(&pt_newest, password, 1003);
        let enc_stale = encrypt_chromium_v10_cookie_for_test(stale_d.as_bytes(), password, 1003);

        let db = build_test_cookies_sqlite(&[
            CookieRow {
                host_key: ".other.com".into(),
                name: "d".into(),
                value: String::new(),
                encrypted_value: enc_stale.clone(),
                last_access_utc: 99_999,
            },
            CookieRow {
                host_key: ".slack.com".into(),
                name: "d".into(),
                value: String::new(),
                encrypted_value: enc_stale,
                last_access_utc: 100,
            },
            CookieRow {
                host_key: ".slack.com".into(),
                name: "d".into(),
                value: String::new(),
                encrypted_value: enc_newest,
                last_access_utc: 500,
            },
        ]);

        let rows = extract_slack_d_cookies(&db, None);
        assert_eq!(rows.len(), 2);
        let newest = rows.into_iter().max_by_key(|r| r.last_access_utc).unwrap();
        assert_eq!(newest.last_access_utc, 500);
        let decrypted = decrypt_chromium_v10_cookie(&newest.encrypted_value, password, 1003);
        assert_eq!(decrypted.as_deref(), Some(expected_d.as_str()));
    }
}
