use crate::model::{fnv1a_hash, parse_kv_args, parse_list_value, Config, OmniEnv};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Bundles {
    pub css: HashMap<String, String>,
    pub js: HashMap<String, String>,
}

pub fn bundle_key(items: &[String]) -> String {
    items.join("\u{1f}")
}

pub fn split_refs(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

fn is_external_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("//")
        || lower.starts_with("data:")
        || lower.starts_with("mailto:")
        || lower.starts_with("javascript:")
}

/// Keeps only the references that can actually be included: external URLs are
/// always kept, local paths only when the file can be resolved.
pub fn filter_existing_refs(cfg: &Config, items: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        if is_external_url(item) || resolve_static_file(cfg, item).is_some() {
            if !out.iter().any(|existing| existing == item) {
                out.push(item.to_string());
            }
        }
    }
    out
}

/// Returns the list items for an argument that may be either a bracketed list
/// or a legacy comma-separated string.
pub fn ref_items(value: &str) -> Vec<String> {
    parse_list_value(value).unwrap_or_else(|| split_refs(value))
}

fn clean_url(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url).trim()
}

/// Shared, built-in static assets shipped with the `wiki` tool. Projects
/// override files by providing the same relative path under their own static
/// directory.
pub fn default_static_dir(cfg: &Config) -> PathBuf {
    cfg.wiki_dir.join("assets").join("default")
}

