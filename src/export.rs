use crate::model::{parse_kv_args, slugify, strip_quotes, Config, OmniEnv};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

const TOC_SENTINEL: &str = "\u{1}WIKI_TOC\u{1}";

fn parse_md_link(link: &str) -> Option<(String, String)> {
    let open = link.find('[')?;
    let mid = link[open + 1..].find("](")? + open + 1;
    let close = link[mid + 2..].find(')')? + mid + 2;
    Some((
        link[open + 1..mid].to_string(),
        link[mid + 2..close].to_string(),
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Latex,
}

impl Format {
    fn ext(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Latex => "tex",
        }
    }
}

struct Ctx<'a> {
    cfg: &'a Config,
    omni: &'a OmniEnv,
    fmt: Format,
    file: PathBuf,
    /// Ancestor that exported page links are made relative to.
    root: PathBuf,
    headings: RefCell<Vec<(u8, String, String)>>,
    /// Local assets referenced by the page, as (source, exported file name).
    assets: RefCell<Vec<(PathBuf, String)>>,
}

pub fn run(cfg: &Config, omni: &OmniEnv, target: &str, to: &str, out: &str) -> bool {
    let fmt = match to.trim().to_ascii_lowercase().as_str() {
        "" | "markdown" | "md" | "mdown" | "mkd" => Format::Markdown,
        "latex" | "tex" => Format::Latex,
        other => {
            eprintln!(
                "wiki:error: Unknown export format '{}'. Use 'markdown' or 'latex'.",
                other
            );
            return false;
        }
    };

    let Some(target_path) = resolve_target(&cfg.source_dir, target) else {
        eprintln!(
            "wiki:error: Export target '{}' not found (looked in '{}').",
            target,
            cfg.source_dir.display()
        );
        return false;
    };

    // `out_base` maps source files to their exported relative path, while
    // `link_root` is the ancestor page links are resolved against: the exported
    // subtree for directory exports, or the content root for a single page.
    let (files, out_base, link_root) = if target_path.is_dir() {
        let mut files = Vec::new();
        collect_export_files(&target_path, &mut files);
        files.sort();
        (files, target_path.clone(), target_path.clone())
    } else {
        let out_base = target_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let link_root = if target_path.starts_with(&cfg.source_dir) {
            cfg.source_dir.clone()
        } else {
            out_base.clone()
        };
        (vec![target_path.clone()], out_base, link_root)
    };

    if files.is_empty() {
        eprintln!(
            "wiki:error: No .wiki or .md files found under '{}'.",
            target_path.display()
        );
        return false;
    }

    let out_arg = out.trim();
    let out_path = PathBuf::from(out_arg);
    let single_out_file = files.len() == 1
        && !out_arg.is_empty()
        && (out_path.is_file()
            || out_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| matches!(e, "md" | "markdown" | "tex" | "latex"))
                .unwrap_or(false));

    let out_dir = if out_arg.is_empty() {
        PathBuf::from("export")
    } else if single_out_file {
        out_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        out_path.clone()
    };

    let mut exported = 0usize;
    for file in &files {
        let Ok(source) = fs::read_to_string(file) else {
            eprintln!("wiki:error: Could not read '{}'.", file.display());
            continue;
        };

        let ctx = Ctx {
            cfg,
            omni,
            fmt,
            file: file.clone(),
            root: link_root.clone(),
            headings: RefCell::new(Vec::new()),
            assets: RefCell::new(Vec::new()),
        };
        let rendered = convert_document(&source, &ctx);

        let dest = if single_out_file {
            out_path.clone()
        } else {
            let rel = file
                .strip_prefix(&out_base)
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|_| {
                    PathBuf::from(file.file_name().unwrap_or_default())
                });
            let mut dest = out_dir.join(rel);
            dest.set_extension(fmt.ext());
            dest
        };

        if let Some(parent) = dest.parent() {
            if let Err(err) = fs::create_dir_all(parent) {
                eprintln!(
                    "wiki:error: Could not create '{}': {}",
                    parent.display(),
                    err
                );
                continue;
            }
        }
        for (asset_src, name) in ctx.assets.borrow().iter() {
            let asset_dest = dest
                .parent()
                .map(|p| p.join(name))
                .unwrap_or_else(|| PathBuf::from(name));
            let _ = fs::copy(asset_src, &asset_dest);
        }
        if let Err(err) = fs::write(&dest, rendered) {
            eprintln!(
                "wiki:error: Could not write '{}': {}",
                dest.display(),
                err
            );
            continue;
        }
        exported += 1;
        println!(
            "wiki:success: Exported '{}' -> '{}'",
            file.display(),
            dest.display()
        );
    }

    if exported == 0 {
        eprintln!("wiki:error: Nothing was exported.");
        return false;
    }
    true
}

fn collect_export_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_export_files(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if ext == "wiki" || ext == "md" {
                out.push(p);
            }
        }
    }
}

fn resolve_target(source: &Path, target: &str) -> Option<PathBuf> {
    let p = PathBuf::from(target);
    if p.exists() {
        return Some(normalize_path(&p));
    }
    if source.join(&p).exists() {
        return Some(source.join(&p));
    }
    for ext in ["wiki", "md"] {
        let candidate = source.join(format!("{}.{}", target, ext));
        if candidate.exists() {
            return Some(candidate);
        }
    }
    if !target.contains('/') && !target.contains('\\') {
        let rel = target.replace('.', "/");
        for ext in ["wiki", "md"] {
            let candidate = source.join(format!("{}.{}", rel, ext));
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Make a relative path absolute without requiring it to exist so that source
/// files, output bases, and link roots can be compared with `strip_prefix`.
fn normalize_path(p: &Path) -> PathBuf {
    if p.is_absolute() {
        return p.to_path_buf();
    }
    let joined = std::env::current_dir()
        .map(|cwd| cwd.join(p))
        .unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn convert_document(source: &str, cx: &Ctx) -> String {
    let mut lines: Vec<String> = source
        .split('\n')
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();
    if lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }

    let (front, mut meta, body_start) = split_frontmatter(&lines);
    let globals: Vec<(String, String)> = collect_globals(&lines[body_start..])
        .into_iter()
        .filter(|(k, _)| !meta.iter().any(|(existing, _)| existing == k))
        .collect();
    let mut front_out = front.clone();
    for (k, v) in &globals {
        front_out.push(format!("{}: {}", k, v));
    }
    meta.extend(globals);
    let body = &lines[body_start..];

    let title = meta
        .iter()
        .find(|(k, _)| k == "title")
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| {
            cx.file
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Untitled".to_string())
        });
    let author = meta
        .iter()
        .find(|(k, _)| k == "author")
        .map(|(_, v)| resolve_author(v, cx))
        .unwrap_or_default();

    let body_out = render_body(body, cx);

    let toc = build_toc(&cx.headings.borrow(), cx.fmt);
    let body_out = if body_out.contains(TOC_SENTINEL) {
        body_out.replace(TOC_SENTINEL, toc.trim_end_matches('\n'))
    } else {
        body_out
    };

    match cx.fmt {
        Format::Markdown => {
            let mut out = String::new();
            if !front_out.is_empty() {
                out.push_str("---\n");
                out.push_str(&front_out.join("\n"));
                out.push_str("\n---\n\n");
            } else if !meta.is_empty() {
                out.push_str("---\n");
                for (k, v) in &meta {
                    out.push_str(&format!("{}: {}\n", k, v));
                }
                out.push_str("---\n\n");
            }
            out.push_str(body_out.trim_end());
            out.push('\n');
            out
        }
        Format::Latex => {
            let mut out = String::new();
            out.push_str("\\documentclass[11pt]{article}\n");
            out.push_str("\\usepackage[utf8]{inputenc}\n");
            out.push_str("\\usepackage[T1]{fontenc}\n");
            out.push_str("\\usepackage{amsmath,amssymb}\n");
            out.push_str("\\usepackage{graphicx}\n");
            out.push_str("\\usepackage{hyperref}\n\n");
            if !cx.cfg.wiki_name.is_empty() {
                out.push_str(&format!("% wiki: {}\n", cx.cfg.wiki_name));
            }
            out.push_str(&format!("% source: {}\n\n", cx.file.display()));
            if !title.is_empty() {
                out.push_str(&format!(
                    "\\title{{{}}}\n",
                    convert_inline(&title, cx)
                ));
            }
            if !author.is_empty() {
                out.push_str(&format!(
                    "\\author{{{}}}\n",
                    convert_inline(&author, cx)
                ));
            }
            out.push_str("\\date{}\n\n\\begin{document}\n");
            if !title.is_empty() {
                out.push_str("\\maketitle\n\n");
            }
            out.push_str(body_out.trim_end());
            out.push_str("\n\n\\end{document}\n");
            out
        }
    }
}

fn split_frontmatter(lines: &[String]) -> (Vec<String>, Vec<(String, String)>, usize) {
    if lines.first().map(|l| l.trim() == "---").unwrap_or(false) {
        if let Some(end) = lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, l)| l.trim() == "---")
            .map(|(i, _)| i)
        {
            let raw = lines[1..end].to_vec();
            let mut meta = Vec::new();
            for line in &raw {
                if let Some((k, v)) = parse_meta_line(line) {
                    meta.push((k, v));
                }
            }
            return (raw, meta, end + 1);
        }
    }
    (Vec::new(), Vec::new(), 0)
}

