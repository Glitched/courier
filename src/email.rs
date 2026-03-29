use chrono::{DateTime, Utc};

/// A parsed email with the fields needed for channel notifications.
pub struct ParsedEmail {
    /// Sender in `Name <email>` or `email` format.
    pub from: String,
    /// Email subject line.
    pub subject: String,
    /// RFC 2822 Message-ID header.
    pub message_id: String,
    /// Parsed date, if present and valid.
    pub date: Option<DateTime<Utc>>,
    /// Plain text body (or HTML with tags stripped).
    pub body_text: String,
}

impl ParsedEmail {
    /// Parse a raw RFC 2822 email into a `ParsedEmail`.
    pub fn parse(raw: &[u8]) -> anyhow::Result<Self> {
        let message = mail_parser::MessageParser::default()
            .parse(raw)
            .ok_or_else(|| anyhow::anyhow!("failed to parse email"))?;

        let from = message
            .from()
            .and_then(|addr| {
                addr.first().map(|a| match (&a.name, &a.address) {
                    (Some(name), Some(addr)) => format!("{name} <{addr}>"),
                    (None, Some(addr)) => addr.to_string(),
                    _ => "unknown".into(),
                })
            })
            .unwrap_or_else(|| "unknown".into());

        let subject = message.subject().unwrap_or("(no subject)").to_string();

        let message_id = message.message_id().unwrap_or("").to_string();

        let body_text = message
            .body_text(0)
            .map(|s| s.to_string())
            .or_else(|| message.body_html(0).map(|h| strip_html_tags(&h)))
            .unwrap_or_default();

        let date = message.date().and_then(|d| {
            chrono::NaiveDate::from_ymd_opt(d.year as i32, d.month as u32, d.day as u32)
                .and_then(|date| date.and_hms_opt(d.hour as u32, d.minute as u32, d.second as u32))
                .map(|naive| naive.and_utc())
        });

        Ok(Self {
            from,
            subject,
            message_id,
            date,
            body_text,
        })
    }

    /// Format the email for the channel notification body.
    pub fn formatted_content(&self) -> String {
        format!(
            "From: {}\nSubject: {}\n\n{}",
            self.from, self.subject, self.body_text
        )
    }

    /// Return the date as an ISO 8601 string, or empty if not available.
    pub fn date_iso8601(&self) -> String {
        self.date.map(|d| d.to_rfc3339()).unwrap_or_default()
    }
}