fn resolve_static_file(cfg: &Config, url: &str) -> Option<PathBuf> {
    let clean = clean_url(url);
    if clean.is_empty() || is_external_url(clean) {
        return None;
    }
    let defaults = default_static_dir(cfg);

    if let Some(rel) = clean.strip_prefix("/_static/") {
        for base in [&cfg.static_dir, &defaults] {
            let p = base.join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(rel) = clean.strip_prefix("_static/") {
        for base in [&cfg.static_dir, &defaults] {
            let p = base.join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    let path = Path::new(clean);
    if path.is_absolute() {
        if path.is_file() {
            return Some(path.to_path_buf());
        }
    }

    let trimmed = clean.trim_start_matches('/');
    for base in [
        &cfg.static_dir,
        &cfg.assets_dir,
        &cfg.wiki_dir,
        &cfg.build_dir,
        &defaults,
    ] {
        let p = base.join(trimmed);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn collect_template_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        out.push(path.to_path_buf());
        return;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_template_files(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm") {
                out.push(p);
            }
        }
    }
}

fn template_files(cfg: &Config, omni: &OmniEnv) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_template_files(&cfg.template_dir, &mut files);
    for mapped in omni.templates.values() {
        let p = PathBuf::from(mapped);
        let p = if p.is_absolute() {
            p
        } else {
            cfg.wiki_dir.join(p)
        };
        collect_template_files(&p, &mut files);
    }
    files.sort();
    files.dedup();
    files
}

fn head_args(inner: &str) -> Option<&str> {
    let after = inner
        .strip_prefix("wiki.head")
        .or_else(|| inner.strip_prefix("head"))?;
    if after.is_empty() {
        Some("")
    } else if after.starts_with(char::is_whitespace) {
        Some(after.trim())
    } else {
        None
    }
}

fn scan_template_heads(
    cfg: &Config,
    text: &str,
    css_sets: &mut HashSet<String>,
    js_sets: &mut HashSet<String>,
) {
    let mut rem = text;
    while let Some(i1) = rem.find("{{") {
        let rest = &rem[i1 + 2..];
        let Some(i2) = rest.find("}}") else {
            break;
        };
        let inner = rest[..i2].trim();
        if let Some(args) = head_args(inner) {
            for (k, v) in parse_kv_args(args) {
                let items = filter_existing_refs(cfg, &ref_items(&v));
                if items.is_empty() {
                    continue;
                }
                match k.as_str() {
                    "css" => {
                        css_sets.insert(bundle_key(&items));
                    }
                    "js" => {
                        js_sets.insert(bundle_key(&items));
                    }
                    _ => {}
                }
            }
        }
        rem = &rest[i2 + 2..];
    }
}

fn bundle_rel_path(cfg: &Config, first: &Path, ext: &str, key: &str) -> PathBuf {
    let hash = fnv1a_hash(key.as_bytes());
    let stem = first
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("bundle");
    let filename = format!("{}.{:016x}.bundle.min.{}", stem, hash, ext);
    for base in [&cfg.static_dir, &default_static_dir(cfg)] {
        if let Ok(rel) = first.strip_prefix(base) {
            return rel
                .parent()
                .map(|p| p.join(&filename))
                .unwrap_or_else(|| PathBuf::from(&filename));
        }
    }
    PathBuf::from("bundles").join(filename)
}

fn write_if_changed(path: &Path, content: &str) -> bool {
    if let Ok(old) = fs::read_to_string(path) {
        if old == content {
            return false;
        }
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, content);
    true
}

pub fn prepare_bundles(cfg: &Config, omni: &OmniEnv) -> Bundles {
    let mut css_sets: HashSet<String> = HashSet::new();
    let mut js_sets: HashSet<String> = HashSet::new();

    for tf in template_files(cfg, omni) {
        if let Ok(text) = fs::read_to_string(&tf) {
            scan_template_heads(cfg, &text, &mut css_sets, &mut js_sets);
        }
    }

    let mut bundles = Bundles::default();
    let mut generated: Vec<String> = Vec::new();

    for key in css_sets {
        let items: Vec<String> = key.split('\u{1f}').map(|s| s.to_string()).collect();
        if let Some((rel_path, content)) = build_css_bundle(cfg, &items, &key) {
            let out_path = cfg.build_dir.join("_static").join(&rel_path);
            if write_if_changed(&out_path, &content) {
                println!("wiki:success: Bundled CSS -> {}", out_path.display());
            }
            let rel = rel_path.to_string_lossy().replace('\\', "/");
            let url = format!("/_static/{}", rel);
            generated.push(rel);
            bundles.css.insert(key, url);
        }
    }

    for key in js_sets {
        let items: Vec<String> = key.split('\u{1f}').map(|s| s.to_string()).collect();
        if let Some((rel_path, content)) = build_js_bundle(cfg, &items, &key) {
            let out_path = cfg.build_dir.join("_static").join(&rel_path);
            if write_if_changed(&out_path, &content) {
                println!("wiki:success: Bundled JS -> {}", out_path.display());
            }
            let rel = rel_path.to_string_lossy().replace('\\', "/");
            let url = format!("/_static/{}", rel);
            generated.push(rel);
            bundles.js.insert(key, url);
        }
    }

    cleanup_old_bundles(cfg, &generated);
    bundles
}

fn cleanup_old_bundles(cfg: &Config, current: &[String]) {
    let cache_path = cfg.cache_dir.join("rust_bundle_files");
    let old = fs::read_to_string(&cache_path).unwrap_or_default();
    let current_set: HashSet<&str> = current.iter().map(|s| s.as_str()).collect();
    for line in old.lines() {
        let line = line.trim();
        if line.is_empty() || current_set.contains(line) {
            continue;
        }
        let path = cfg.build_dir.join("_static").join(line);
        let _ = fs::remove_file(path);
    }
    let mut out = current.join("\n");
    out.push('\n');
    let _ = fs::write(cache_path, out);
}

fn entry_paths(cfg: &Config, items: &[String]) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::with_capacity(items.len());
    for item in items {
        paths.push(resolve_static_file(cfg, item)?);
    }
    Some(paths)
}

fn build_css_bundle(cfg: &Config, items: &[String], key: &str) -> Option<(PathBuf, String)> {
    let paths = entry_paths(cfg, items)?;
    let mut imports: Vec<String> = Vec::new();
    let mut body = String::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    for path in &paths {
        expand_css(cfg, path, &mut seen, &mut imports, &mut body, 0).ok()?;
    }

    let combined = if imports.is_empty() {
        body
    } else {
        format!("{}\n{}", imports.join("\n"), body)
    };
    let content = minify_css(&combined);
    // Include the rendered content in the filename so a content change produces
    // a new immutable URL instead of reusing the old bundle name.
    let hash_key = format!("{}\x1f{}", key, content);
    let rel_path = bundle_rel_path(cfg, &paths[0], "css", &hash_key);
    Some((rel_path, content))
}

fn resolve_css_import(cfg: &Config, base: &Path, spec: &str) -> Option<PathBuf> {
    let clean = clean_url(spec);
    if clean.is_empty() || is_external_url(clean) {
        return None;
    }
    if clean.starts_with('/') || clean.starts_with("_static/") {
        return resolve_static_file(cfg, clean);
    }
    let defaults = default_static_dir(cfg);
    let mut candidates: Vec<PathBuf> = Vec::new();
    // A project file always wins, including overrides of assets imported by a
    // default stylesheet (e.g. project css/blocks.css overriding the default).
    if let Ok(rel_base) = base.strip_prefix(&defaults) {
        candidates.push(cfg.static_dir.join(rel_base).join(clean));
    } else {
        candidates.push(base.join(clean));
    }
    candidates.push(cfg.static_dir.join(clean));
    candidates.push(base.join(clean));
    // And a project stylesheet can import files that only exist in the
    // built-in theme, using the same relative path.
    if let Ok(rel_base) = base.strip_prefix(&cfg.static_dir) {
        candidates.push(defaults.join(rel_base).join(clean));
    }
    candidates.push(defaults.join(clean));
    for p in candidates {
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn parse_css_import(text: &str, start: usize) -> Option<(usize, String, String, String)> {
    let bytes = text.as_bytes();
    let mut i = start + "@import".len();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'(' => depth += 1,
            b')' => depth -= 1,
            b';' if depth == 0 => {
                let end = i + 1;
                let raw = text[start..end].to_string();
                let content = text[start + "@import".len()..i].trim();
                let (spec, suffix) = parse_css_import_spec(content)?;
                return Some((end, spec, suffix, raw));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_css_import_spec(content: &str) -> Option<(String, String)> {
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    let lower = content.to_ascii_lowercase();
    if content.starts_with('(') && !lower.starts_with("url(") && content.ends_with(')') {
        return parse_css_import_spec(&content[1..content.len() - 1]);
    }
    if lower.starts_with("url(") {
        let bytes = content.as_bytes();
        let mut i = 4;
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'\'' | b'"' => quote = Some(b),
                b')' => {
                    let spec = strip_css_quotes(content[4..i].trim());
                    let suffix = content[i + 1..].trim().to_string();
                    return Some((spec, suffix));
                }
                _ => {}
            }
            i += 1;
        }
        return None;
    }
    if content.starts_with('"') || content.starts_with('\'') {
        let q = content.as_bytes()[0];
        let bytes = content.as_bytes();
        let mut i = 1;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                let spec = content[1..i].to_string();
                let suffix = content[i + 1..].trim().to_string();
                return Some((spec, suffix));
            }
            i += 1;
        }
        return None;
    }
    let mut end = 0usize;
    for (idx, c) in content.char_indices() {
        if c.is_whitespace() {
            end = idx;
            break;
        }
    }
    if end == 0 {
        Some((content.to_string(), String::new()))
    } else {
        Some((
            content[..end].to_string(),
            content[end..].trim().to_string(),
        ))
    }
}

fn strip_css_quotes(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 {
        let bytes = t.as_bytes();
        if (bytes[0] == b'"' && bytes[t.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[t.len() - 1] == b'\'')
        {
            return t[1..t.len() - 1].to_string();
        }
    }
    t.to_string()
}

fn expand_css(
    cfg: &Config,
    path: &Path,
    seen: &mut HashSet<PathBuf>,
    imports: &mut Vec<String>,
    body: &mut String,
    depth: usize,
) -> Result<(), ()> {
    if depth > 64 {
        return Err(());
    }
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(canonical) {
        return Ok(());
    }
    let text = fs::read_to_string(path).map_err(|_| ())?;
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut last = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'@'
            && text[i..].starts_with("@import")
            && text[i + 7..]
                .chars()
                .next()
                .map(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '(')
                .unwrap_or(false)
        {
            if let Some((end, spec, suffix, raw)) = parse_css_import(&text, i) {
                body.push_str(&text[last..i]);
                let local = if suffix.to_ascii_lowercase().starts_with("layer")
                    || suffix.to_ascii_lowercase().starts_with("supports")
                {
                    None
                } else {
                    resolve_css_import(cfg, path.parent().unwrap_or(Path::new(".")), &spec)
                };
                if let Some(local_path) = local {
                    let mut sub_body = String::new();
                    if expand_css(cfg, &local_path, seen, imports, &mut sub_body, depth + 1).is_ok()
                    {
                        if suffix.is_empty() {
                            body.push_str(&sub_body);
                        } else {
                            body.push_str(&format!("@media {}{{{}}}", suffix, sub_body));
                        }
                    } else {
                        imports.push(raw);
                    }
                } else {
                    imports.push(raw);
                }
                last = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    body.push_str(&text[last..]);
    Ok(())
}

fn minify_css(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'"' || b == b'\'' {
            let q = b;
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 1;
                    if i < bytes.len() {
                        i += char_len_at(input, i);
                    }
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += char_len_at(input, i);
            }
            out.push_str(&input[start..i]);
            continue;
        }
        if b.is_ascii_whitespace() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let prev = out.as_bytes().last().copied();
            let next = bytes.get(j).copied();
            let skip_before = matches!(next, Some(b'{' | b'}' | b';' | b',' | b'>' | b'~' | b')'));
            let skip_after = matches!(
                prev,
                Some(b'{' | b'}' | b';' | b',' | b'>' | b'~' | b':' | b'(')
            );
            if !skip_before && !skip_after && !out.is_empty() {
                out.push(' ');
            }
            i = j;
            continue;
        }
        if b.is_ascii() {
            out.push(b as char);
            i += 1;
        } else {
            let len = char_len_at(input, i);
            out.push_str(&input[i..i + len]);
            i += len;
        }
    }
    out.trim().to_string()
}

#[derive(Clone, Debug, PartialEq)]
enum JsKind {
    Ident,
    Number,
    Str,
    Template,
    Regex,
    Punct,
}

#[derive(Clone, Debug)]
struct JsToken {
    text: String,
    kind: JsKind,
    newline_before: bool,
    start: usize,
    end: usize,
}

fn char_len_at(src: &str, i: usize) -> usize {
    src[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1)
}

fn scan_string_end(src: &str, start: usize) -> usize {
    let bytes = src.as_bytes();
    let q = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 1;
            if i < bytes.len() {
                i += char_len_at(src, i);
            }
            continue;
        }
        if bytes[i] == q {
            return i + 1;
        }
        i += char_len_at(src, i);
    }
    bytes.len()
}