fn parse_meta_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (k, v) = line.split_once(':')?;
    let key = k.trim();
    if key.is_empty() {
        return None;
    }
    Some((key.to_string(), v.trim().to_string()))
}

fn collect_globals(lines: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if let Some((name, _, body, next)) = scan_block(lines, i) {
            if name == "globals" {
                for (k, v) in parse_fields(&body) {
                    out.push((k, v));
                }
            }
            i = next;
        } else {
            i += 1;
        }
    }
    out
}

fn render_body(lines: &[String], cx: &Ctx) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    // Stack of (indent, ordered).
    let mut lists: Vec<(usize, bool)> = Vec::new();

    while i < lines.len() {
        let raw = &lines[i];
        let trimmed = raw.trim();

        if trimmed.is_empty() {
            close_lists(&mut out, &mut lists, cx.fmt);
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            i += 1;
            continue;
        }

        if let Some((name, args, body, next)) = scan_block(lines, i) {
            close_lists(&mut out, &mut lists, cx.fmt);
            out.push_str(&render_block(&name, &args, &body, cx));
            i = next;
            continue;
        }

        if let Some(fence) = trimmed.strip_prefix("```") {
            close_lists(&mut out, &mut lists, cx.fmt);
            let lang = fence.trim().to_string();
            let mut code: Vec<String> = Vec::new();
            let mut j = i + 1;
            while j < lines.len() && !lines[j].trim_start().starts_with("```") {
                code.push(lines[j].clone());
                j += 1;
            }
            let args = if lang.is_empty() {
                String::new()
            } else {
                format!("lang={}", lang)
            };
            out.push_str(&render_code(&args, &code, cx));
            i = if j < lines.len() { j + 1 } else { j };
            continue;
        }

        if is_block_end(trimmed) {
            i += 1;
            continue;
        }

        if trimmed.starts_with("::") {
            // Stray field outside a block: ignore its marker.
            i += 1;
            continue;
        }

        if trimmed.starts_with('#') {
            close_lists(&mut out, &mut lists, cx.fmt);
            if let Some(h) = render_heading(raw, cx) {
                out.push_str(&h);
            }
            i += 1;
            continue;
        }

        if trimmed.starts_with('@') {
            // Section containers have no direct markdown/latex equivalent.
            close_lists(&mut out, &mut lists, cx.fmt);
            i += 1;
            continue;
        }

        if let Some((indent, marker, content)) = parse_list_item(raw) {
            let ordered = marker
                .chars()
                .next()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false);
            while lists
                .last()
                .map(|(ind, _)| *ind > indent)
                .unwrap_or(false)
            {
                close_one_list(&mut out, &mut lists, cx.fmt);
            }
            if lists.is_empty() || indent > lists.last().unwrap().0 {
                open_list(&mut out, ordered, cx.fmt);
                lists.push((indent, ordered));
            } else if lists.last().unwrap().1 != ordered {
                close_one_list(&mut out, &mut lists, cx.fmt);
                open_list(&mut out, ordered, cx.fmt);
                lists.push((indent, ordered));
            }

            let content = convert_inline(&content, cx);
            match cx.fmt {
                Format::Markdown => {
                    let depth = lists.len().saturating_sub(1);
                    let bullet = if ordered {
                        marker.clone()
                    } else {
                        "-".to_string()
                    };
                    out.push_str(&"  ".repeat(depth));
                    out.push_str(&bullet);
                    out.push(' ');
                    out.push_str(&content);
                    out.push('\n');
                }
                Format::Latex => {
                    out.push_str("\\item ");
                    out.push_str(&content);
                    out.push('\n');
                }
            }
            i += 1;
            continue;
        }

        close_lists(&mut out, &mut lists, cx.fmt);
        out.push_str(&convert_inline(raw, cx));
        out.push('\n');
        i += 1;
    }

    close_lists(&mut out, &mut lists, cx.fmt);
    out
}

fn open_list(out: &mut String, ordered: bool, fmt: Format) {
    if fmt != Format::Latex {
        return;
    }
    if ordered {
        out.push_str("\\begin{enumerate}\n");
    } else {
        out.push_str("\\begin{itemize}\n");
    }
}

fn close_one_list(out: &mut String, lists: &mut Vec<(usize, bool)>, fmt: Format) {
    if let Some((_, ordered)) = lists.pop() {
        if fmt == Format::Latex {
            if ordered {
                out.push_str("\\end{enumerate}\n");
            } else {
                out.push_str("\\end{itemize}\n");
            }
        }
    }
}

fn close_lists(out: &mut String, lists: &mut Vec<(usize, bool)>, fmt: Format) {
    while !lists.is_empty() {
        close_one_list(out, lists, fmt);
    }
}

fn parse_list_item(line: &str) -> Option<(usize, String, String)> {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    for prefix in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((indent, prefix[..1].to_string(), rest.trim_start().to_string()));
        }
    }
    if let Some(dot) = trimmed.find('.') {
        let num = &trimmed[..dot];
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            let after = &trimmed[dot + 1..];
            if after.starts_with(' ') || after.starts_with('\t') {
                return Some((
                    indent,
                    format!("{}.", num),
                    after.trim_start().to_string(),
                ));
            }
        }
    }
    None
}

fn build_toc(headings: &[(u8, String, String)], fmt: Format) -> String {
    if headings.is_empty() {
        return String::new();
    }
    let min_level = headings.iter().map(|(l, _, _)| *l).min().unwrap_or(1);
    match fmt {
        Format::Markdown => {
            let mut out = String::new();
            for (level, slug, text) in headings {
                let depth = level.saturating_sub(min_level) as usize;
                out.push_str(&"  ".repeat(depth));
                out.push_str(&format!("- [{}](#{})\n", text, slug));
            }
            out
        }
        Format::Latex => String::new(),
    }
}

fn strip_inline_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '`' => {
                // Drop surrounding backticks, keep the code text.
                while let Some(&next) = chars.peek() {
                    chars.next();
                    if next == '`' {
                        break;
                    }
                    out.push(next);
                }
            }
            '*' | '+' | '_' | '$' => {
                // Emphasis/underline/math delimiters carry no textual meaning in
                // a table of contents.
            }
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                while let Some(next) = chars.next() {
                    if next == '}' && chars.peek() == Some(&'}') {
                        chars.next();
                        break;
                    }
                }
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