/// Strip HTML tags from text, skipping content inside `<script>` and `<style>` blocks.
fn strip_html_tags(html: &str) -> String {
    let mut result = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut skip_depth: Option<&str> = None;
    let mut tag_name = String::new();

    for ch in html.chars() {
        if let Some(end_tag) = skip_depth {
            // Inside a <script> or <style> block — scan for the closing tag
            if ch == '<' {
                in_tag = true;
                tag_name.clear();
            } else if ch == '>' && in_tag {
                in_tag = false;
                if tag_name.eq_ignore_ascii_case(end_tag) {
                    skip_depth = None;
                }
                tag_name.clear();
            } else if in_tag {
                tag_name.push(ch);
            }
            continue;
        }

        match ch {
            '<' => {
                in_tag = true;
                tag_name.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let name = tag_name.trim().to_lowercase();
                if name == "script" {
                    skip_depth = Some("/script");
                } else if name == "style" {
                    skip_depth = Some("/style");
                }
                tag_name.clear();
            }
            _ if in_tag => {
                // Only capture the tag name (stop at space for attributes)
                if !ch.is_whitespace() && tag_name.chars().all(|c| !c.is_whitespace()) {
                    tag_name.push(ch);
                }
            }
            _ => result.push(ch),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_raw_email(from: &str, subject: &str, body: &str) -> Vec<u8> {
        format!(
            "From: {from}\r\n\
             Subject: {subject}\r\n\
             Message-ID: <test123@example.com>\r\n\
             Date: Mon, 29 Mar 2026 14:30:00 +0000\r\n\
             MIME-Version: 1.0\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\
             \r\n\
             {body}"
        )
        .into_bytes()
    }

    #[test]
    fn parse_complete_email() {
        let raw = make_raw_email("Alice <alice@example.com>", "Hello", "Hi there!");
        let parsed = ParsedEmail::parse(&raw).unwrap();

        assert_eq!(parsed.from, "Alice <alice@example.com>");
        assert_eq!(parsed.subject, "Hello");
        assert_eq!(parsed.message_id, "test123@example.com");
        assert!(parsed.body_text.contains("Hi there!"));
        assert!(parsed.date.is_some());
    }

    #[test]
    fn parse_email_address_only() {
        let raw = make_raw_email("bob@example.com", "Test", "body");
        let parsed = ParsedEmail::parse(&raw).unwrap();

        assert_eq!(parsed.from, "bob@example.com");
    }

    #[test]
    fn parse_email_missing_subject() {
        let raw = b"From: test@example.com\r\n\
                     Date: Mon, 29 Mar 2026 14:30:00 +0000\r\n\
                     \r\n\
                     body text";
        let parsed = ParsedEmail::parse(raw).unwrap();

        assert_eq!(parsed.subject, "(no subject)");
    }

    #[test]
    fn parse_html_only_email() {
        let raw = b"From: test@example.com\r\n\
                     Subject: HTML\r\n\
                     Content-Type: text/html; charset=utf-8\r\n\
                     \r\n\
                     <html><body><p>Hello <b>world</b></p></body></html>";
        let parsed = ParsedEmail::parse(raw).unwrap();

        assert!(parsed.body_text.contains("Hello"));
        assert!(parsed.body_text.contains("world"));
        assert!(!parsed.body_text.contains("<"));
    }

    #[test]
    fn formatted_content_structure() {
        let raw = make_raw_email("alice@example.com", "Test Subject", "Body here");
        let parsed = ParsedEmail::parse(&raw).unwrap();
        let content = parsed.formatted_content();

        assert!(content.starts_with("From: alice@example.com\nSubject: Test Subject\n\n"));
        assert!(content.contains("Body here"));
    }

    #[test]
    fn date_iso8601_some() {
        let raw = make_raw_email("test@example.com", "Test", "body");
        let parsed = ParsedEmail::parse(&raw).unwrap();

        let iso = parsed.date_iso8601();
        assert!(iso.contains("2026"), "expected year 2026 in {iso}");
    }

    #[test]
    fn date_iso8601_none() {
        let raw = b"From: test@example.com\r\n\
                     Subject: No Date\r\n\
                     \r\n\
                     body";
        let parsed = ParsedEmail::parse(raw).unwrap();

        assert_eq!(parsed.date_iso8601(), "");
    }

    #[test]
    fn strip_html_simple() {
        assert_eq!(strip_html_tags("<p>hello</p>"), "hello");
    }

    #[test]
    fn strip_html_nested() {
        assert_eq!(strip_html_tags("<div><b>bold</b> text</div>"), "bold text");
    }

    #[test]
    fn strip_html_with_attributes() {
        assert_eq!(
            strip_html_tags(r#"<a href="http://example.com">link</a>"#),
            "link"
        );
    }

    #[test]
    fn strip_html_no_tags() {
        assert_eq!(strip_html_tags("plain text"), "plain text");
    }

    #[test]
    fn strip_html_empty() {
        assert_eq!(strip_html_tags(""), "");
    }

    #[test]
    fn strip_html_script_content_removed() {
        assert_eq!(
            strip_html_tags("before<script>alert('xss')</script>after"),
            "beforeafter"
        );
    }

    #[test]
    fn strip_html_style_content_removed() {
        assert_eq!(
            strip_html_tags("text<style>.hidden{display:none}</style>more"),
            "textmore"
        );
    }
}