fn scan_template_expr_end(src: &str, mut i: usize) -> usize {
    let bytes = src.as_bytes();
    let mut depth = 1usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 1;
            if i < bytes.len() {
                i += char_len_at(src, i);
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            i = scan_string_end(src, i);
            continue;
        }
        if b == b'`' {
            i = scan_template_end(src, i);
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
        i += char_len_at(src, i);
    }
    bytes.len()
}

fn scan_template_end(src: &str, start: usize) -> usize {
    let bytes = src.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if i < bytes.len() {
                    i += char_len_at(src, i);
                }
            }
            b'`' => return i + 1,
            b'$' if i + 1 < bytes.len() && bytes[i + 1] == b'{' => {
                i = scan_template_expr_end(src, i + 2);
            }
            _ => i += char_len_at(src, i),
        }
    }
    bytes.len()
}

fn scan_regex_end(src: &str, start: usize) -> usize {
    let bytes = src.as_bytes();
    let mut i = start + 1;
    let mut in_class = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 2;
            continue;
        }
        if b == b'[' {
            in_class = true;
        } else if b == b']' {
            in_class = false;
        } else if b == b'/' && !in_class {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            return i;
        } else if b == b'\n' {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

fn regex_allowed(prev: Option<&JsToken>) -> bool {
    let Some(prev) = prev else {
        return true;
    };
    match prev.kind {
        JsKind::Ident => matches!(
            prev.text.as_str(),
            "return"
                | "throw"
                | "case"
                | "delete"
                | "void"
                | "typeof"
                | "instanceof"
                | "in"
                | "of"
                | "new"
                | "yield"
                | "await"
                | "else"
                | "do"
                | "if"
                | "while"
                | "for"
                | "switch"
                | "catch"
                | "with"
        ),
        JsKind::Punct => matches!(
            prev.text.as_str(),
            "(" | "["
                | "{"
                | ","
                | ";"
                | ":"
                | "?"
                | "="
                | "=="
                | "==="
                | "!="
                | "!=="
                | "!"
                | "&&"
                | "||"
                | "??"
                | "+"
                | "-"
                | "*"
                | "%"
                | "&"
                | "|"
                | "^"
                | "~"
                | "<"
                | ">"
                | "<="
                | ">="
                | "=>"
                | "+="
                | "-="
                | "*="
                | "/="
                | "%="
                | "&="
                | "|="
                | "^="
                | "**"
                | "<<"
                | ">>"
                | ">>>"
        ),
        _ => false,
    }
}

fn tokenize_js(src: &str) -> Vec<JsToken> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let mut newline = false;
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                if bytes[i] == b'\n' {
                    newline = true;
                }
                i += 1;
            }
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                newline = true;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    if bytes[i] == b'\n' {
                        newline = true;
                    }
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
            break;
        }
        if i >= bytes.len() {
            break;
        }

        let start = i;
        let b = bytes[i];
        let kind;

        if b == b'\'' || b == b'"' {
            i = scan_string_end(src, i);
            kind = JsKind::Str;
        } else if b == b'`' {
            i = scan_template_end(src, i);
            kind = JsKind::Template;
        } else if b == b'/' && regex_allowed(tokens.last()) {
            i = scan_regex_end(src, i);
            kind = JsKind::Regex;
        } else if b.is_ascii_digit()
            || (b == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_') {
                    i += 1;
                } else if matches!(c, b'+' | b'-')
                    && i > start
                    && matches!(bytes[i - 1], b'e' | b'E')
                {
                    i += 1;
                } else {
                    break;
                }
            }
            kind = JsKind::Number;
        } else if b.is_ascii_alphabetic() || matches!(b, b'_' | b'$') || !b.is_ascii() {
            i += char_len_at(src, i);
            while i < bytes.len() {
                let c = bytes[i];
                if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$') || !c.is_ascii() {
                    i += char_len_at(src, i);
                } else {
                    break;
                }
            }
            kind = JsKind::Ident;
        } else {
            const OPS: &[&str] = &[
                ">>>=", "===", "!==", "**=", "&&=", "||=", "??=", "<<=", ">>=", ">>>", "...", "=>",
                "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=",
                "%=", "&=", "|=", "^=", "**", "<<", ">>",
            ];
            let mut len = 1;
            for op in OPS {
                if src[i..].starts_with(op) {
                    len = op.len();
                    break;
                }
            }
            i += len;
            kind = JsKind::Punct;
        }

        tokens.push(JsToken {
            text: src[start..i].to_string(),
            kind,
            newline_before: newline,
            start,
            end: i,
        });
    }
    tokens
}

