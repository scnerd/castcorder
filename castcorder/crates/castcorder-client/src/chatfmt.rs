//! How a chat message is shown: the formatting people expect from a chat
//! app, read from the plain text the host keeps (never markup).
//!
//! - Web addresses (`https://...`, `http://...`, `www....`) and
//!   `[words](https://...)` become links, opened outside the call (a new
//!   browser tab; the app hands them to the system browser). Only `http`,
//!   `https` and `mailto` addresses are ever links.
//! - `**bold**`, `__bold__`, `*italic*`, `_italic_`, `~~struck~~`,
//!   `` `code` ``, a fenced ```` ``` ```` block, and `> ` quoted lines.
//! - A backslash keeps the next mark as typed (`\*`).
//!
//! The result is a list of [`Block`]s of [`Span`]s, each plain text with a
//! style: pages build elements from them, so nothing typed is ever read as
//! HTML.

/// How one run of text looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    /// `**bold**` or `__bold__`.
    pub bold: bool,
    /// `*italic*` or `_italic_`.
    pub italic: bool,
    /// `~~struck~~`.
    pub strike: bool,
    /// `` `code` ``.
    pub code: bool,
}

/// One run of text with one style, and where it links to, if anywhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// The words, as shown.
    pub text: String,
    /// How they look.
    pub style: Style,
    /// A safe address (`http`, `https` or `mailto`) when this run is a link.
    pub href: Option<String>,
}

/// One part of a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// Ordinary lines (line breaks kept as `\n` in the text).
    Text(Vec<Span>),
    /// Lines that started with `> `.
    Quote(Vec<Span>),
    /// A fenced code block, as typed.
    Code(String),
}

/// `text` as it should be shown.
pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut rest = text;
    // A fence opens a code block only when another closes it.
    while let Some(at) = rest.find("```")
        && let Some(len) = rest[at + 3..].find("```")
    {
        lines(rest[..at].trim_end_matches('\n'), &mut blocks);
        let code = &rest[at + 3..at + 3 + len];
        // A language tag or a line break right after the fence is not code.
        let code = match code.split_once('\n') {
            Some((first, body)) if !first.contains(' ') => body,
            _ => code,
        };
        blocks.push(Block::Code(code.trim_end_matches('\n').to_string()));
        rest = &rest[at + 6 + len..];
        rest = rest.strip_prefix('\n').unwrap_or(rest);
    }
    lines(rest, &mut blocks);
    blocks
}

/// Lines outside code blocks: runs of `> ` lines are quotes.
fn lines(text: &str, blocks: &mut Vec<Block>) {
    if text.is_empty() {
        return;
    }
    let mut group: Vec<&str> = Vec::new();
    let mut quoting = false;
    let end = |group: &mut Vec<&str>, quoting: bool, blocks: &mut Vec<Block>| {
        if !group.is_empty() {
            let spans = inline(&group.join("\n"));
            blocks.push(if quoting {
                Block::Quote(spans)
            } else {
                Block::Text(spans)
            });
            group.clear();
        }
    };
    for line in text.split('\n') {
        let q = line.strip_prefix("> ").or((line == ">").then_some(""));
        if q.is_some() != quoting {
            end(&mut group, quoting, blocks);
            quoting = q.is_some();
        }
        group.push(q.unwrap_or(line));
    }
    end(&mut group, quoting, blocks);
}