fn render_heading(line: &str, cx: &Ctx) -> Option<String> {
    let trimmed = line.trim_start();
    let (level, rest) = if let Some(rest) = trimmed.strip_prefix("#!") {
        (1usize, rest)
    } else {
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if !(1..=6).contains(&hashes) {
            return None;
        }
        (hashes, &trimmed[hashes..])
    };
    let rest = rest.trim_start();
    let rest = if let Some(stripped) = rest.strip_prefix('{') {
        if let Some(close) = stripped.find('}') {
            stripped[close + 1..].trim_start()
        } else {
            rest
        }
    } else {
        rest
    };
    let text = convert_inline(rest.trim(), cx);
    if text.is_empty() {
        return None;
    }
    let slug: String = rest
        .trim()
        .to_lowercase()
        .replace(' ', "_")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if !slug.is_empty() {
        let plain = strip_inline_markup(rest.trim());
        cx.headings
            .borrow_mut()
            .push((level.min(6) as u8, slug.clone(), plain));
    }
    Some(match cx.fmt {
        Format::Markdown => {
            if slug.is_empty() {
                format!("{} {}\n\n", "#".repeat(level), text)
            } else {
                format!("{} <a id=\"{}\"></a>{}\n\n", "#".repeat(level), slug, text)
            }
        }
        Format::Latex => {
            let cmd = match level {
                1 => "section",
                2 => "subsection",
                3 => "subsubsection",
                4 => "paragraph",
                _ => "subparagraph",
            };
            format!("\\{}{{{}}}\n\n", cmd, text)
        }
    })
}

fn is_block_end(trimmed: &str) -> bool {
    if !trimmed.starts_with("{{") || !trimmed.ends_with("}}") {
        return false;
    }
    trimmed[2..trimmed.len() - 2].trim() == "block.end"
}

fn parse_block_open(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if !trimmed.starts_with("{{") || !trimmed.ends_with("}}") {
        return None;
    }
    let inner = trimmed[2..trimmed.len() - 2].trim();
    let rest = inner.strip_prefix("block.")?;
    let mut split = rest.splitn(2, char::is_whitespace);
    let name = split.next().unwrap_or("").trim();
    if name.is_empty() || name == "end" {
        return None;
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let args = split.next().unwrap_or("").trim().to_string();
    Some((name.to_string(), args))
}

fn scan_block(
    lines: &[String],
    start: usize,
) -> Option<(String, String, Vec<String>, usize)> {
    let (name, args) = parse_block_open(&lines[start])?;
    let mut depth = 1usize;
    let mut i = start + 1;
    while i < lines.len() {
        if parse_block_open(&lines[i]).is_some() {
            depth += 1;
        } else if is_block_end(lines[i].trim()) {
            depth -= 1;
            if depth == 0 {
                return Some((name, args, lines[start + 1..i].to_vec(), i + 1));
            }
        }
        i += 1;
    }
    Some((name, args, lines[start + 1..].to_vec(), lines.len()))
}

fn parse_fields(body: &[String]) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut key = String::new();
    let mut value = String::new();

    let flush = |fields: &mut Vec<(String, String)>, key: &mut String, value: &mut String| {
        if !key.is_empty() {
            if !fields.iter().any(|(k, _)| k == key) {
                fields.push((key.clone(), value.trim_matches('\n').to_string()));
            }
            key.clear();
            value.clear();
        }
    };

    for line in body {
        let trimmed = line.trim_start();
        if let Some(after) = trimmed.strip_prefix("::") {
            if let Some((k, v)) = split_field(after) {
                flush(&mut fields, &mut key, &mut value);
                key = k;
                value = v;
                continue;
            }
        }
        if !key.is_empty() {
            value.push('\n');
            value.push_str(line);
        }
    }
    flush(&mut fields, &mut key, &mut value);
    fields
}

fn split_field(after: &str) -> Option<(String, String)> {
    let after = after.trim_start();
    let colon = after.find(':')?;
    let key = after[..colon].trim();
    if key.is_empty()
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    Some((key.to_string(), after[colon + 1..].trim().to_string()))
}

fn field_map(body: &[String]) -> Vec<(String, String)> {
    parse_fields(body)
}

fn get_field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn render_value(value: &str, cx: &Ctx) -> String {
    let value = value.trim_matches('\n');
    if value.is_empty() {
        return String::new();
    }
    if value.contains('\n') {
        let lines: Vec<String> = value.lines().map(|s| s.to_string()).collect();
        render_body(&lines, cx)
    } else {
        convert_inline(value, cx)
    }
}

fn render_block(name: &str, args: &str, body: &[String], cx: &Ctx) -> String {
    match name {
        "globals" | "comment" => String::new(),
        "code" => render_code(args, body, cx),
        "tex" => render_tex(body, cx),
        "plain" | "pre" => render_verbatim(body, cx),
        "table" => render_table(body, cx),
        "quote" => render_quote(body, cx),
        "def" => render_def(body, cx),
        "diagram" => render_diagram(body, cx),
        "image" => render_image(body, cx),
        "hide" => render_hide(body, cx),
        "ref" => render_ref(body, cx),
        "script" => String::new(),
        "blockquote" => render_blockquote(body, cx),
        "card" | "row" | "grid" | "carousel" | "text" | "buttons" => {
            render_container(body, cx)
        }
        _ => render_body(body, cx),
    }
}

fn render_code(args: &str, body: &[String], cx: &Ctx) -> String {
    let lang = extract_attr(args, "lang").unwrap_or_default();
    let lang = lang.trim_matches(['"', '\'']).trim().to_string();
    match cx.fmt {
        Format::Markdown => {
            let fence_lang = if lang == "plaintext" || lang == "none" {
                String::new()
            } else {
                lang
            };
            format!(
                "```{}\n{}\n```\n\n",
                fence_lang,
                body.join("\n").trim_end_matches('\n')
            )
        }
        Format::Latex => format!(
            "\\begin{{verbatim}}\n{}\n\\end{{verbatim}}\n\n",
            body.join("\n").trim_end_matches('\n')
        ),
    }
}

fn render_verbatim(body: &[String], cx: &Ctx) -> String {
    match cx.fmt {
        Format::Markdown => format!(
            "```\n{}\n```\n\n",
            body.join("\n").trim_end_matches('\n')
        ),
        Format::Latex => format!(
            "\\begin{{verbatim}}\n{}\n\\end{{verbatim}}\n\n",
            body.join("\n").trim_end_matches('\n')
        ),
    }
}

fn render_tex(body: &[String], cx: &Ctx) -> String {
    let tex = body.join("\n");
    match cx.fmt {
        Format::Markdown => format!("$$\n{}\n$$\n\n", tex.trim_matches('\n')),
        Format::Latex => format!("\\[\n{}\n\\]\n\n", tex.trim_matches('\n')),
    }
}

fn render_diagram(body: &[String], cx: &Ctx) -> String {
    match cx.fmt {
        Format::Markdown => format!(
            "```wiki-diagram\n{}\n```\n\n",
            body.join("\n").trim_end_matches('\n')
        ),
        Format::Latex => format!(
            "% wiki diagram\n\\begin{{verbatim}}\n{}\n\\end{{verbatim}}\n\n",
            body.join("\n").trim_end_matches('\n')
        ),
    }
}

fn render_blockquote(body: &[String], cx: &Ctx) -> String {
    let text = render_body(body, cx);
    match cx.fmt {
        Format::Markdown => {
            let mut out = String::new();
            for line in text.lines() {
                out.push_str("> ");
                out.push_str(line);
                out.push('\n');
            }
            out.push('\n');
            out
        }
        Format::Latex => format!("\\begin{{quote}}\n{}\\end{{quote}}\n\n", text),
    }
}

fn render_quote(body: &[String], cx: &Ctx) -> String {
    let fields = field_map(body);
    let cite = get_field(&fields, "cite").unwrap_or("");
    let text = get_field(&fields, "text").unwrap_or("");
    let text_out = render_value(text, cx);
    match cx.fmt {
        Format::Markdown => {
            let mut out = String::new();
            for line in text_out.lines() {
                out.push_str("> ");
                out.push_str(line);
                out.push('\n');
            }
            if !cite.is_empty() {
                out.push_str(">\n> — ");
                out.push_str(&convert_inline(cite, cx));
                out.push('\n');
            }
            out.push('\n');
            out
        }
        Format::Latex => {
            let mut out = String::from("\\begin{quote}\n");
            out.push_str(text_out.trim_end());
            out.push('\n');
            if !cite.is_empty() {
                out.push_str(&format!(
                    "\\par\\noindent\\emph{{-- {}}}\n",
                    convert_inline(cite, cx)
                ));
            }
            out.push_str("\\end{quote}\n\n");
            out
        }
    }
}

