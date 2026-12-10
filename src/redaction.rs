//! Local secret scanner and redactor used before posting code snippets from
//! OpenIDEA to Slack ("Share Selection to Slack"). Runs entirely inside Wasm
//! without external calls so credentials never leave the developer's machine.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretFinding {
    pub kind: &'static str,
    pub line: usize,
    pub preview: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedactionReport {
    pub findings: Vec<SecretFinding>,
    pub redacted_text: String,
}

impl RedactionReport {
    pub fn has_secrets(&self) -> bool {
        !self.findings.is_empty()
    }
}

/// Scans `text` for common tokens, keys, and credential assignments, returning
/// both the findings list and a safely redacted version of `text`.
pub fn scan_and_redact(text: &str) -> RedactionReport {
    let mut findings = Vec::new();
    let mut out_lines = Vec::new();
    let mut in_pem_block = false;

    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;

        if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
            in_pem_block = true;
            findings.push(SecretFinding {
                kind: "Private Key (PEM)",
                line: line_no,
                preview: "-----BEGIN ... PRIVATE KEY-----".into(),
            });
            out_lines.push("[REDACTED PRIVATE KEY]".to_owned());
            continue;
        }
        if in_pem_block {
            if line.contains("-----END ") && line.contains("PRIVATE KEY-----") {
                in_pem_block = false;
            }
            continue;
        }

        let mut working = line.to_owned();

        // 1. Prefix-based tokens (Slack, GitHub, AWS, OpenAI/Anthropic, Stripe, Google).
        const PREFIX_RULES: &[(&str, &str, usize)] = &[
            ("xoxb-", "Slack Bot Token", 16),
            ("xoxp-", "Slack User Token", 16),
            ("xoxa-", "Slack Access Token", 16),
            ("xapp-", "Slack App Token", 16),
            ("ghp_", "GitHub Personal Access Token", 20),
            ("gho_", "GitHub OAuth Token", 20),
            ("ghs_", "GitHub Server Token", 20),
            ("github_pat_", "GitHub Fine-Grained PAT", 24),
            ("AKIA", "AWS Access Key ID", 20),
            ("ASIA", "AWS Temporary Key ID", 20),
            ("sk-ant-", "Anthropic API Key", 20),
            ("sk-proj-", "OpenAI API Key", 20),
            ("sk-live-", "Stripe Live Secret Key", 18),
            ("AIza", "Google API Key", 25),
        ];

        for &(prefix, kind, min_len) in PREFIX_RULES {
            working = redact_prefixed(&working, prefix, kind, min_len, line_no, &mut findings);
        }

        // 2. Bearer authorization headers.
        working = redact_bearer(&working, line_no, &mut findings);

        // 3. Generic key=value / key: value credential assignments.
        working = redact_key_value(&working, line_no, &mut findings);

        out_lines.push(working);
    }

    let mut redacted_text = out_lines.join("\n");
    if text.ends_with('\n') && !redacted_text.ends_with('\n') {
        redacted_text.push('\n');
    }
    RedactionReport {
        findings,
        redacted_text,
    }
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=')
}

fn redact_prefixed(
    line: &str,
    prefix: &str,
    kind: &'static str,
    min_len: usize,
    line_no: usize,
    findings: &mut Vec<SecretFinding>,
) -> String {
    let mut result = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find(prefix) {
        let before_ok = pos == 0 || !rest.as_bytes()[pos - 1].is_ascii_alphanumeric();
        result.push_str(&rest[..pos]);
        let candidate = &rest[pos..];
        let tok_len = candidate.bytes().take_while(|&b| is_token_char(b)).count();
        let valid_aws = if prefix == "AKIA" || prefix == "ASIA" {
            tok_len == 20
                && candidate[4..20]
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        } else {
            tok_len >= min_len
        };
        if before_ok && valid_aws {
            let preview_end = prefix.len().min(tok_len);
            findings.push(SecretFinding {
                kind,
                line: line_no,
                preview: format!("{}***", &candidate[..preview_end]),
            });
            result.push_str(&format!("[REDACTED:{kind}]"));
            rest = &candidate[tok_len..];
        } else {
            result.push_str(prefix);
            rest = &candidate[prefix.len()..];
        }
    }
    result.push_str(rest);
    result
}

fn redact_bearer(line: &str, line_no: usize, findings: &mut Vec<SecretFinding>) -> String {
    let lower = line.to_ascii_lowercase();
    let Some(pos) = lower.find("bearer ") else {
        return line.to_owned();
    };
    let token_start = pos + "bearer ".len();
    let after = &line[token_start..];
    let tok_len = after.bytes().take_while(|&b| is_token_char(b)).count();
    let token = &after[..tok_len];
    if tok_len < 16 || token.contains("{{secret:") || token.starts_with("[REDACTED") {
        return line.to_owned();
    }
    findings.push(SecretFinding {
        kind: "Bearer Token",
        line: line_no,
        preview: "Bearer ***".into(),
    });
    format!(
        "{}Bearer [REDACTED:Bearer Token]{}",
        &line[..pos],
        &after[tok_len..]
    )
}