/// The message as plain words, its marks taken out (for a one-line banner).
pub fn plain(text: &str) -> String {
    parse(text)
        .into_iter()
        .map(|b| match b {
            Block::Text(s) | Block::Quote(s) => s.into_iter().map(|s| s.text).collect::<String>(),
            Block::Code(c) => c,
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `url` if it is safe to link to: `http`, `https` or `mailto`, with no
/// spaces or control characters; `www.` addresses get `https://`.
pub fn safe_href(url: &str) -> Option<String> {
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("www.") && url.len() > 4 {
        return Some(format!("https://{url}"));
    }
    let ok = ["http://", "https://", "mailto:"]
        .iter()
        .any(|s| lower.starts_with(s) && url.len() > s.len());
    ok.then(|| url.to_string())
}

/// The runs of one block of text.
fn inline(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    run(&chars, Style::default(), &mut out);
    // Neighbouring runs that look the same are one.
    let mut merged: Vec<Span> = Vec::with_capacity(out.len());
    for s in out {
        match merged.last_mut() {
            Some(l) if l.style == s.style && l.href.is_none() && s.href.is_none() => {
                l.text.push_str(&s.text)
            }
            _ => merged.push(s),
        }
    }
    merged
}

fn push(out: &mut Vec<Span>, text: &str, style: Style) {
    if !text.is_empty() {
        out.push(Span {
            text: text.to_string(),
            style,
            href: None,
        });
    }
}

/// Characters a backslash keeps as typed.
const MARKS: &[char] = &['\\', '*', '_', '~', '`', '[', ']', '(', ')', '>'];

fn run(c: &[char], style: Style, out: &mut Vec<Span>) {
    let mut text = String::new();
    let mut i = 0;
    while i < c.len() {
        let at_word_start = i == 0 || !c[i - 1].is_alphanumeric();
        // \* and friends: the mark, as typed.
        if c[i] == '\\' && i + 1 < c.len() && MARKS.contains(&c[i + 1]) {
            text.push(c[i + 1]);
            i += 2;
            continue;
        }
        // `code`: everything inside as typed.
        if c[i] == '`'
            && let Some(len) = c[i + 1..].iter().position(|&x| x == '`')
            && len > 0
        {
            push(out, &text, style);
            text.clear();
            let code: String = c[i + 1..i + 1 + len].iter().collect();
            push(
                out,
                &code,
                Style {
                    code: true,
                    ..style
                },
            );
            i += len + 2;
            continue;
        }
        // [words](address)
        if c[i] == '['
            && let Some((words, href, used)) = md_link(&c[i..])
        {
            push(out, &text, style);
            text.clear();
            let mut inner = Vec::new();
            run(&words, style, &mut inner);
            for mut s in inner {
                s.href = Some(href.clone());
                out.push(s);
            }
            i += used;
            continue;
        }
        // A bare web address.
        if at_word_start
            && let Some((url, used)) = bare_url(&c[i..])
            && let Some(href) = safe_href(&url)
        {
            push(out, &text, style);
            text.clear();
            out.push(Span {
                text: url,
                style,
                href: Some(href),
            });
            i += used;
            continue;
        }
        // Emphasis: an opening mark before a word, a closing one after a word.
        if let Some((mark, set)) = emphasis(&c[i..])
            && (at_word_start || mark.starts_with('*') || mark.starts_with('~'))
            && let Some(len) = closing(&c[i + mark.len()..], mark)
        {
            push(out, &text, style);
            text.clear();
            let mut inner = style;
            set(&mut inner);
            run(&c[i + mark.len()..i + mark.len() + len], inner, out);
            i += mark.len() * 2 + len;
            continue;
        }
        text.push(c[i]);
        i += 1;
    }
    push(out, &text, style);
}

type SetStyle = fn(&mut Style);

/// The emphasis mark starting `c`, and what it turns on.
fn emphasis(c: &[char]) -> Option<(&'static str, SetStyle)> {
    let two = |a: char| c.len() > 1 && c[0] == a && c[1] == a;
    if two('*') {
        Some(("**", |s| s.bold = true))
    } else if two('_') {
        Some(("__", |s| s.bold = true))
    } else if two('~') {
        Some(("~~", |s| s.strike = true))
    } else if c.first() == Some(&'*') {
        Some(("*", |s| s.italic = true))
    } else if c.first() == Some(&'_') {
        Some(("_", |s| s.italic = true))
    } else {
        None
    }
}

/// Where `mark` closes in `c` (the length of what it wraps): the text must
/// not start or end with a space, and a closing `_` must end a word.
fn closing(c: &[char], mark: &str) -> Option<usize> {
    let m: Vec<char> = mark.chars().collect();
    if c.first().is_none_or(|x| x.is_whitespace()) {
        return None;
    }
    let mut j = 1;
    while j + m.len() <= c.len() {
        if c[j - 1] == '\\' {
            j += 1;
            continue;
        }
        let hit = c[j..j + m.len()] == m[..]
            // A single mark is not half of a double one.
            && c.get(j + m.len()) != Some(&m[0])
            && (m.len() == 2 || c[j - 1] != m[0])
            && !c[j - 1].is_whitespace()
            && (m[0] != '_' || c.get(j + m.len()).is_none_or(|x| !x.is_alphanumeric()));
        if hit {
            return Some(j);
        }
        j += 1;
    }
    None
}

/// `[words](address)` at the start of `c`: the words, the safe address and
/// how many characters it took.
fn md_link(c: &[char]) -> Option<(Vec<char>, String, usize)> {
    let close = c.iter().position(|&x| x == ']')?;
    if close < 2 || c.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = c[close + 2..].iter().position(|&x| x == ')')? + close + 2;
    let url: String = c[close + 2..end].iter().collect();
    let href = safe_href(url.trim())?;
    Some((c[1..close].to_vec(), href, end + 1))
}

/// A web address at the start of `c`, without the punctuation that ends the
/// sentence around it, and how many characters it took.
fn bare_url(c: &[char]) -> Option<(String, usize)> {
    let head: String = c.iter().take(8).collect::<String>().to_ascii_lowercase();
    if !(head.starts_with("http://") || head.starts_with("https://") || head.starts_with("www.")) {
        return None;
    }
    let mut n = c
        .iter()
        .position(|x| x.is_whitespace() || matches!(x, '<' | '>' | '"'))
        .unwrap_or(c.len());
    loop {
        let &last = c[..n].last()?;
        let unbalanced = |open: char, close: char| {
            last == close
                && c[..n].iter().filter(|&&x| x == close).count()
                    > c[..n].iter().filter(|&&x| x == open).count()
        };
        if matches!(
            last,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~'
        ) || unbalanced('(', ')')
            || unbalanced('[', ']')
        {
            n -= 1;
        } else {
            break;
        }
    }
    let url: String = c[..n].iter().collect();
    let bare = url.to_ascii_lowercase();
    // Nothing after the scheme is no address.
    if ["http://", "https://", "www."].contains(&bare.as_str()) {
        return None;
    }
    Some((url, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(text: &str) -> Span {
        Span {
            text: text.into(),
            style: Style::default(),
            href: None,
        }
    }
    fn styled(text: &str, f: SetStyle) -> Span {
        let mut s = t(text);
        f(&mut s.style);
        s
    }
    fn link(text: &str, href: &str) -> Span {
        Span {
            href: Some(href.into()),
            ..t(text)
        }
    }
    fn one(text: &str) -> Vec<Span> {
        match parse(text).as_slice() {
            [Block::Text(s)] => s.clone(),
            other => panic!("not one text block: {other:?}"),
        }
    }

    #[test]
    fn web_addresses_become_links_without_the_sentence_around_them() {
        assert_eq!(
            one("see https://example.com/a?b=1."),
            vec![
                t("see "),
                link("https://example.com/a?b=1", "https://example.com/a?b=1"),
                t(".")
            ]
        );
        assert_eq!(
            one("(www.example.com/x_(y)), ok"),
            vec![
                t("("),
                link("www.example.com/x_(y)", "https://www.example.com/x_(y)"),
                t("), ok")
            ]
        );
        assert_eq!(one("HTTP://A.B"), vec![link("HTTP://A.B", "HTTP://A.B")]);
        // Not an address: no host, or inside a word.
        assert_eq!(one("https:// x"), vec![t("https:// x")]);
        assert_eq!(one("xhttps://a.b"), vec![t("xhttps://a.b")]);
    }

    #[test]
    fn only_safe_addresses_are_ever_links() {
        assert_eq!(
            one("[the notes](https://example.com/n)"),
            vec![link("the notes", "https://example.com/n")]
        );
        assert_eq!(
            one("[mail](mailto:a@b.c)"),
            vec![link("mail", "mailto:a@b.c")]
        );
        for bad in [
            "[x](javascript:alert(1))",
            "[x](JaVaScRiPt:alert(1))",
            "[x](data:text/html,hi)",
            "[x](file:///etc/passwd)",
            "[x](castcorder://join)",
        ] {
            assert!(
                one(bad).iter().all(|s| s.href.is_none()),
                "{bad} must not link"
            );
        }
        assert_eq!(safe_href("https://a b"), None);
        assert_eq!(safe_href("https://"), None);
        assert_eq!(safe_href("vbscript:x"), None);
    }

    #[test]
    fn markup_is_shown_as_text_never_read_as_html() {
        assert_eq!(
            one("<img src=x onerror=alert(1)> & <b>"),
            vec![t("<img src=x onerror=alert(1)> & <b>")]
        );
    }

    #[test]
    fn emphasis_strike_and_code() {
        assert_eq!(
            one("a **bold** b *it* c ~~gone~~ `x*y*` d __b2__ _i2_"),
            vec![
                t("a "),
                styled("bold", |s| s.bold = true),
                t(" b "),
                styled("it", |s| s.italic = true),
                t(" c "),
                styled("gone", |s| s.strike = true),
                t(" "),
                styled("x*y*", |s| s.code = true),
                t(" d "),
                styled("b2", |s| s.bold = true),
                t(" "),
                styled("i2", |s| s.italic = true),
            ]
        );
        // Nested.
        assert_eq!(
            one("**a *b***"),
            vec![
                styled("a ", |s| s.bold = true),
                styled("b", |s| {
                    s.bold = true;
                    s.italic = true
                })
            ]
        );
        // A link inside emphasis keeps both.
        let s = one("**see www.x.org**");
        assert_eq!(s[1].href.as_deref(), Some("https://www.x.org"));
        assert!(s[1].style.bold);
    }

    #[test]
    fn ordinary_typing_is_left_alone() {
        for plain in [
            "2 * 3 * 4",
            "snake_case_name and file_name.txt",
            "a * b",
            "*nothing closes",
            "~ about ~",
            "price: $5_000",
            "x__init__y",
        ] {
            assert_eq!(one(plain), vec![t(plain)], "{plain}");
        }
        assert_eq!(one(r"\*not italic\*"), vec![t("*not italic*")]);
        assert_eq!(one("`"), vec![t("`")]);
    }

    #[test]
    fn blocks_quotes_and_code() {
        assert_eq!(
            parse("hi\n> quoted\n> more\nback\n```rust\nlet x = 1;\n```\nend"),
            vec![
                Block::Text(vec![t("hi")]),
                Block::Quote(vec![t("quoted\nmore")]),
                Block::Text(vec![t("back")]),
                Block::Code("let x = 1;".into()),
                Block::Text(vec![t("end")]),
            ]
        );
        // Inside a code block nothing is formatted.
        assert_eq!(
            parse("```**x** https://a.b```"),
            vec![Block::Code("**x** https://a.b".into())]
        );
        assert_eq!(parse(""), Vec::<Block>::new());
    }

    #[test]
    fn plain_words_for_a_banner() {
        assert_eq!(
            plain("**hey** see [notes](https://n.io)\n> q"),
            "hey see notes q"
        );
    }
}