fn render_def(body: &[String], cx: &Ctx) -> String {
    let fields = field_map(body);
    let term = get_field(&fields, "term").unwrap_or("");
    let context = get_field(&fields, "context").unwrap_or("");
    let id = get_field(&fields, "__id__").unwrap_or(term);
    let idea = get_field(&fields, "idea").unwrap_or("");
    let details = get_field(&fields, "details").unwrap_or("");
    let related = get_field(&fields, "related").unwrap_or("");

    let ref_key = if !context.is_empty() && !id.contains('.') {
        slugify(&format!("{}.{}", context, id))
    } else {
        slugify(id)
    };
    let anchor = format!(
        "block-def-{}",
        ref_key.replace(['/', '.'], "-")
    );

    match cx.fmt {
        Format::Markdown => {
            let mut out = String::new();
            out.push_str(&format!("<a id=\"{}\"></a>\n\n", anchor));
            let mut head = String::new();
            if !term.is_empty() {
                head.push_str(&format!("**{}**", convert_inline(term, cx)));
            }
            if !context.is_empty() {
                if !head.is_empty() {
                    head.push(' ');
                }
                head.push_str(&format!("*({})*", convert_inline(context, cx)));
            }
            if !head.is_empty() {
                out.push_str(&head);
                out.push_str("\n\n");
            }
            if !idea.is_empty() {
                out.push_str(&render_value(idea, cx));
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            if !details.is_empty() {
                out.push_str(&render_value(details, cx));
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str(&render_related(related, cx));
            out
        }
        Format::Latex => {
            let mut out = String::new();
            out.push_str(&format!("\\phantomsection\\label{{{}}}\n", anchor));
            let mut head = String::new();
            if !term.is_empty() {
                head.push_str(&convert_inline(term, cx));
            }
            if !context.is_empty() {
                if !head.is_empty() {
                    head.push_str(" ");
                }
                head.push_str(&format!("({})", convert_inline(context, cx)));
            }
            if !head.is_empty() {
                out.push_str(&format!("\\paragraph{{{}}}\n", head));
            }
            if !idea.is_empty() {
                out.push_str(&render_value(idea, cx));
                out.push('\n');
            }
            if !details.is_empty() {
                out.push_str(&render_value(details, cx));
                out.push('\n');
            }
            out.push_str(&render_related(related, cx));
            out.push('\n');
            out
        }
    }
}

fn render_related(related: &str, cx: &Ctx) -> String {
    let items: Vec<&str> = related
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if items.is_empty() {
        return String::new();
    }
    match cx.fmt {
        Format::Markdown => {
            let mut out = String::from("Related: ");
            let mut first = true;
            for item in &items {
                if !first {
                    out.push_str(", ");
                }
                first = false;
                let label = item.strip_prefix("def.").unwrap_or(item);
                let slug = slugify(item.strip_prefix("def.").unwrap_or(item));
                let anchor = format!("block-def-{}", slug.replace(['/', '.'], "-"));
                out.push_str(&format!("[{}](#{})", label, anchor));
            }
            out.push_str("\n\n");
            out
        }
        Format::Latex => {
            let mut out = String::from("Related: ");
            let mut first = true;
            for item in &items {
                if !first {
                    out.push_str(", ");
                }
                first = false;
                let label = item.strip_prefix("def.").unwrap_or(item);
                let slug = slugify(item.strip_prefix("def.").unwrap_or(item));
                let anchor = format!("block-def-{}", slug.replace(['/', '.'], "-"));
                out.push_str(&format!(
                    "\\hyperref[{}]{{{}}}",
                    anchor,
                    convert_inline(label, cx)
                ));
            }
            out.push('\n');
            out
        }
    }
}

fn render_ref(body: &[String], cx: &Ctx) -> String {
    let fields = field_map(body);
    let title = get_field(&fields, "ref")
        .or_else(|| get_field(&fields, "title"))
        .unwrap_or("");
    let authors = get_field(&fields, "authors")
        .or_else(|| get_field(&fields, "author"))
        .unwrap_or("");
    let date = get_field(&fields, "date").unwrap_or("");
    let desc = get_field(&fields, "desc").unwrap_or("");
    let links = get_field(&fields, "links").unwrap_or("");

    match cx.fmt {
        Format::Markdown => {
            let mut out = format!("**{}**", convert_inline(title, cx));
            if !authors.is_empty() {
                out.push_str(&format!(". {}", convert_inline(authors, cx)));
            }
            if !date.is_empty() {
                out.push_str(&format!(". {}", convert_inline(date, cx)));
            }
            out.push_str("\n\n");
            if !desc.is_empty() {
                out.push_str(&render_value(desc, cx));
                while !out.ends_with("\n\n") {
                    out.push('\n');
                }
            }
            for link in links.split(',') {
                let link = link.trim();
                if let Some((label, href)) = parse_md_link(link) {
                    out.push_str(&format!("- [{}]({})\n", label, href));
                }
            }
            out.push('\n');
            out
        }
        Format::Latex => {
            let mut out = String::new();
            out.push_str(&format!(
                "\\paragraph{{{}}}\n",
                convert_inline(title, cx)
            ));
            if !authors.is_empty() {
                out.push_str(&format!("{}\\\\\n", convert_inline(authors, cx)));
            }
            if !date.is_empty() {
                out.push_str(&format!("{}\\\\\n", convert_inline(date, cx)));
            }
            if !desc.is_empty() {
                out.push_str(&render_value(desc, cx));
                out.push('\n');
            }
            for link in links.split(',') {
                let link = link.trim();
                if let Some((label, href)) = parse_md_link(link) {
                    out.push_str(&format!(
                        "\\href{{{}}}{{{}}}\\\\\n",
                        latex_escape_url(&href),
                        convert_inline(&label, cx)
                    ));
                }
            }
            out.push('\n');
            out
        }
    }
}

fn render_image(body: &[String], cx: &Ctx) -> String {
    let fields = field_map(body);
    let src = get_field(&fields, "image").unwrap_or("");
    let alt = get_field(&fields, "alt").unwrap_or("");
    let caption = get_field(&fields, "__caption__")
        .or_else(|| get_field(&fields, "caption"))
        .unwrap_or("");
    let src = normalize_asset_path(src, cx);
    match cx.fmt {
        Format::Markdown => {
            let mut out = format!(
                "![{}]({})\n",
                convert_inline(alt, cx),
                src
            );
            if !caption.is_empty() {
                out.push_str(&format!(
                    "\n*{}*\n",
                    convert_inline(caption, cx)
                ));
            }
            out.push('\n');
            out
        }
        Format::Latex => {
            let mut out = String::from("\\begin{figure}[h]\n\\centering\n");
            out.push_str(&format!(
                "\\includegraphics[width=0.8\\textwidth]{{{}}}\n",
                latex_escape_url(&src)
            ));
            if !caption.is_empty() {
                out.push_str(&format!(
                    "\\caption{{{}}}\n",
                    convert_inline(caption, cx)
                ));
            }
            out.push_str("\\end{figure}\n\n");
            out
        }
    }
}

fn render_hide(body: &[String], cx: &Ctx) -> String {
    let fields = field_map(body);
    let title = get_field(&fields, "title").unwrap_or("");
    let hide = get_field(&fields, "hide").unwrap_or("");
    match cx.fmt {
        Format::Markdown => {
            let mut out = String::new();
            if !title.is_empty() {
                out.push_str(&format!("**{}**\n\n", convert_inline(title, cx)));
            }
            out.push_str(&render_value(hide, cx));
            out.push('\n');
            out
        }
        Format::Latex => {
            let mut out = String::new();
            if !title.is_empty() {
                out.push_str(&format!(
                    "\\paragraph{{{}}}\n",
                    convert_inline(title, cx)
                ));
            }
            out.push_str(&render_value(hide, cx));
            out.push('\n');
            out
        }
    }
}

fn render_container(body: &[String], cx: &Ctx) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    while i < body.len() {
        if let Some((name, args, inner, next)) = scan_block(body, i) {
            out.push_str(&render_block(&name, &args, &inner, cx));
            i = next;
            continue;
        }
        if is_block_end(body[i].trim()) {
            i += 1;
            continue;
        }
        if let Some((key, value, next)) = field_at(body, i) {
            match key.as_str() {
                "text" => {
                    out.push_str(&render_value(&value, cx));
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                "cover" => {
                    let src = strip_quotes(&value).trim().to_string();
                    if !src.is_empty() {
                        out.push_str(&render_image(
                            &[format!(":: image: {}", src)],
                            cx,
                        ));
                    }
                }
                "button" => {
                    out.push_str(&render_button(&value, cx));
                }
                "title" | "caption" => {
                    if !value.is_empty() {
                        out.push_str(&format!(
                            "**{}**\n\n",
                            convert_inline(&value, cx)
                        ));
                    }
                }
                _ => {}
            }
            i = next;
            continue;
        }
        let line = body[i].trim();
        if !line.is_empty() {
            out.push_str(&convert_inline(line, cx));
            out.push('\n');
        }
        i += 1;
    }
    out
}

fn field_at(body: &[String], start: usize) -> Option<(String, String, usize)> {
    let trimmed = body[start].trim_start();
    let after = trimmed.strip_prefix("::")?;
    let (key, first) = split_field(after)?;
    let mut value = first;
    let mut i = start + 1;
    while i < body.len() {
        let t = body[i].trim_start();
        if t.starts_with("::") && split_field(&t[2..]).is_some() {
            break;
        }
        if parse_block_open(&body[i]).is_some() || is_block_end(body[i].trim()) {
            break;
        }
        value.push('\n');
        value.push_str(&body[i]);
        i += 1;
    }
    Some((key, value, i))
}

fn render_button(spec: &str, cx: &Ctx) -> String {
    let mut text = String::new();
    let mut url = String::new();
    for token in split_attr_list(spec) {
        if let Some((k, v)) = token.split_once('=') {
            let v = strip_quotes(v).trim().to_string();
            match k.trim() {
                "text" => text = v,
                "url" => url = v,
                "path" => {
                    url = if v.starts_with('/') { v } else { format!("/{}", v) };
                }
                _ => {}
            }
        }
    }
    if text.is_empty() {
        text = url
            .rsplit('/')
            .next()
            .unwrap_or("")
            .split('.')
            .next()
            .unwrap_or("")
            .replace(['-', '_'], " ");
    }
    if url.is_empty() {
        return format!("{}\n", convert_inline(&text, cx));
    }
    match cx.fmt {
        Format::Markdown => format!("[{}]({})\n", convert_inline(&text, cx), url),
        Format::Latex => format!(
            "\\href{{{}}}{{{}}}\n",
            latex_escape_url(&url),
            convert_inline(&text, cx)
        ),
    }
}

fn render_table(body: &[String], cx: &Ctx) -> String {
    let mut cleaned: Vec<String> = Vec::with_capacity(body.len());
    let mut separators: Vec<usize> = Vec::new();
    for (i, line) in body.iter().enumerate() {
        let mut tmp = line.replace('\t', "    ").replace('\u{00A0}', " ");
        tmp.retain(|c| !c.is_control());
        let no_spaces: String = tmp.chars().filter(|&c| c != ' ').collect();
        if !no_spaces.is_empty()
            && no_spaces
                .chars()
                .all(|c| matches!(c, '-' | '=' | '_'))
        {
            separators.push(i);
        }
        cleaned.push(tmp);
    }
    if cleaned.len() < 3 || separators.is_empty() {
        return render_verbatim(body, cx);
    }

    let sep1 = separators[0];
    let sep2 = if separators.len() >= 2 {
        *separators.last().unwrap()
    } else {
        cleaned.len()
    };
    let header_line = cleaned[0].trim();
    let headers = split_two_spaces(header_line);
    if headers.is_empty() {
        return render_verbatim(body, cx);
    }
    let columns = headers.len();

    let mut rows: Vec<Vec<String>> = Vec::new();
    for item in cleaned.iter().take(sep2).skip(sep1 + 1) {
        let row = item.trim();
        if row.is_empty() {
            continue;
        }
        let mut cols = split_two_spaces(row);
        if cols.len() > columns {
            let rest = cols[columns - 1..].join(" ");
            cols.truncate(columns - 1);
            cols.push(rest);
        }
        while cols.len() < columns {
            cols.push(String::new());
        }
        rows.push(cols);
    }

    let caption = if separators.len() >= 2 {
        cleaned
            .iter()
            .skip(sep2 + 1)
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .to_string()
    } else {
        String::new()
    };

    match cx.fmt {
        Format::Markdown => {
            let mut out = String::new();
            out.push('|');
            for h in &headers {
                out.push(' ');
                out.push_str(&convert_inline(h, cx).replace('|', "\\|"));
                out.push_str(" |");
            }
            out.push('\n');
            out.push('|');
            for _ in &headers {
                out.push_str(" --- |");
            }
            out.push('\n');
            for row in &rows {
                out.push('|');
                for cell in row {
                    out.push(' ');
                    out.push_str(&convert_inline(cell, cx).replace('|', "\\|"));
                    out.push_str(" |");
                }
                out.push('\n');
            }
            if !caption.is_empty() {
                out.push_str(&format!(
                    "\n*{}*\n",
                    convert_inline(&caption, cx)
                ));
            }
            out.push('\n');
            out
        }
        Format::Latex => {
            let mut out = String::from("\\begin{table}[h]\n\\centering\n");
            out.push_str(&format!(
                "\\begin{{tabular}}{{{}}}\n\\hline\n",
                "|l".repeat(columns) + "|"
            ));
            for (i, h) in headers.iter().enumerate() {
                if i > 0 {
                    out.push_str(" & ");
                }
                out.push_str(&convert_inline(h, cx));
            }
            out.push_str(" \\\\\n\\hline\n");
            for row in &rows {
                for (i, cell) in row.iter().enumerate() {
                    if i > 0 {
                        out.push_str(" & ");
                    }
                    out.push_str(&convert_inline(cell, cx));
                }
                out.push_str(" \\\\\n");
            }
            out.push_str("\\hline\n\\end{tabular}\n");
            if !caption.is_empty() {
                out.push_str(&format!(
                    "\\caption{{{}}}\n",
                    convert_inline(&caption, cx)
                ));
            }
            out.push_str("\\end{table}\n\n");
            out
        }
    }
}

fn normalize_asset_path(src: &str, cx: &Ctx) -> String {
    let src = src.trim();
    if src.is_empty()
        || src.starts_with("http://")
        || src.starts_with("https://")
        || src.starts_with('/')
    {
        return src.to_string();
    }

    // Resolve the asset against the page's directory in the wiki assets tree and
    // copy it next to the exported document so the link keeps working.
    let page_dir = cx
        .file
        .strip_prefix(&cx.cfg.source_dir)
        .ok()
        .and_then(|rel| rel.parent())
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let rel = src.strip_prefix("./").unwrap_or(src);
    let mut candidates = vec![rel.to_string()];
    if !rel.contains('.') {
        for ext in ["webp", "png", "jpg", "jpeg", "gif", "svg"] {
            candidates.push(format!("{}.{}", rel, ext));
        }
    }
    for candidate in candidates {
        let path = cx.cfg.assets_dir.join(&page_dir).join(&candidate);
        if path.is_file() {
            let name = std::path::Path::new(&candidate)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| candidate.clone());
            cx.assets.borrow_mut().push((path, name.clone()));
            return format!("./{}", name);
        }
    }
    src.to_string()
}

fn split_two_spaces(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ' ' && i + 1 < chars.len() && chars[i + 1] == ' ' {
            let trimmed = cur.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            cur.clear();
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
        } else {
            cur.push(chars[i]);
            i += 1;
        }
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    out
}

fn convert_inline(input: &str, cx: &Ctx) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() + 16);
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];

        if c == '\\' && i + 1 < chars.len() {
            match cx.fmt {
                Format::Markdown => {
                    out.push('\\');
                    out.push(chars[i + 1]);
                }
                Format::Latex => push_latex_char(&mut out, chars[i + 1]),
            }
            i += 2;
            continue;
        }

        if c == '<' {
            if let Some(gt) = find_char(&chars, i + 1, '>') {
                let tag: String = chars[i + 1..gt].iter().collect();
                let looks_html = tag.starts_with('/') || tag.ends_with('/') || tag.contains(' ');
                let name: String = tag
                    .trim_start_matches('/')
                    .chars()
                    .take_while(|ch| ch.is_ascii_alphanumeric())
                    .collect();
                let known = matches!(
                    name.to_ascii_lowercase().as_str(),
                    "a" | "abbr" | "b" | "br" | "cite" | "code" | "del" | "details"
                        | "div" | "em" | "figure" | "figcaption" | "h1" | "h2" | "h3"
                        | "h4" | "h5" | "h6" | "hr" | "i" | "img" | "ins" | "kbd"
                        | "li" | "mark" | "ol" | "p" | "pre" | "q" | "s" | "section"
                        | "small" | "span" | "strong" | "sub" | "summary" | "sup"
                        | "table" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
                        | "u" | "ul"
                );
                if !name.is_empty() && (known || looks_html) {
                    match cx.fmt {
                        Format::Markdown => {
                            out.push('<');
                            out.push_str(&tag);
                            out.push('>');
                        }
                        Format::Latex => {
                            // Raw HTML cannot be compiled by LaTeX: drop the tag.
                        }
                    }
                    i = gt + 1;
                    continue;
                }
            }
        }

        if c == '`' {
            if let Some(end) = find_char(&chars, i + 1, '`') {
                let code: String = chars[i + 1..end].iter().collect();
                match cx.fmt {
                    Format::Markdown => {
                        out.push('`');
                        out.push_str(&code);
                        out.push('`');
                    }
                    Format::Latex => {
                        out.push_str("\\texttt{");
                        out.push_str(&latex_escape(&code));
                        out.push('}');
                    }
                }
                i = end + 1;
                continue;
            }
        }

        if c == '$' {
            if i + 1 < chars.len() && chars[i + 1] == '$' {
                if let Some(end) = find_seq(&chars, i + 2, &['$', '$']) {
                    out.push_str("$$");
                    let math: String = chars[i + 2..end].iter().collect();
                    out.push_str(&math);
                    out.push_str("$$");
                    i = end + 2;
                    continue;
                }
            } else if let Some(end) = find_char(&chars, i + 1, '$') {
                out.push('$');
                let math: String = chars[i + 1..end].iter().collect();
                out.push_str(&math);
                out.push('$');
                i = end + 1;
                continue;
            }
        }

        if c == '{' && i + 1 < chars.len() && chars[i + 1] == '{' {
            if let Some(end) = find_seq(&chars, i + 2, &['}', '}']) {
                let inner: String = chars[i + 2..end].iter().collect();
                out.push_str(&convert_tag(inner.trim(), cx));
                i = end + 2;
                continue;
            }
        }

        if (c == '*' && i + 1 < chars.len() && chars[i + 1] == '*')
            || (c == '_' && i + 1 < chars.len() && chars[i + 1] == '_')
        {
            let delim = if c == '*' { ['*', '*'] } else { ['_', '_'] };
            if let Some(end) = find_seq(&chars, i + 2, &delim) {
                let inner: String = chars[i + 2..end].iter().collect();
                let rendered = convert_inline(&inner, cx);
                match cx.fmt {
                    Format::Markdown => {
                        out.push_str("**");
                        out.push_str(&rendered);
                        out.push_str("**");
                    }
                    Format::Latex => {
                        out.push_str("\\textbf{");
                        out.push_str(&rendered);
                        out.push('}');
                    }
                }
                i = end + 2;
                continue;
            }
        }

        if c == '+' && i + 1 < chars.len() && chars[i + 1] == '+' {
            if let Some(end) = find_seq(&chars, i + 2, &['+', '+']) {
                let inner: String = chars[i + 2..end].iter().collect();
                let rendered = convert_inline(&inner, cx);
                match cx.fmt {
                    Format::Markdown => {
                        out.push_str("<u>");
                        out.push_str(&rendered);
                        out.push_str("</u>");
                    }
                    Format::Latex => {
                        out.push_str("\\underline{");
                        out.push_str(&rendered);
                        out.push('}');
                    }
                }
                i = end + 2;
                continue;
            }
        }

        if c == '_' {
            let prev_ok = i == 0
                || chars[i - 1].is_whitespace()
                || chars[i - 1].is_ascii_punctuation();
            if prev_ok && i + 1 < chars.len() && !chars[i + 1].is_whitespace() {
                if let Some(end) = find_char(&chars, i + 1, '_') {
                    let next_ok = end + 1 == chars.len()
                        || chars[end + 1].is_whitespace()
                        || chars[end + 1].is_ascii_punctuation();
                    if next_ok {
                        let inner: String = chars[i + 1..end].iter().collect();
                        if !inner.contains('/') && !inner.contains('=') {
                            let rendered = convert_inline(&inner, cx);
                            match cx.fmt {
                                Format::Markdown => {
                                    out.push('*');
                                    out.push_str(&rendered);
                                    out.push('*');
                                }
                                Format::Latex => {
                                    out.push_str("\\emph{");
                                    out.push_str(&rendered);
                                    out.push('}');
                                }
                            }
                            i = end + 1;
                            continue;
                        }
                    }
                }
            }
        }

        if c == '[' {
            if let Some(close) = find_char(&chars, i + 1, ']') {
                if close + 1 < chars.len() && chars[close + 1] == '(' {
                    if let Some(paren) = find_char(&chars, close + 2, ')') {
                        let text: String = chars[i + 1..close].iter().collect();
                        let href: String = chars[close + 2..paren].iter().collect();
                        out.push_str(&render_link(&text, &href, cx));
                        i = paren + 1;
                        continue;
                    }
                }
            }
        }

        push_char(&mut out, c, cx.fmt);
        i += 1;
    }

    out
}

