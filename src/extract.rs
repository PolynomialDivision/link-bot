//! The links a message shows. Pure: text in, URLs out.
//!
//! A formatted message is read as its HTML (what clients display): the `href` of every
//! anchor and what looks like a link in the text between. A message without HTML, or with
//! HTML nested too deep to parse, is read as its text. Not read: the quoted message of a reply (`mx-reply`), quotations, code and
//! spoilers. Nothing here knows the platforms, except to tell a link written without its
//! scheme (`youtu.be/…`) from a word with a dot in it.

use mxbot_common::format::html_nests_too_deep;
use ruma_html::{Html, NodeData, NodeRef};
use url::Url;

/// A longer link is left alone.
pub const MAX_URL_BYTES: usize = 2048;
/// Links read from one message; what follows is not looked at.
pub const MAX_LINKS_READ: usize = 64;
/// A message with more text than this (both bodies) is left alone.
pub const MAX_MESSAGE_BYTES: usize = 128 * 1024;

/// The links of a message in the order they appear, each once. `known_host`: whether a host
/// (lower case) is one whose links matter, for a link written without `https://`.
pub fn links(plain: &str, html: Option<&str>, known_host: impl Fn(&str) -> bool) -> Vec<Url> {
    let mut found = Found {
        urls: Vec::new(),
        known_host: &known_host,
    };
    if plain.len() + html.map_or(0, str::len) > MAX_MESSAGE_BYTES {
        return found.urls;
    }
    match html {
        // Not one nested too deep: the parser's tree is dropped level by level, and the
        // deepest that fits into an event takes a megabyte of stack for that alone.
        Some(html) if !html_nests_too_deep(html) => found.read_html(html),
        _ => {
            for line in plain.lines().filter(|line| !line.starts_with('>')) {
                found.read_text(line);
            }
        }
    }
    found.urls
}

struct Found<'a> {
    urls: Vec<Url>,
    known_host: &'a dyn Fn(&str) -> bool,
}

/// Elements whose content is not the sender's own words, or not meant to be read as links.
const SKIPPED: [&str; 4] = ["mx-reply", "blockquote", "pre", "code"];

impl Found<'_> {
    fn read_html(&mut self, html: &str) {
        let html = Html::parse(html);
        // by hand instead of by recursion: a deeply nested message must not cost the stack
        let mut pending: Vec<NodeRef> = html.children().collect();
        pending.reverse();
        while let Some(node) = pending.pop() {
            match node.data() {
                NodeData::Text(text) => self.read_text(&text.borrow()),
                NodeData::Element(element) => {
                    let name = &*element.name.local;
                    let attrs = element.attrs.borrow();
                    let attr = |wanted: &str| {
                        attrs
                            .iter()
                            .find(|a| &*a.name.local == wanted)
                            .map(|a| a.value.to_string())
                    };
                    if SKIPPED.contains(&name) || attr("data-mx-spoiler").is_some() {
                        continue;
                    }
                    if name == "a" {
                        // the link is where it leads, whatever its text says
                        if let Some(href) = attr("href") {
                            self.take(href.trim());
                        }
                        continue;
                    }
                    let at = pending.len();
                    pending.extend(node.children());
                    pending[at..].reverse();
                }
                NodeData::Document | NodeData::Other => {}
            }
        }
    }

    fn read_text(&mut self, text: &str) {
        let words = text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'));
        for word in words.filter(|word| !word.is_empty()) {
            match scheme_at(word) {
                Some(at) => self.take(trimmed(&word[at..])),
                None => {
                    let bare = word.trim_start_matches(OPENING);
                    let host = bare.split(['/', '?', '#']).next().unwrap_or_default();
                    // a host alone (`reddit.com`) names the platform, not something on it
                    if host.len() < bare.len() && (self.known_host)(&host.to_ascii_lowercase()) {
                        self.take(&format!("https://{}", trimmed(bare)));
                    }
                }
            }
        }
    }

    fn take(&mut self, candidate: &str) {
        if self.urls.len() >= MAX_LINKS_READ || candidate.len() > MAX_URL_BYTES {
            return;
        }
        let Ok(url) = Url::parse(candidate) else {
            return;
        };
        if matches!(url.scheme(), "http" | "https") && !self.urls.contains(&url) {
            self.urls.push(url);
        }
    }
}

/// What may stand right before a link written without its scheme.
const OPENING: [char; 8] = ['(', '[', '{', '\'', '„', '“', '«', '*'];