fn can_end_statement(tok: &JsToken) -> bool {
    match tok.kind {
        JsKind::Ident => !matches!(
            tok.text.as_str(),
            "if" | "else"
                | "for"
                | "while"
                | "do"
                | "switch"
                | "case"
                | "default"
                | "try"
                | "catch"
                | "finally"
                | "function"
                | "class"
                | "const"
                | "let"
                | "var"
                | "new"
                | "delete"
                | "typeof"
                | "void"
                | "instanceof"
                | "in"
                | "of"
                | "yield"
                | "await"
                | "import"
                | "export"
                | "return"
                | "throw"
                | "break"
                | "continue"
        ),
        JsKind::Number | JsKind::Str | JsKind::Template | JsKind::Regex => true,
        JsKind::Punct => matches!(tok.text.as_str(), ")" | "]" | "}" | "++" | "--"),
    }
}

fn can_start_statement(tok: &JsToken) -> bool {
    match tok.kind {
        JsKind::Ident | JsKind::Number | JsKind::Str | JsKind::Template | JsKind::Regex => true,
        JsKind::Punct => matches!(
            tok.text.as_str(),
            "(" | "[" | "{" | "!" | "~" | "+" | "-" | "++" | "--"
        ),
    }
}

fn needs_newline(prev: &JsToken, curr: &JsToken) -> bool {
    if !curr.newline_before {
        return false;
    }
    if matches!(
        prev.text.as_str(),
        "return" | "throw" | "break" | "continue" | "yield" | "await"
    ) {
        return true;
    }
    can_end_statement(prev) && can_start_statement(curr)
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || !b.is_ascii()
}