fn push_char(out: &mut String, c: char, fmt: Format) {
    match fmt {
        Format::Markdown => out.push(c),
        Format::Latex => push_latex_char(out, c),
    }
}

fn push_latex_char(out: &mut String, c: char) {
    match c {
        '\\' => out.push_str("\\textbackslash{}"),
        '{' => out.push_str("\\{"),
        '}' => out.push_str("\\}"),
        '$' => out.push_str("\\$"),
        '&' => out.push_str("\\&"),
        '#' => out.push_str("\\#"),
        '%' => out.push_str("\\%"),
        '_' => out.push_str("\\_"),
        '^' => out.push_str("\\textasciicircum{}"),
        '~' => out.push_str("\\textasciitilde{}"),
        _ => out.push(c),
    }
}

fn latex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        push_latex_char(&mut out, c);
    }
    out
}

fn latex_escape_url(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '%' => out.push_str("\\%"),
            '#' => out.push_str("\\#"),
            '&' => out.push_str("\\&"),
            '_' => out.push_str("\\_"),
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            _ => out.push(c),
        }
    }
    out
}

fn render_link(text: &str, href: &str, cx: &Ctx) -> String {
    let label = convert_inline(text, cx);
    let href = normalize_href(href, cx.fmt);
    match cx.fmt {
        Format::Markdown => format!("[{}]({})", label, href),
        Format::Latex => format!(
            "\\href{{{}}}{{{}}}",
            latex_escape_url(&href),
            label
        ),
    }
}