/// Where `http://` or `https://` starts in `word` (a Markdown link's `[text](https://…)` has
/// it in the middle).
fn scheme_at(word: &str) -> Option<usize> {
    let lower = word.to_ascii_lowercase();
    match (lower.find("https://"), lower.find("http://")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// `link` without the punctuation of the sentence around it: a full stop, a comma, quotation
/// marks, emphasis, and a closing bracket that nothing in the link opens.
fn trimmed(link: &str) -> &str {
    let mut link = link;
    loop {
        let Some(last) = link.chars().next_back() else {
            return link;
        };
        let open = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        let drop = match open {
            Some(open) => link.matches(last).count() > link.matches(open).count(),
            None => matches!(
                last,
                '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~' | '“' | '”' | '»' | '…'
            ),
        };
        if !drop {
            return link;
        }
        link = &link[..link.len() - last.len_utf8()];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(host: &str) -> bool {
        matches!(host, "youtu.be" | "www.instagram.com")
    }

    fn read(plain: &str, html: Option<&str>) -> Vec<String> {
        links(plain, html, known)
            .into_iter()
            .map(String::from)
            .collect()
    }

    #[test]
    fn links_in_a_sentence_lose_its_punctuation() {
        for (text, expected) in [
            (
                "Schaut mal: https://example.org/a.",
                "https://example.org/a",
            ),
            ("(siehe https://example.org/a)", "https://example.org/a"),
            ("https://example.org/a_(b)", "https://example.org/a_(b)"),
            ("https://example.org/a, oder?", "https://example.org/a"),
            ("„https://example.org/a“", "https://example.org/a"),
            ("**https://example.org/a**", "https://example.org/a"),
            ("[hier](https://example.org/a)", "https://example.org/a"),
            ("<https://example.org/a>", "https://example.org/a"),
            ("HTTPS://EXAMPLE.org/A?x=1!", "https://example.org/A?x=1"),
            ("Süß!https://example.org/ä…", "https://example.org/%C3%A4"),
        ] {
            assert_eq!(read(text, None), [expected], "{text}");
        }
    }

    #[test]
    fn a_link_without_its_scheme_counts_on_a_known_host_only() {
        assert_eq!(read("youtu.be/abc", None), ["https://youtu.be/abc"]);
        assert_eq!(
            read("(WWW.instagram.com/p/A1/)", None),
            ["https://www.instagram.com/p/A1/"]
        );
        assert!(read("example.org/abc und z.B. das", None).is_empty());
        assert!(read("youtu.be", None).is_empty());
    }

    #[test]
    fn several_links_keep_their_order_and_come_once() {
        assert_eq!(
            read(
                "https://b.example/1 https://a.example/2\nhttps://b.example/1",
                None
            ),
            ["https://b.example/1", "https://a.example/2"]
        );
    }

    #[test]
    fn a_quoted_line_is_not_read() {
        assert_eq!(
            read("> https://a.example/quoted\nhttps://a.example/own", None),
            ["https://a.example/own"]
        );
    }

    #[test]
    fn html_is_read_by_its_anchors_and_its_text() {
        let html =
            r#"Schau <a href="https://a.example/x?y=1&amp;z=2">hier</a> und https://b.example/t."#;
        assert_eq!(
            read("ignored https://c.example/plain", Some(html)),
            ["https://a.example/x?y=1&z=2", "https://b.example/t"]
        );
    }

    #[test]
    fn an_anchor_counts_once_whatever_its_text_says() {
        let html = r#"<a href="https://a.example/real">https://b.example/shown</a>"#;
        assert_eq!(read("", Some(html)), ["https://a.example/real"]);
    }

    #[test]
    fn quotes_code_spoilers_and_the_reply_fallback_are_not_read() {
        let html = concat!(
            r#"<mx-reply><blockquote><a href="https://a.example/replied">x</a></blockquote></mx-reply>"#,
            r#"<blockquote>https://a.example/quoted</blockquote>"#,
            r#"<pre><code>https://a.example/code</code></pre><code>https://a.example/inline</code>"#,
            r#"<span data-mx-spoiler>https://a.example/spoiler</span>"#,
            r#"<p><em>https://a.example/own</em></p>"#,
        );
        assert_eq!(read("", Some(html)), ["https://a.example/own"]);
    }

    #[test]
    fn other_schemes_and_broken_links_are_none() {
        assert!(read("ftp://a.example/x javascript:alert(1) https://", None).is_empty());
        let html =
            r#"<a href="javascript:alert(1)">x</a><a href="mailto:a@b.example">y</a><a>z</a>"#;
        assert!(read("", Some(html)).is_empty());
    }

    #[test]
    fn what_is_too_much_is_left_alone() {
        let long = format!("https://a.example/{}", "x".repeat(MAX_URL_BYTES));
        assert!(read(&long, None).is_empty());
        let many: String = (0..MAX_LINKS_READ + 9)
            .map(|n| format!("https://a.example/{n} "))
            .collect();
        assert_eq!(read(&many, None).len(), MAX_LINKS_READ);
        let huge = "https://a.example/x ".repeat(MAX_MESSAGE_BYTES / 20 + 1);
        assert!(read(&huge, None).is_empty());
    }

    #[test]
    fn deep_nesting_is_read_without_recursion() {
        let depth = mxbot_common::format::MAX_HTML_DEPTH;
        let html = format!(
            "{}https://a.example/deep{}",
            "<div>".repeat(depth),
            "</div>".repeat(depth)
        );
        assert_eq!(read("", Some(&html)), ["https://a.example/deep"]);
    }

    /// The deepest nesting that fits into an event: parsing it and dropping the tree
    /// overflowed the stack (on the runtime's 2 MiB stacks, as here). Read as its text.
    #[test]
    fn a_message_nested_too_deep_to_parse_is_read_as_its_text() {
        let read_on_a_worker = |html: String| {
            std::thread::Builder::new()
                .stack_size(2 * 1024 * 1024)
                .spawn(move || read("see https://a.example/plain", Some(&html)))
                .unwrap()
                .join()
                .expect("read without ending the thread")
        };
        for nested in ["<i>".repeat(21_000), "<div><!--</div>-->".repeat(3_500)] {
            let html = nested + "https://a.example/deep";
            assert!(html.len() < 65_000, "fits into an event");
            assert_eq!(read_on_a_worker(html), ["https://a.example/plain"]);
        }
    }
}
