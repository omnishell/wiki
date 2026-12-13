const PRESERVE_TAGS: &[&str] = &[
    "pre",
    "plain",
    "textarea",
    "script",
    "style",
    "svg",
    "math",
    "code",
];
const RAW_TEXT_TAGS: &[&str] = &["script", "style", "textarea"];

/// Minifies generated HTML without touching whitespace-sensitive content.
///
/// Only whitespace outside `pre`, `plain`, `code`, `script`, `style`,
/// `textarea`, `svg` and `math` is collapsed. HTML comments are removed,
/// except for conditional and SSI comments.
pub fn minify_html(input: &str) -> String {
    let bytes = input.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut preserve: Vec<String> = Vec::new();

    while i < n {
        if let Some(top) = preserve.last() {
            if RAW_TEXT_TAGS.contains(&top.as_str()) {
                let needle = format!("</{}", top);
                if let Some(pos) = find_ascii_case_insensitive(&input[i..], &needle) {
                    let close_start = i + pos;
                    let close_end = input[close_start..]
                        .find('>')
                        .map(|p| close_start + p + 1)
                        .unwrap_or(n);
                    out.push_str(&input[i..close_end]);
                    i = close_end;
                    preserve.pop();
                } else {
                    out.push_str(&input[i..]);
                    break;
                }
                continue;
            }
        }

        if bytes[i] != b'<' {
            let start = i;
            while i < n && bytes[i] != b'<' {
                i += 1;
            }
            let text = &input[start..i];
            if preserve.is_empty() {
                push_collapsed(&mut out, text);
            } else {
                out.push_str(text);
            }
            continue;
        }

        if input[i..].starts_with("<!--") {
            if let Some(end) = input[i + 4..].find("-->") {
                let comment_end = i + 4 + end + 3;
                let comment = &input[i..comment_end];
                if comment.starts_with("<!--[") || comment.starts_with("<!--#") {
                    out.push_str(comment);
                }
                i = comment_end;
                continue;
            }
        }

        if input[i..].starts_with("<![CDATA[") {
            if let Some(end) = input[i + 9..].find("]]>") {
                let cdata_end = i + 9 + end + 3;
                out.push_str(&input[i..cdata_end]);
                i = cdata_end;
                continue;
            }
        }

        let start = i;
        i += 1;
        let mut quote: Option<u8> = None;
        while i < n {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
                i += 1;
                continue;
            }
            if b == b'>' {
                i += 1;
                break;
            }
            i += 1;
        }

        let tag = &input[start..i];
        let Some((name, closing, self_closing)) = parse_tag(tag) else {
            out.push_str(tag);
            continue;
        };

        out.push_str(tag);
        if closing {
            if preserve.last().map(|s| s == &name).unwrap_or(false) {
                preserve.pop();
            } else if let Some(pos) = preserve.iter().rposition(|s| s == &name) {
                preserve.truncate(pos);
            }
        } else if !self_closing && PRESERVE_TAGS.contains(&name.as_str()) {
            preserve.push(name);
        }
    }

    out.trim().to_string()
}

fn push_collapsed(out: &mut String, text: &str) {
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if start < i {
            out.push_str(&text[start..i]);
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if !out.ends_with(' ') {
            out.push(' ');
        }
        start = i;
    }
    if start < bytes.len() {
        out.push_str(&text[start..]);
    }
}
fn parse_tag(tag: &str) -> Option<(String, bool, bool)> {
    let inner = tag.strip_prefix('<')?.strip_suffix('>')?.trim_start();
    if inner.starts_with('!') || inner.starts_with('?') {
        return None;
    }
    if let Some(rest) = inner.strip_prefix('/') {
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
            .collect::<String>()
            .to_ascii_lowercase();
        if name.is_empty() {
            return None;
        }
        return Some((name, true, false));
    }
    let self_closing = inner.trim_end().ends_with('/');
    let name: String = inner
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
        .collect::<String>()
        .to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    Some((name, false, self_closing))
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_whitespace_and_removes_comments() {
        let html = "<div>\n  <p>Hello   world</p> <!-- remove -->\n</div>";
        assert_eq!(minify_html(html), "<div> <p>Hello world</p> </div>");
    }

    #[test]
    fn preserves_pre_code_and_script_content() {
        let html =
            "<pre>\n  a   b\n</pre><code>a   b</code><script>\n if (a < b) { x(); }\n</script>";
        assert_eq!(minify_html(html), html);
    }

    #[test]
    fn preserves_plain_block_content() {
        let html = "<plain style=\"white-space: pre; display: block;\">\n  a   b\n   c\n</plain><div>  x  </div>";
        assert_eq!(
            minify_html(html),
            "<plain style=\"white-space: pre; display: block;\">\n  a   b\n   c\n</plain><div> x </div>"
        );
    }

    #[test]
    fn preserves_conditional_comments() {
        let html = "<!--[if IE]><p>x</p><![endif]--><div>  x  </div>";
        assert_eq!(
            minify_html(html),
            "<!--[if IE]><p>x</p><![endif]--><div> x </div>"
        );
    }
}