fn normalize_href(href: &str, fmt: Format) -> String {
    let (base, tail) = match href.find([' ', '\t', '#']) {
        Some(pos) => (&href[..pos], &href[pos..]),
        None => (href, ""),
    };
    let lower = base.to_ascii_lowercase();
    let new_base = if lower.ends_with(".md") {
        format!("{}.{}", &base[..base.len() - 3], fmt.ext())
    } else if lower.ends_with(".markdown") {
        format!("{}.{}", &base[..base.len() - 9], fmt.ext())
    } else if lower.ends_with(".html") {
        format!("{}.{}", &base[..base.len() - 5], fmt.ext())
    } else {
        base.to_string()
    };
    format!("{}{}", new_base, tail)
}

fn convert_tag(inner: &str, cx: &Ctx) -> String {
    let clean = inner.trim();

    if let Some(id) = clean.strip_prefix('#') {
        if is_anchor(id) {
            return match cx.fmt {
                Format::Markdown => format!("<a id=\"{}\"></a>", id),
                Format::Latex => format!("\\phantomsection\\label{{{}}}", id),
            };
        }
    }

    if let Some(id) = clean.strip_prefix('=') {
        if is_anchor(id) {
            return match cx.fmt {
                Format::Markdown => format!("[{}](#{})", id, id),
                Format::Latex => format!("\\hyperref[{}]{{{}}}", id, latex_escape(id)),
            };
        }
    }

    if clean == "toc" {
        return match cx.fmt {
            Format::Markdown => TOC_SENTINEL.to_string(),
            Format::Latex => "\\tableofcontents".to_string(),
        };
    }

    if clean.starts_with("list.") || clean.starts_with("count.") {
        let kind = clean.split_whitespace().next().unwrap_or(clean);
        return match cx.fmt {
            Format::Markdown => format!("<!-- wiki:{} -->", kind),
            Format::Latex => format!("% wiki:{}", kind.replace('_', "\\_")),
        };
    }

    if let Some(rest) = clean.strip_prefix("author") {
        if rest.starts_with(char::is_whitespace) {
            if let Some(rendered) = render_author_tag(rest.trim(), cx) {
                return rendered;
            }
        }
    }

    if let Some(colon) = clean.find(':') {
        let topic = &clean[..colon];
        if is_anchor(topic) {
            let after = &clean[colon + 1..];
            let (raw_ref, label) = match after.find(':') {
                Some(c2) => {
                    let r = after[..c2].trim();
                    let l = after[c2 + 1..].trim();
                    (r, if l.is_empty() { r } else { l })
                }
                None => {
                    let r = after.trim();
                    (r, r)
                }
            };
            if !raw_ref.is_empty() {
                if topic == "page" {
                    let slug = raw_ref.replace('.', "/");
                    let target = format!("{}.{}", slug, cx.fmt.ext());
                    return render_link(label, &page_link(&target, cx), cx);
                }
                if topic == "def" {
                    let slug = slugify(raw_ref);
                    let anchor = format!(
                        "block-def-{}",
                        slug.replace(['/', '.'], "-")
                    );
                    return match cx.fmt {
                        Format::Markdown => {
                            format!("[{}](#{})", convert_inline(label, cx), anchor)
                        }
                        Format::Latex => format!(
                            "\\hyperref[{}]{{{}}}",
                            anchor,
                            convert_inline(label, cx)
                        ),
                    };
                }
                if let Some(target) = resolve_external_ref(topic, raw_ref, cx) {
                    return render_link(label, &target, cx);
                }
                if topic == "block" || topic == "diagram" || topic == "ref" {
                    return convert_inline(label, cx);
                }
            }
        }
    }

    format!("{{{{{}}}}}", inner)
}

