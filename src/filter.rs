/// Sender allowlist for prompt injection protection.
///
/// Controls which email senders can push messages into your Claude Code session.
/// Without an allowlist, anyone who can email you could inject text into Claude's context.
///
/// Entries can be:
/// - `"*"` — allow all senders (disables filtering)
/// - Exact email: `"alice@example.com"`
/// - Domain wildcard: `"@example.com"` (matches any sender at that domain)
///
/// Matching is case-insensitive.
#[derive(Debug, Clone)]
pub struct SenderAllowlist {
    allow_all: bool,
    emails: Vec<String>,
    domains: Vec<String>,
}

impl SenderAllowlist {
    /// Build from a list of entries (from TOML config).
    ///
    /// Each entry is either `"*"` (allow all), an exact email (`alice@example.com`),
    /// or a domain wildcard (`@example.com`).
    pub fn from_list(entries: &[String]) -> Self {
        let mut emails = Vec::new();
        let mut domains = Vec::new();
        let mut allow_all = false;

        for entry in entries {
            let entry = entry.trim().to_lowercase();
            if entry.is_empty() {
                continue;
            }
            if entry == "*" {
                allow_all = true;
            } else if entry.starts_with('@') {
                domains.push(entry);
            } else {
                emails.push(entry);
            }
        }

        Self {
            allow_all,
            emails,
            domains,
        }
    }

    /// Returns true if no entries have been configured.
    pub fn is_empty(&self) -> bool {
        !self.allow_all && self.emails.is_empty() && self.domains.is_empty()
    }

    /// Check if a sender address is allowed.
    ///
    /// The `from` string can be in any of these formats:
    /// - `alice@example.com`
    /// - `Alice <alice@example.com>`
    /// - `"Alice Smith" <alice@example.com>`
    pub fn is_allowed(&self, from: &str) -> bool {
        if self.allow_all {
            return true;
        }

        let addr = extract_email(from).to_lowercase();

        if self.emails.iter().any(|e| *e == addr) {
            return true;
        }

        if let Some(at_pos) = addr.rfind('@') {
            let domain = &addr[at_pos..];
            if self.domains.iter().any(|d| *d == domain) {
                return true;
            }
        }

        false
    }
}

impl std::fmt::Display for SenderAllowlist {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.allow_all {
            return write!(f, "* (all senders)");
        }
        let entries: Vec<&str> = self
            .emails
            .iter()
            .map(|s| s.as_str())
            .chain(self.domains.iter().map(|s| s.as_str()))
            .collect();
        if entries.is_empty() {
            write!(f, "(empty)")
        } else {
            write!(f, "{}", entries.join(", "))
        }
    }
}

/// Extract the bare email address from a From header value.
fn extract_email(from: &str) -> &str {
    if let Some(start) = from.rfind('<') {
        if let Some(end) = from[start..].find('>') {
            return &from[start + 1..start + end];
        }
    }
    from.trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn al(entries: &[&str]) -> SenderAllowlist {
        SenderAllowlist::from_list(&entries.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn from_list_mixed_entries() {
        let a = al(&["alice@example.com", "@trusted.org", "Bob@Corp.com"]);
        assert_eq!(a.emails, vec!["alice@example.com", "bob@corp.com"]);
        assert_eq!(a.domains, vec!["@trusted.org"]);
        assert!(!a.allow_all);
    }

    #[test]
    fn from_list_empty() {
        let a = SenderAllowlist::from_list(&[]);
        assert!(a.is_empty());
    }

    #[test]
    fn wildcard_allows_all() {
        let a = al(&["*"]);
        assert!(!a.is_empty());
        assert!(a.is_allowed("anyone@anywhere.com"));
    }

    #[test]
    fn exact_email_match() {
        let a = al(&["alice@example.com"]);
        assert!(a.is_allowed("alice@example.com"));
        assert!(!a.is_allowed("bob@example.com"));
    }

    #[test]
    fn case_insensitive_match() {
        let a = al(&["Alice@Example.COM"]);
        assert!(a.is_allowed("alice@example.com"));
        assert!(a.is_allowed("ALICE@EXAMPLE.COM"));
    }

    #[test]
    fn domain_match() {
        let a = al(&["@example.com"]);
        assert!(a.is_allowed("alice@example.com"));
        assert!(a.is_allowed("bob@example.com"));
        assert!(!a.is_allowed("alice@other.com"));
    }

    #[test]
    fn domain_case_insensitive() {
        let a = al(&["@Example.COM"]);
        assert!(a.is_allowed("alice@example.com"));
    }

    #[test]
    fn display_name_format() {
        let a = al(&["alice@example.com"]);
        assert!(a.is_allowed("Alice Smith <alice@example.com>"));
        assert!(a.is_allowed("\"Alice\" <alice@example.com>"));
    }

    #[test]
    fn domain_with_display_name() {
        let a = al(&["@example.com"]);
        assert!(a.is_allowed("Alice <alice@example.com>"));
        assert!(!a.is_allowed("Alice <alice@other.com>"));
    }

    #[test]
    fn empty_allowlist_blocks_all() {
        let a = SenderAllowlist::from_list(&[]);
        assert!(!a.is_allowed("anyone@example.com"));
    }

    #[test]
    fn multiple_domains_and_emails() {
        let a = al(&["admin@corp.com", "@trusted.org", "@internal.dev"]);
        assert!(a.is_allowed("admin@corp.com"));
        assert!(a.is_allowed("anyone@trusted.org"));
        assert!(a.is_allowed("dev@internal.dev"));
        assert!(!a.is_allowed("random@corp.com"));
        assert!(!a.is_allowed("hacker@evil.com"));
    }

    #[test]
    fn extract_email_bare() {
        assert_eq!(extract_email("alice@example.com"), "alice@example.com");
    }

    #[test]
    fn extract_email_angle_brackets() {
        assert_eq!(
            extract_email("Alice <alice@example.com>"),
            "alice@example.com"
        );
    }

    #[test]
    fn extract_email_quoted_name() {
        assert_eq!(
            extract_email("\"Alice Smith\" <alice@example.com>"),
            "alice@example.com"
        );
    }
}