fn redact_key_value(line: &str, line_no: usize, findings: &mut Vec<SecretFinding>) -> String {
    let lower = line.to_ascii_lowercase();
    const SENSITIVE_KEYS: &[&str] = &[
        "api_key",
        "apikey",
        "secret_key",
        "client_secret",
        "access_token",
        "auth_token",
        "private_key",
        "db_password",
        "password",
    ];
    for &key in SENSITIVE_KEYS {
        let Some(kpos) = lower.find(key) else {
            continue;
        };
        let after_key = &line[kpos + key.len()..];
        let trimmed = after_key.trim_start_matches([' ', '\t', '"', '\'']);
        let Some(after_sep) = trimmed
            .strip_prefix('=')
            .or_else(|| trimmed.strip_prefix(':'))
        else {
            continue;
        };
        let sep_offset = line.len() - after_sep.len();
        let val_ws = after_sep.len() - after_sep.trim_start().len();
        let val_raw = &after_sep[val_ws..];
        let quote = val_raw.bytes().next().filter(|&b| b == b'"' || b == b'\'');
        let inner = if quote.is_some() {
            &val_raw[1..]
        } else {
            val_raw
        };
        let val_len = if let Some(q) = quote {
            inner.bytes().take_while(|&b| b != q).count()
        } else {
            inner
                .bytes()
                .take_while(|&b| !b.is_ascii_whitespace() && !matches!(b, b',' | b';' | b')'))
                .count()
        };
        let val = &inner[..val_len];
        // Ignore placeholders, env lookups, code expressions, already redacted, or trivial values.
        if val.len() < 8
            || val.starts_with('$')
            || val.starts_with("{{")
            || val.starts_with("[REDACTED")
            || (quote.is_none() && (val.contains('(') || val.contains("::") || val.contains("env")))
            || val.contains("example")
            || val.contains("placeholder")
            || val.contains("changeme")
            || val.contains("env.")
        {
            continue;
        }
        findings.push(SecretFinding {
            kind: "Credential Assignment",
            line: line_no,
            preview: format!("{key}=***"),
        });
        let value_start = sep_offset + val_ws + usize::from(quote.is_some());
        let value_end = value_start + val_len;
        return format!(
            "{}[REDACTED:Credential]{}",
            &line[..value_start],
            &line[value_end..]
        );
    }
    line.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_redacts_tokens_keys_bearer_and_pem() {
        let fake_slack = ["xoxb", "123456789012", "1234567890123", "abcdefGHIJKLMNOP"].join("-");
        let fake_gh = ["ghp", "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890"].join("_");
        let fake_aws = ["AKIA", "IOSFODNN7EXAMPLE"].join("");
        let sample = format!(
            "const SLACK = \"{fake_slack}\";\n\
             const GH = \"{fake_gh}\";\n\
             const AWS = \"{fake_aws}\";\n\
             Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.abc.def\n\
             db_password = \"s3cr3tP@ssw0rd!\"\n\
             -----BEGIN RSA PRIVATE KEY-----\n\
             MIIEpAIBAAKCAQEA0Z3VS5JJcds3xfn/ygWyF8PbnGy0AHB7\n\
             -----END RSA PRIVATE KEY-----\n\
             let safe = \"{{{{secret:slack_user_token}}}}\";\n"
        );
        let report = scan_and_redact(&sample);
        assert!(report.has_secrets());
        assert_eq!(report.findings.len(), 6, "{:?}", report.findings);
        assert!(!report.redacted_text.contains(&fake_slack));
        assert!(!report.redacted_text.contains(&fake_gh));
        assert!(!report.redacted_text.contains(&fake_aws));
        assert!(!report.redacted_text.contains("eyJhbGciOiJIUzI1Ni"));
        assert!(!report.redacted_text.contains("s3cr3tP@ssw0rd!"));
        assert!(!report.redacted_text.contains("MIIEpAIBAAKCAQEA"));
        // Host secret placeholders must remain untouched.
        assert!(report.redacted_text.contains("{{secret:slack_user_token}}"));
    }

    #[test]
    fn clean_code_reports_no_secrets() {
        let code = "fn add(a: i32, b: i32) -> i32 {\n    let password = std::env::var(\"PW\").unwrap();\n    a + b\n}\n";
        let report = scan_and_redact(code);
        assert!(!report.has_secrets(), "{:?}", report.findings);
        assert_eq!(report.redacted_text, code);
    }
}