/// Render a link to `target` (a slash-separated path relative to the wiki
/// content directory) from the exported location of the current page.
fn page_link(target: &str, cx: &Ctx) -> String {
    let to = cx
        .cfg
        .source_dir
        .join(target)
        .strip_prefix(&cx.root)
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|_| PathBuf::from(target));
    let from = cx
        .file
        .strip_prefix(&cx.root)
        .ok()
        .and_then(|rel| rel.parent())
        .unwrap_or_else(|| Path::new(""));
    relative_link(from, &to)
}

fn relative_link(from_dir: &Path, to: &Path) -> String {
    let from: Vec<&std::ffi::OsStr> = from_dir
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect();
    let to_parts: Vec<&std::ffi::OsStr> = to
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect();

    let common = from
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| a == b)
        .count();

    let mut out: Vec<String> = Vec::new();
    for _ in common..from.len() {
        out.push("..".to_string());
    }
    for part in &to_parts[common..] {
        out.push(part.to_string_lossy().into_owned());
    }
    if out.is_empty() {
        ".".to_string()
    } else {
        out.join("/")
    }
}

fn is_anchor(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn render_author_tag(args: &str, cx: &Ctx) -> Option<String> {
    let mut id = String::new();
    let mut name = String::new();
    let mut url = String::new();
    let mut has_target = false;

    for (k, v) in parse_kv_args(args) {
        match k.as_str() {
            "id" => {
                id = v;
                has_target = true;
            }
            "name" => {
                name = v;
                has_target = true;
            }
            "url" => url = v,
            _ => {}
        }
    }
    if !has_target {
        return None;
    }
    if name.is_empty() {
        if let Some((registered, registered_url)) = cx.omni.authors.get(&id) {
            name = registered.clone();
            if url.is_empty() {
                url = registered_url.clone();
            }
        }
    }
    if name.is_empty() {
        name = id.clone();
    }
    if name.is_empty() {
        return None;
    }
    if url.is_empty() {
        return Some(convert_inline(&name, cx));
    }
    Some(render_link(&name, &url, cx))
}

fn resolve_author(value: &str, cx: &Ctx) -> String {
    let value = value.trim();
    if let Some((name, _)) = cx.omni.authors.get(value) {
        return name.clone();
    }
    value.to_string()
}

fn resolve_external_ref(topic: &str, raw_ref: &str, cx: &Ctx) -> Option<String> {
    let ref_key = slugify(raw_ref);
    let suffix = format!("::{}::{}", topic, ref_key);
    let target = cx
        .omni
        .external_refs
        .iter()
        .find(|(k, _)| *k == &format!("{}::{}", topic, ref_key) || k.ends_with(&suffix))
        .map(|(_, v)| v.clone())?;

    if target.starts_with("http://") || target.starts_with("https://") {
        return Some(target);
    }
    if let Some(colon) = target.find(':') {
        let page = &target[..colon];
        let marker = &target[colon + 1..];
        let slug = page.replace('.', "/");
        let href = if marker.is_empty() {
            format!("{}.{}", slug, cx.fmt.ext())
        } else {
            format!("{}#{}", format!("{}.{}", slug, cx.fmt.ext()), marker)
        };
        return Some(href);
    }
    Some(format!("{}.{}", target.replace('.', "/"), cx.fmt.ext()))
}

fn find_char(chars: &[char], from: usize, needle: char) -> Option<usize> {
    (from..chars.len()).find(|&i| chars[i] == needle)
}

fn find_seq(chars: &[char], from: usize, needle: &[char; 2]) -> Option<usize> {
    if chars.len() < 2 {
        return None;
    }
    let last = chars.len() - 1;
    (from..last).find(|&i| chars[i] == needle[0] && chars[i + 1] == needle[1])
}

fn extract_attr(s: &str, key: &str) -> Option<String> {
    let pat = format!("{}=", key);
    let idx = s.find(&pat)?;
    let rest = &s[idx + pat.len()..];
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(stripped[..end].to_string())
    } else if let Some(stripped) = rest.strip_prefix('\'') {
        let end = stripped.find('\'')?;
        Some(stripped[..end].to_string())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == ',')
            .unwrap_or(rest.len());
        Some(rest[..end].to_string())
    }
}

