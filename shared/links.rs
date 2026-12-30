//! The web addresses in the notes of an event. No UI. Included by Rusty Explorer and the calendar plugins.

/// The largest address that is taken, and how many of a text.
const LONGEST: usize = 4000;
const MOST: usize = 12;

/// An address of the web, whole; `None` for anything else, which must never be opened.
pub fn web(url: &str) -> Option<String> {
    let url = url.trim();
    let low = url.to_ascii_lowercase();
    let rest = low.strip_prefix("https://").or(low.strip_prefix("http://"))?;
    let good = rest.starts_with(|c: char| c.is_alphanumeric() || c == '[') && url.len() <= LONGEST && !url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"');
    good.then(|| url.to_string())
}

fn add(out: &mut Vec<String>, url: Option<String>) {
    if let Some(u) = url.filter(|u| out.len() < MOST && !out.contains(u)) {
        out.push(u);
    }
}

/// The addresses written in a plain text.
pub fn in_text(text: &str) -> Vec<String> {
    let mut out = vec![];
    // (the same length as the text, so places in one are places in the other)
    let low = text.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = ["https://", "http://", "www."].iter().filter_map(|p| low[at..].find(p)).min() {
        let start = at + i;
        let bare = low[start..].starts_with("www.");
        if bare && low[..start].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '/' | '@' | '-')) {
            at = start + 4;
            continue;
        }
        let ends = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '`' | '|' | '“' | '”' | '«' | '»' | '，' | '。' | '、' | '）' | '】');
        let end = text[start..].find(ends).map_or(text.len(), |n| start + n);
        let mut url = &text[start..end];
        // what ends the sentence isn't part of it, nor a bracket that was opened before it
        loop {
            let open = |a: char, b: char| url.ends_with(b) && url.matches(b).count() > url.matches(a).count();
            if url.ends_with(['.', ',', ';', ':', '!', '?', '\'', '*', '…']) || open('(', ')') || open('[', ']') || open('{', '}') {
                url = &url[..url.len() - url.chars().next_back().map_or(1, char::len_utf8)];
            } else {
                break;
            }
        }
        add(&mut out, web(&if bare { format!("https://{url}") } else { url.to_string() }));
        at = end.max(start + 4);
    }
    out
}

fn decode(s: &str) -> String {
    s.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&#43;", "+").replace("&#61;", "=").replace("&amp;", "&")
}

/// The addresses of a formatted text: where its links go, and what is written like one outside of them.
pub fn in_html(html: &str) -> Vec<String> {
    let mut out = vec![];
    let low = html.to_ascii_lowercase();
    let mut at = 0;
    let mut inside = false;
    while at < html.len() {
        let open = low[at..].find('<').map_or(html.len(), |n| at + n);
        if !inside {
            in_text(&decode(&html[at..open])).into_iter().for_each(|u| add(&mut out, Some(u)));
        }
        if open == html.len() {
            break;
        }
        // comments and styles have addresses nobody sees
        let skip = [("<!--", "-->"), ("<style", "</style"), ("<script", "</script")].into_iter().find(|x| low[open..].starts_with(x.0));
        if let Some((_, end)) = skip {
            at = low[open..].find(end).map_or(html.len(), |n| open + n + end.len());
            continue;
        }
        let close = low[open..].find('>').map_or(html.len(), |n| open + n);
        match low[open + 1..close].split(|c: char| c.is_whitespace() || c == '/').next() {
            Some("a") => {
                inside = true;
                add(&mut out, href(&html[open..close]).and_then(|u| web(&decode(u))));
            }
            // "</a>": nothing before the slash
            Some("") if low[open..close].starts_with("</a") && low[open + 3..close].trim().is_empty() => inside = false,
            _ => {}
        }
        at = (close + 1).min(html.len());
    }
    out
}

/// The value of `href` in a tag.
fn href(tag: &str) -> Option<&str> {
    let low = tag.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = low[at..].find("href") {
        let from = at + i;
        at = from + 4;
        let Some(v) = tag[at..].trim_start().strip_prefix('=').map(str::trim_start) else { continue };
        if !low[..from].ends_with(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
            continue;
        }
        return match v.chars().next()? {
            q @ ('"' | '\'') => v[1..].split(q).next(),
            _ => v.split(char::is_whitespace).next(),
        };
    }
    None
}