fn needs_space(prev: &JsToken, curr: &JsToken) -> bool {
    let pb = prev.text.as_bytes().last().copied().unwrap_or(0);
    let cb = curr.text.as_bytes().first().copied().unwrap_or(0);
    if is_word_char(pb) && is_word_char(cb) {
        return true;
    }
    if matches!(
        (prev.text.as_str(), curr.text.as_str()),
        ("+", "+") | ("-", "-")
    ) {
        return true;
    }
    if prev.text.ends_with('/') && (curr.text.starts_with('/') || curr.text.starts_with('*')) {
        return true;
    }
    if prev.kind == JsKind::Number && curr.text.starts_with('.') {
        return true;
    }
    false
}

fn emit_js_tokens(tokens: &[JsToken]) -> String {
    let mut out = String::new();
    for (i, tok) in tokens.iter().enumerate() {
        if i > 0 {
            let prev = &tokens[i - 1];
            if needs_newline(prev, tok) {
                out.push('\n');
            } else if needs_space(prev, tok) {
                out.push(' ');
            }
        }
        out.push_str(&tok.text);
    }
    out
}

fn minify_js(src: &str) -> String {
    emit_js_tokens(&tokenize_js(src))
}

fn resolve_js_specifier(cfg: &Config, base: &Path, spec: &str) -> Option<PathBuf> {
    let clean = clean_url(spec);
    if clean.is_empty() || is_external_url(clean) {
        return None;
    }
    if clean.starts_with('/') || clean.starts_with("_static/") {
        return resolve_static_file(cfg, clean);
    }
    let defaults = default_static_dir(cfg);
    let mut roots: Vec<PathBuf> = Vec::new();
    // A project file always wins, including overrides of modules imported by a
    // default script (e.g. project js/search.js overriding the default).
    if let Ok(rel_base) = base.strip_prefix(&defaults) {
        roots.push(cfg.static_dir.join(rel_base));
    } else {
        roots.push(base.to_path_buf());
    }
    roots.push(base.to_path_buf());
    // And a project script can import modules that only exist in the built-in
    // theme, using the same relative path.
    if let Ok(rel_base) = base.strip_prefix(&cfg.static_dir) {
        roots.push(defaults.join(rel_base));
    }
    roots.push(defaults);
    roots.dedup();
    for root in roots {
        for p in [
            root.join(clean),
            root.join(format!("{}.js", clean)),
            root.join(clean).join("index.js"),
        ] {
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn module_specifiers(src: &str) -> Vec<String> {
    let tokens = tokenize_js(src);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.kind == JsKind::Ident && (tok.text == "import" || tok.text == "export") {
            let next = tokens.get(i + 1);
            let dynamic = tok.text == "import"
                && next
                    .map(|t| t.text == "(" || t.text == ".")
                    .unwrap_or(false);
            if !dynamic {
                if let Some(end) = find_statement_end(&tokens, i + 1) {
                    let slice = &tokens[i + 1..end];
                    let from_idx = slice.iter().position(|t| t.text == "from");
                    let spec_idx = if let Some(fi) = from_idx {
                        slice[fi + 1..]
                            .iter()
                            .position(|t| t.kind == JsKind::Str)
                            .map(|p| fi + 1 + p)
                    } else if tok.text == "import" {
                        slice.iter().position(|t| t.kind == JsKind::Str)
                    } else {
                        None
                    };
                    if let Some(si) = spec_idx {
                        if let Some(spec) = slice.get(si) {
                            out.push(strip_js_string(&spec.text));
                        }
                    }
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn strip_js_string(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 {
        let b = t.as_bytes();
        if (b[0] == b'"' && b[t.len() - 1] == b'"')
            || (b[0] == b'\'' && b[t.len() - 1] == b'\'')
            || (b[0] == b'`' && b[t.len() - 1] == b'`')
        {
            return t[1..t.len() - 1].to_string();
        }
    }
    t.to_string()
}

fn find_statement_end(tokens: &[JsToken], start: usize) -> Option<usize> {
    let mut par = 0i32;
    let mut brace = 0i32;
    let mut brack = 0i32;
    for i in start..tokens.len() {
        match tokens[i].text.as_str() {
            "(" => par += 1,
            ")" => par -= 1,
            "{" => brace += 1,
            "}" => brace -= 1,
            "[" => brack += 1,
            "]" => brack -= 1,
            ";" if par == 0 && brace == 0 && brack == 0 => return Some(i),
            _ => {}
        }
        if par < 0 || brace < 0 || brack < 0 {
            break;
        }
    }
    None
}

fn find_block_end(tokens: &[JsToken], start: usize) -> Option<usize> {
    let mut depth = 0i32;
    for i in start..tokens.len() {
        match tokens[i].text.as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_declaration_end(tokens: &[JsToken], start: usize) -> Option<usize> {
    let mut i = start;
    if tokens.get(i).map(|t| t.text.as_str()) == Some("async") {
        i += 1;
    }
    match tokens.get(i).map(|t| t.text.as_str()) {
        Some("function") => {
            i += 1;
            if tokens.get(i).map(|t| t.text.as_str()) == Some("*") {
                i += 1;
            }
            let mut par = 0i32;
            while i < tokens.len() {
                match tokens[i].text.as_str() {
                    "(" => par += 1,
                    ")" => par -= 1,
                    "{" if par == 0 => return find_block_end(tokens, i),
                    _ => {}
                }
                i += 1;
            }
            None
        }
        Some("class") => {
            i += 1;
            while i < tokens.len() {
                if tokens[i].text == "{" {
                    return find_block_end(tokens, i);
                }
                i += 1;
            }
            None
        }
        Some("const") | Some("let") | Some("var") => find_statement_end(tokens, i + 1),
        _ => find_statement_end(tokens, i),
    }
}

fn parse_named_list(tokens: &[JsToken], open: usize) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut i = open + 1;
    let mut item: Vec<&JsToken> = Vec::new();
    while i < tokens.len() {
        if tokens[i].text == "}" {
            if !item.is_empty() {
                push_named_item(&mut out, &item)?;
            }
            return Some(out);
        }
        if tokens[i].text == "," {
            if !item.is_empty() {
                push_named_item(&mut out, &item)?;
                item.clear();
            }
        } else {
            item.push(&tokens[i]);
        }
        i += 1;
    }
    None
}

fn push_named_item(out: &mut Vec<(String, String)>, item: &[&JsToken]) -> Option<()> {
    if item.len() == 1 {
        out.push((item[0].text.clone(), item[0].text.clone()));
        return Some(());
    }
    if item.len() == 3 && item[1].text == "as" {
        out.push((item[0].text.clone(), item[2].text.clone()));
        return Some(());
    }
    None
}

fn transform_import(
    tokens: &[JsToken],
    start: usize,
    end: usize,
    current_path: &Path,
    cfg: &Config,
    module_ids: &HashMap<PathBuf, usize>,
) -> Result<String, ()> {
    let slice = &tokens[start..end];
    let from_idx = slice.iter().position(|t| t.text == "from");
    let (clause, spec_tok) = if let Some(fi) = from_idx {
        (
            &slice[..fi],
            slice
                .get(fi + 1)
                .filter(|t| t.kind == JsKind::Str)
                .ok_or(())?,
        )
    } else if let Some(spec) = slice.first().filter(|t| t.kind == JsKind::Str) {
        (&slice[..0], spec)
    } else {
        return Err(());
    };

    let spec = strip_js_string(&spec_tok.text);
    if is_external_url(&spec) {
        return Err(());
    }
    let path = resolve_js_specifier(cfg, current_path.parent().unwrap_or(Path::new(".")), &spec)
        .ok_or(())?;
    let canonical = fs::canonicalize(&path).unwrap_or(path);
    let id = *module_ids.get(&canonical).ok_or(())?;
    let mut out = String::new();
    let temp = format!("__m{}", start);
    out.push_str(&format!("var {} = __require({});", temp, id));

    if clause.is_empty() {
        return Ok(out);
    }

    let mut idx = 0usize;
    if clause[0].text == "*" {
        if clause.get(1).map(|t| t.text.as_str()) == Some("as") {
            let name = clause.get(2).ok_or(())?.text.clone();
            out.push_str(&format!("var {} = {};", name, temp));
        } else {
            return Err(());
        }
        return Ok(out);
    }
    if clause[0].text == "{" {
        let named = parse_named_list(clause, 0).ok_or(())?;
        out.push_str("var {");
        for (i, (orig, local)) in named.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            if orig == local {
                out.push_str(orig);
            } else {
                out.push_str(&format!("{}:{}", orig, local));
            }
        }
        out.push_str(&format!("}} = {};", temp));
        return Ok(out);
    }

    let default_name = clause[0].text.clone();
    out.push_str(&format!("var {} = {}.default;", default_name, temp));
    idx += 1;
    if clause.get(idx).map(|t| t.text.as_str()) == Some(",") {
        idx += 1;
        if clause.get(idx).map(|t| t.text.as_str()) == Some("*") {
            if clause.get(idx + 1).map(|t| t.text.as_str()) == Some("as") {
                let name = clause.get(idx + 2).ok_or(())?.text.clone();
                out.push_str(&format!("var {} = {};", name, temp));
            } else {
                return Err(());
            }
        } else if clause.get(idx).map(|t| t.text.as_str()) == Some("{") {
            let named = parse_named_list(clause, idx).ok_or(())?;
            out.push_str("var {");
            for (i, (orig, local)) in named.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if orig == local {
                    out.push_str(orig);
                } else {
                    out.push_str(&format!("{}:{}", orig, local));
                }
            }
            out.push_str(&format!("}} = {};", temp));
        } else {
            return Err(());
        }
    }
    Ok(out)
}

fn transform_export(
    tokens: &[JsToken],
    start: usize,
    src: &str,
    current_path: &Path,
    cfg: &Config,
    module_ids: &HashMap<PathBuf, usize>,
) -> Result<(String, usize), ()> {
    let mut i = start + 1;
    let first = tokens.get(i).ok_or(())?.text.clone();

    if first == "default" {
        i += 1;
        let decl_start = i;
        let decl_first = tokens.get(i).map(|t| t.text.as_str()).unwrap_or("");
        let is_decl = decl_first == "function"
            || decl_first == "class"
            || (decl_first == "async"
                && tokens.get(i + 1).map(|t| t.text.as_str()) == Some("function"));
        if is_decl {
            let end = find_declaration_end(tokens, i).ok_or(())?;
            let raw = src[tokens[decl_start].start..tokens[end - 1].end]
                .trim()
                .to_string();
            let name_idx = if decl_first == "async" { i + 2 } else { i + 1 };
            let mut ni = name_idx;
            if tokens.get(ni).map(|t| t.text.as_str()) == Some("function") {
                ni += 1;
                if tokens.get(ni).map(|t| t.text.as_str()) == Some("*") {
                    ni += 1;
                }
            } else if tokens.get(ni).map(|t| t.text.as_str()) == Some("class") {
                ni += 1;
            }
            let name = tokens
                .get(ni)
                .filter(|t| t.kind == JsKind::Ident)
                .map(|t| t.text.clone());
            let mut out = raw;
            if let Some(name) = name {
                out.push_str(&format!("module.exports.default={};", name));
            } else {
                out = format!("module.exports.default={};", out);
            }
            return Ok((out, end));
        }
        let end = find_statement_end(tokens, i).ok_or(())?;
        let raw = src[tokens[i].start..tokens[end - 1].end].trim().to_string();
        return Ok((format!("module.exports.default={};", raw), end));
    }

    if first == "function" || first == "class" || first == "async" {
        let end = find_declaration_end(tokens, i).ok_or(())?;
        let raw = src[tokens[i].start..tokens[end - 1].end].trim().to_string();
        let mut ni = i;
        if tokens.get(ni).map(|t| t.text.as_str()) == Some("async") {
            ni += 1;
        }
        if tokens.get(ni).map(|t| t.text.as_str()) == Some("function") {
            ni += 1;
            if tokens.get(ni).map(|t| t.text.as_str()) == Some("*") {
                ni += 1;
            }
        } else if tokens.get(ni).map(|t| t.text.as_str()) == Some("class") {
            ni += 1;
        }
        let name = tokens.get(ni).ok_or(())?.text.clone();
        return Ok((format!("{}module.exports.{}={};", raw, name, name), end));
    }

    if matches!(first.as_str(), "const" | "let" | "var") {
        let end = find_statement_end(tokens, i).ok_or(())?;
        let raw = src[tokens[i].start..tokens[end - 1].end].trim().to_string();
        let mut names = Vec::new();
        let mut idx = i + 1;
        let mut expect_name = true;
        let mut par = 0i32;
        let mut brace = 0i32;
        let mut brack = 0i32;
        while idx < end {
            match tokens[idx].text.as_str() {
                "(" => par += 1,
                ")" => par -= 1,
                "{" => {
                    if expect_name {
                        return Err(());
                    }
                    brace += 1;
                }
                "}" => brace -= 1,
                "[" => {
                    if expect_name {
                        return Err(());
                    }
                    brack += 1;
                }
                "]" => brack -= 1,
                "," if par == 0 && brace == 0 && brack == 0 => expect_name = true,
                _ => {
                    if expect_name && par == 0 && brace == 0 && brack == 0 {
                        if tokens[idx].kind != JsKind::Ident {
                            return Err(());
                        }
                        names.push(tokens[idx].text.clone());
                        expect_name = false;
                    }
                }
            }
            idx += 1;
        }
        let mut out = format!("{};", raw);
        for name in names {
            out.push_str(&format!("module.exports.{}={};", name, name));
        }
        return Ok((out, end));
    }

    if first == "{" {
        let close = {
            let mut j = i;
            while j < tokens.len() && tokens[j].text != "}" {
                j += 1;
            }
            if j >= tokens.len() {
                return Err(());
            }
            j
        };
        let named = parse_named_list(tokens, i).ok_or(())?;
        let after = tokens
            .get(close + 1)
            .map(|t| t.text.as_str())
            .unwrap_or(";");
        if after == "from" {
            let spec_tok = tokens.get(close + 2).ok_or(())?;
            if spec_tok.kind != JsKind::Str {
                return Err(());
            }
            let end = find_statement_end(tokens, close + 2).ok_or(())?;
            let spec = strip_js_string(&spec_tok.text);
            let path =
                resolve_js_specifier(cfg, current_path.parent().unwrap_or(Path::new(".")), &spec)
                    .ok_or(())?;
            let canonical = fs::canonicalize(&path).unwrap_or(path);
            let id = *module_ids.get(&canonical).ok_or(())?;
            let temp = format!("__m{}", start);
            let mut out = format!("var {} = __require({});", temp, id);
            for (orig, exported) in named {
                out.push_str(&format!("module.exports.{}= {}.{};", exported, temp, orig));
            }
            return Ok((out, end));
        }
        let end = find_statement_end(tokens, i).ok_or(())?;
        let mut out = String::new();
        for (orig, exported) in named {
            out.push_str(&format!("module.exports.{}= {};", exported, orig));
        }
        return Ok((out, end));
    }

    if first == "*" {
        let mut idx = i + 1;
        let mut namespace = None;
        if tokens.get(idx).map(|t| t.text.as_str()) == Some("as") {
            namespace = tokens.get(idx + 1).map(|t| t.text.clone());
            idx += 2;
        }
        if tokens.get(idx).map(|t| t.text.as_str()) != Some("from") {
            return Err(());
        }
        let spec_tok = tokens.get(idx + 1).ok_or(())?;
        if spec_tok.kind != JsKind::Str {
            return Err(());
        }
        let end = find_statement_end(tokens, idx + 1).ok_or(())?;
        let spec = strip_js_string(&spec_tok.text);
        let path =
            resolve_js_specifier(cfg, current_path.parent().unwrap_or(Path::new(".")), &spec)
                .ok_or(())?;
        let canonical = fs::canonicalize(&path).unwrap_or(path);
        let id = *module_ids.get(&canonical).ok_or(())?;
        if let Some(ns) = namespace {
            return Ok((format!("module.exports.{} = __require({});", ns, id), end));
        }
        return Ok((
            format!("Object.assign(module.exports, __require({}));", id),
            end,
        ));
    }

    Err(())
}

fn transform_module(
    src: &str,
    tokens: &[JsToken],
    current_path: &Path,
    cfg: &Config,
    module_ids: &HashMap<PathBuf, usize>,
) -> Result<String, ()> {
    let mut out = String::new();
    let mut last_end = 0usize;
    let mut depth = 0i32;
    let mut i = 0usize;

    while i < tokens.len() {
        let tok = &tokens[i];
        if depth == 0 && tok.kind == JsKind::Ident && (tok.text == "import" || tok.text == "export")
        {
            let next = tokens.get(i + 1);
            let dynamic = tok.text == "import"
                && next
                    .map(|t| t.text == "(" || t.text == ".")
                    .unwrap_or(false);
            if !dynamic {
                out.push_str(&src[last_end..tok.start]);
                if tok.text == "import" {
                    let end = find_statement_end(tokens, i + 1).ok_or(())?;
                    out.push_str(&transform_import(
                        tokens,
                        i + 1,
                        end,
                        current_path,
                        cfg,
                        module_ids,
                    )?);
                    last_end = tokens[end].end;
                    i = end + 1;
                    continue;
                } else {
                    let (replacement, end) =
                        transform_export(tokens, i, src, current_path, cfg, module_ids)?;
                    out.push_str(&replacement);
                    last_end = tokens[end - 1].end;
                    i = end;
                    continue;
                }
            }
        }
        if tok.text == "{" {
            depth += 1;
        } else if tok.text == "}" {
            depth -= 1;
        }
        i += 1;
    }
    out.push_str(&src[last_end..]);
    Ok(out)
}

fn collect_js_modules(
    cfg: &Config,
    path: &Path,
    modules: &mut HashMap<PathBuf, (usize, String)>,
    order: &mut Vec<PathBuf>,
    visiting: &mut HashSet<PathBuf>,
    next_id: &mut usize,
) -> Result<(), ()> {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if modules.contains_key(&canonical) {
        return Ok(());
    }
    if !visiting.insert(canonical.clone()) {
        return Err(());
    }
    let src = fs::read_to_string(&canonical).map_err(|_| ())?;
    let specs = module_specifiers(&src);
    for spec in specs {
        if let Some(dep) =
            resolve_js_specifier(cfg, canonical.parent().unwrap_or(Path::new(".")), &spec)
        {
            collect_js_modules(cfg, &dep, modules, order, visiting, next_id)?;
        }
    }
    visiting.remove(&canonical);
    let id = *next_id;
    *next_id += 1;
    modules.insert(canonical.clone(), (id, src));
    order.push(canonical);
    Ok(())
}

fn build_js_bundle(cfg: &Config, items: &[String], key: &str) -> Option<(PathBuf, String)> {
    let paths = entry_paths(cfg, items)?;
    let mut modules: HashMap<PathBuf, (usize, String)> = HashMap::new();
    let mut order: Vec<PathBuf> = Vec::new();
    let mut visiting: HashSet<PathBuf> = HashSet::new();
    let mut next_id = 0usize;

    for path in &paths {
        collect_js_modules(
            cfg,
            path,
            &mut modules,
            &mut order,
            &mut visiting,
            &mut next_id,
        )
        .ok()?;
    }

    let module_ids: HashMap<PathBuf, usize> = modules
        .iter()
        .map(|(path, (id, _))| (path.clone(), *id))
        .collect();

    let mut bodies = Vec::new();
    for path in &order {
        let (id, src) = &modules[path];
        let tokens = tokenize_js(src);
        let has_module_syntax = tokens
            .iter()
            .any(|t| t.kind == JsKind::Ident && (t.text == "import" || t.text == "export"));
        let transformed = if has_module_syntax {
            transform_module(src, &tokens, path, cfg, &module_ids).ok()?
        } else {
            src.clone()
        };
        bodies.push(format!(
            "__mods[{}]=function(module,exports,__require){{\"use strict\";\n{}\n}};",
            id, transformed
        ));
    }

    let mut out = String::from(
        "(function(){var __mods={};var __cache={};function __require(id){if(__cache[id])return __cache[id].exports;var m=__cache[id]={exports:{}};__mods[id](m,m.exports,__require);return m.exports;}\n",
    );
    for body in bodies {
        out.push_str(&body);
        out.push('\n');
    }
    for path in &paths {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let id = module_ids.get(&canonical)?;
        out.push_str(&format!("__require({});\n", id));
    }
    out.push_str("})();");

    let content = minify_js(&out);
    // Content-addressed bundle name: a JS change produces a new URL, which is
    // safe to cache immutably.
    let hash_key = format!("{}\x1f{}", key, content);
    let rel_path = bundle_rel_path(cfg, &paths[0], "js", &hash_key);
    Some((rel_path, content))
}