fn split_attr_list(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in s.chars() {
        if let Some(q) = quote {
            cur.push(ch);
            if ch == q {
                quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
            cur.push(ch);
        } else if ch == ',' {
            let trimmed = cur.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn test_cfg() -> Config {
        Config {
            wiki_name: "test".to_string(),
            wiki_env: String::new(),
            wiki_dir: PathBuf::from("."),
            source_dir: PathBuf::from("content"),
            build_dir: PathBuf::from("dist"),
            template_dir: PathBuf::from("templates"),
            static_dir: PathBuf::from("static"),
            assets_dir: PathBuf::from("assets"),
            cache_dir: PathBuf::from("dist/.cache"),
            domain: String::new(),
            target_page: String::new(),
            jobs: 1,
            force_rebuild: false,
            clean_output: false,
            fresh_cache: false,
            hard_cache: false,
            force_restore: false,
            minify_html: false,
            build_year: "2026".to_string(),
            build_now: String::new(),
            build_date_iso: String::new(),
            export_target: String::new(),
            export_format: String::new(),
            export_out: String::new(),
        }
    }

    fn ctx(fmt: Format) -> Ctx<'static> {
        let cfg: &'static Config = Box::leak(Box::new(test_cfg()));
        let omni: &'static OmniEnv = Box::leak(Box::new(OmniEnv::default()));
        Ctx {
            cfg,
            omni,
            fmt,
            file: PathBuf::from("content/notes/intro.wiki"),
            root: PathBuf::from("content"),
            headings: RefCell::new(Vec::new()),
            assets: RefCell::new(Vec::new()),
        }
    }

    #[test]
    fn markdown_headings_and_emphasis() {
        let cx = ctx(Format::Markdown);
        let out = convert_document(
            "---\ntitle: Intro\n---\n# Hello\n\nThis is **bold** and _emph_.\n",
            &cx,
        );
        assert!(out.starts_with("---\ntitle: Intro\n---"));
        assert!(out.contains("# <a id=\"hello\"></a>Hello"));
        assert!(out.contains("**bold**"));
        assert!(out.contains("*emph*"));
    }

    #[test]
    fn latex_document_wraps_content() {
        let cx = ctx(Format::Latex);
        let out = convert_document("# Hello\n\nMath $x^2$ and **bold**.\n", &cx);
        assert!(out.contains("\\documentclass"));
        assert!(out.contains("\\section{Hello}"));
        assert!(out.contains("$x^2$"));
        assert!(out.contains("\\textbf{bold}"));
        assert!(out.trim_end().ends_with("\\end{document}"));
    }

    #[test]
    fn exports_code_and_tables() {
        let cx = ctx(Format::Markdown);
        let src = "{{ block.code lang=python }}\nprint(1)\n{{ block.end }}\n\n{{ block.table }}\nA    B\n---  ---\n1    2\n---\nCap\n{{ block.end }}\n";
        let out = convert_document(src, &cx);
        assert!(out.contains("```python\nprint(1)\n```"));
        assert!(out.contains("| A | B |"));
        assert!(out.contains("*Cap*"));
    }

    #[test]
    fn resolves_page_links_relative_to_the_export_root() {
        let cx = ctx(Format::Latex);
        let out = convert_document("See {{page:notes.intro:Intro}}.\n", &cx);
        assert!(out.contains("\\href{intro.tex}{Intro}"));

        let mut nested = ctx(Format::Markdown);
        nested.file = PathBuf::from("content/notes/deep/page.wiki");
        nested.root = PathBuf::from("content/notes");
        let out = convert_document("See {{page:notes.intro:Intro}}.\n", &nested);
        assert!(out.contains("[Intro](../intro.md)"));
    }

    #[test]
    fn unknown_tags_are_preserved() {
        let cx = ctx(Format::Markdown);
        let out = convert_document("{{ unknown:x }}\n", &cx);
        assert!(out.contains("unknown:x"));
    }

    #[test]
    fn frontmatter_metadata_is_merged_from_globals() {
        let cx = ctx(Format::Markdown);
        let src = "{{ block.globals }}\n:: title: Meta Title\n:: weight: 3\n{{ block.end }}\n\nBody\n";
        let out = convert_document(src, &cx);
        assert!(out.contains("title: Meta Title"));
        assert!(out.contains("weight: 3"));
        assert!(!out.contains("block.globals"));
    }

    #[test]
    fn toc_collects_headings_as_nested_list() {
        let cx = ctx(Format::Markdown);
        let out = convert_document("{{ toc }}\n\n# One\n\n## Two\n", &cx);
        assert!(out.contains("- [One](#one)"));
        assert!(out.contains("  - [Two](#two)"));
        assert!(out.contains("# <a id=\"one\"></a>One"));
    }

    #[test]
    fn anchors_and_topic_links_convert() {
        let cx = ctx(Format::Markdown);
        let out = convert_document(
            "{{#target}} {{=target}} {{page:notes.intro:Intro}} {{def:abstract-algebra.group}} {{ref:x}}\n",
            &cx,
        );
        assert!(out.contains("<a id=\"target\"></a>"));
        assert!(out.contains("[target](#target)"));
        assert!(out.contains("[Intro](intro.md)"));
        assert!(out.contains("[abstract-algebra.group](#block-def-abstract-algebra-group)"));
    }

    #[test]
    fn latex_escapes_specials_but_keeps_math() {
        let cx = ctx(Format::Latex);
        let out = convert_document("50% of a_b & $x_1^2$\n", &cx);
        assert!(out.contains("50\\% of a\\_b \\& $x_1^2$"));
    }

    #[test]
    fn containers_are_flattened() {
        let cx = ctx(Format::Markdown);
        let src = "{{ block.row }}\n:: item: id=left\n{{ block.text }}\n:: text: Left **cell**\n{{ block.end }}\n{{ block.end }}\n";
        let out = convert_document(src, &cx);
        assert!(out.contains("Left **cell**"));
        assert!(!out.contains("block.row"));
    }

    #[test]
    fn absolute_asset_paths_are_left_alone() {
        let cx = ctx(Format::Markdown);
        let src = "{{ block.image }}\n:: image: /_assets/pic.webp\n:: alt: Pic\n{{ block.end }}\n";
        let out = convert_document(src, &cx);
        assert!(out.contains("![Pic](/_assets/pic.webp)"));
    }

    #[test]
    fn local_assets_are_copied_next_to_the_export() {
        let dir = std::env::temp_dir().join(format!(
            "wiki-export-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let assets = dir.join("assets/notes");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(assets.join("pic.png"), b"png").unwrap();

        let cfg: &'static Config = Box::leak(Box::new(Config {
            assets_dir: dir.join("assets"),
            ..test_cfg()
        }));
        let omni: &'static OmniEnv = Box::leak(Box::new(OmniEnv::default()));
        let cx = Ctx {
            cfg,
            omni,
            fmt: Format::Markdown,
            file: PathBuf::from("content/notes/intro.wiki"),
            root: PathBuf::from("content"),
            headings: RefCell::new(Vec::new()),
            assets: RefCell::new(Vec::new()),
        };
        let out = convert_document(
            "{{ block.image }}\n:: image: ./pic\n:: alt: Pic\n{{ block.end }}\n",
            &cx,
        );
        assert!(out.contains("![Pic](./pic.png)"));
        let assets = cx.assets.borrow();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].1, "pic.png");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fenced_code_blocks_are_preserved() {
        let cx = ctx(Format::Markdown);
        let out = convert_document("```python\nprint(1)\n```\n", &cx);
        assert!(out.contains("```python\nprint(1)\n```"));

        let cx = ctx(Format::Latex);
        let out = convert_document("```python\nprint(1)\n```\n", &cx);
        assert!(out.contains("\\begin{verbatim}\nprint(1)\n\\end{verbatim}"));
    }

    #[test]
    fn quotes_hide_and_lists_convert() {
        let cx = ctx(Format::Markdown);
        let src = "{{ block.quote }}\n:: cite: Knuth\n:: text: Premature optimization.\n{{ block.end }}\n\n{{ block.hide }}\n:: title: More\n:: hide: hidden *text*\n{{ block.end }}\n\n1. one\n2. two\n";
        let out = convert_document(src, &cx);
        assert!(out.contains("> Premature optimization."));
        assert!(out.contains("> — Knuth"));
        assert!(out.contains("**More**"));
        assert!(out.contains("hidden *text*"));
        assert!(out.contains("1. one"));
    }

    #[test]
    fn latex_lists_and_code_compile_shapes() {
        let cx = ctx(Format::Latex);
        let src = "- alpha\n  - beta\n\n{{ block.code lang=rust }}\nfn main() {}\n{{ block.end }}\n";
        let out = convert_document(src, &cx);
        assert!(out.contains("\\begin{itemize}"));
        assert!(out.contains("\\item alpha"));
        assert!(out.contains("\\begin{verbatim}"));
        assert_eq!(out.matches("\\begin{itemize}").count(), 2);
        assert_eq!(out.matches("\\end{itemize}").count(), 2);
    }

    #[test]
    fn external_refs_resolve() {
        let cfg: &'static Config = Box::leak(Box::new(test_cfg()));
        let mut env = OmniEnv::default();
        let mut refs = HashMap::new();
        refs.insert(
            "test::::wiki::rust".to_string(),
            "https://www.rust-lang.org".to_string(),
        );
        env.external_refs = refs;
        let omni: &'static OmniEnv = Box::leak(Box::new(env));
        let cx = Ctx {
            cfg,
            omni,
            fmt: Format::Markdown,
            file: PathBuf::from("content/x.wiki"),
            root: PathBuf::from("content"),
            headings: RefCell::new(Vec::new()),
            assets: RefCell::new(Vec::new()),
        };
        let out = convert_document("{{wiki:rust:Rust}}\n", &cx);
        assert!(out.contains("[Rust](https://www.rust-lang.org)"));
    }
}
