use crate::model::{fnv1a_hash, parse_kv_args, PageMeta};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

/// The page output depends on the hierarchy: menu, breadcrumb, featured pages.
pub const DEP_HIERARCHY: u8 = 1;
/// The page output depends on page metadata: listings, counts, related pages.
pub const DEP_LISTING: u8 = 2;
/// The page output depends on the cross-reference map: `{{type:key:label}}`.
pub const DEP_REFS: u8 = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageDep {
    pub meta_sig: u64,
    pub flags: u8,
    pub scope_sig: u64,
    pub scopes: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DepCache {
    pub complete: bool,
    pub hierarchy_sig: u64,
    pub listing_sig: u64,
    pub refs_sig: u64,
    pub pages: HashMap<String, PageDep>,
}

impl DepCache {
    pub fn load(path: &Path) -> Self {
        let text = fs::read_to_string(path).unwrap_or_default();
        let mut lines = text.lines();
        if lines.next() != Some("WIKI_DEPS\t1") {
            return Self::default();
        }
        let mut cache = Self::default();
        for line in lines {
            if let Some(rest) = line.strip_prefix("C\t") {
                cache.complete = rest.trim() == "1";
            } else if let Some(rest) = line.strip_prefix("H\t") {
                cache.hierarchy_sig = parse_hex(rest);
            } else if let Some(rest) = line.strip_prefix("L\t") {
                cache.listing_sig = parse_hex(rest);
            } else if let Some(rest) = line.strip_prefix("R\t") {
                cache.refs_sig = parse_hex(rest);
            } else if let Some(rest) = line.strip_prefix("P\t") {
                let mut parts = rest.splitn(5, '\t');
                if let (Some(slug), Some(meta), Some(flags)) =
                    (parts.next(), parts.next(), parts.next())
                {
                    let scope_sig = parts.next().map(parse_hex).unwrap_or(0);
                    let scopes = parts
                        .next()
                        .map(|s| {
                            s.split('\u{1e}')
                                .filter(|v| !v.is_empty())
                                .map(|v| v.to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    cache.pages.insert(
                        slug.to_string(),
                        PageDep {
                            meta_sig: parse_hex(meta),
                            flags: flags.parse().unwrap_or(0),
                            scope_sig,
                            scopes,
                        },
                    );
                }
            }
        }
        cache
    }

    pub fn save(&self, path: &Path) {
        let mut out = String::from("WIKI_DEPS\t1\n");
        out.push_str(&format!("C\t{}\n", if self.complete { 1 } else { 0 }));
        out.push_str(&format!("H\t{:016x}\n", self.hierarchy_sig));
        out.push_str(&format!("L\t{:016x}\n", self.listing_sig));
        out.push_str(&format!("R\t{:016x}\n", self.refs_sig));

        let mut slugs: Vec<&String> = self.pages.keys().collect();
        slugs.sort();
        for slug in slugs {
            let dep = &self.pages[slug];
            out.push_str(&format!(
                "P\t{}\t{:016x}\t{}\t{:016x}\t{}\n",
                slug,
                dep.meta_sig,
                dep.flags,
                dep.scope_sig,
                dep.scopes.join("\u{1e}")
            ));
        }

        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, out);
    }
}

fn parse_hex(value: &str) -> u64 {
    u64::from_str_radix(value.trim(), 16).unwrap_or(0)
}

fn push_field(buf: &mut String, value: &str) {
    buf.push_str(value);
    buf.push('\u{1f}');
}

fn sorted_slugs(page_meta: &HashMap<String, PageMeta>) -> Vec<&String> {
    let mut slugs: Vec<&String> = page_meta.keys().collect();
    slugs.sort();
    slugs
}

pub fn page_meta_signature(pm: &PageMeta) -> u64 {
    let mut buf = String::new();
    push_field(&mut buf, &pm.slug);
    push_field(&mut buf, &pm.file_path.to_string_lossy());
    push_field(&mut buf, &pm.title);
    push_field(&mut buf, &pm.weight);
    push_field(&mut buf, &pm.implicit_weight);
    push_field(&mut buf, &pm.template);
    push_field(&mut buf, &pm.tags);
    push_field(&mut buf, &pm.thumb);
    push_field(&mut buf, &pm.related);
    push_field(&mut buf, &pm.author);
    push_field(&mut buf, &pm.partials);

    let mut vars: Vec<(&String, &String)> = pm.vars.iter().collect();
    vars.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in vars {
        push_field(&mut buf, k);
        push_field(&mut buf, v);
    }

    let mut block_types: Vec<&String> = pm.block_types.iter().collect();
    block_types.sort();
    for bt in block_types {
        push_field(&mut buf, bt);
    }

    let mut title_keys: Vec<(&String, &String)> = pm.block_title_keys.iter().collect();
    title_keys.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in title_keys {
        push_field(&mut buf, k);
        push_field(&mut buf, v);
    }

    fnv1a_hash(buf.as_bytes())
}

pub fn hierarchy_signature(
    pages: &[String],
    page_meta: &HashMap<String, PageMeta>,
    dir_weights: &HashMap<String, String>,
    is_dir_page: &HashSet<String>,
    dir_best_page: &HashMap<String, String>,
    sorted_pages_leaf_first: &[String],
) -> u64 {
    let mut buf = String::new();
    let mut slugs: Vec<&String> = pages.iter().collect();
    slugs.sort();
    for slug in slugs {
        push_field(&mut buf, slug);
        if let Some(pm) = page_meta.get(slug) {
            push_field(&mut buf, &pm.title);
            push_field(&mut buf, &pm.weight);
            push_field(&mut buf, &pm.implicit_weight);
        }
    }

    let mut dir_weights: Vec<(&String, &String)> = dir_weights.iter().collect();
    dir_weights.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in dir_weights {
        push_field(&mut buf, k);
        push_field(&mut buf, v);
    }

    let mut dir_pages: Vec<&String> = is_dir_page.iter().collect();
    dir_pages.sort();
    for p in dir_pages {
        push_field(&mut buf, p);
    }

    let mut best_pages: Vec<(&String, &String)> = dir_best_page.iter().collect();
    best_pages.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in best_pages {
        push_field(&mut buf, k);
        push_field(&mut buf, v);
    }

    for p in sorted_pages_leaf_first {
        push_field(&mut buf, p);
    }

    fnv1a_hash(buf.as_bytes())
}

pub fn listing_signature(
    page_meta: &HashMap<String, PageMeta>,
    dir_weights: &HashMap<String, String>,
) -> u64 {
    let mut buf = String::new();
    for slug in sorted_slugs(page_meta) {
        let pm = &page_meta[slug];
        push_field(&mut buf, slug);
        push_field(&mut buf, &format!("{:016x}", page_meta_signature(pm)));
        push_field(&mut buf, &pm.file_path.to_string_lossy());
    }

    let mut dir_weights: Vec<(&String, &String)> = dir_weights.iter().collect();
    dir_weights.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in dir_weights {
        push_field(&mut buf, k);
        push_field(&mut buf, v);
    }

    fnv1a_hash(buf.as_bytes())
}

pub struct ScopeIndex {
    source_dir: std::path::PathBuf,
    dir_hash: HashMap<std::path::PathBuf, u64>,
}

impl ScopeIndex {
    pub fn new(page_meta: &HashMap<String, PageMeta>, source_dir: &Path) -> Self {
        use std::path::PathBuf;
        let source_dir = source_dir.to_path_buf();
        let mut children: HashMap<PathBuf, Vec<(String, u64)>> = HashMap::new();
        let mut dirs: HashSet<PathBuf> = HashSet::new();
        for pm in page_meta.values() {
            let parent = pm.file_path.parent().unwrap_or(&source_dir).to_path_buf();
            let name = pm
                .file_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            children.entry(parent.clone()).or_default().push((name, pm.hash));
            let mut cur = parent;
            loop {
                dirs.insert(cur.clone());
                if cur == source_dir {
                    break;
                }
                let Some(next) = cur.parent() else { break };
                if !next.starts_with(&source_dir) {
                    break;
                }
                cur = next.to_path_buf();
            }
        }

        let mut ordered: Vec<PathBuf> = dirs.into_iter().collect();
        ordered.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        let mut dir_hash: HashMap<PathBuf, u64> = HashMap::new();
        for dir in ordered {
            let mut entries = children.remove(&dir).unwrap_or_default();
            let mut subdirs: Vec<(String, u64)> = Vec::new();
            if let Ok(list) = std::fs::read_dir(&dir) {
                for entry in list.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        if let Some(h) = dir_hash.get(&path) {
                            if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                                subdirs.push((name.to_string(), *h));
                            }
                        }
                    }
                }
            }
            entries.extend(subdirs);
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut buf = String::new();
            for (name, hash) in entries {
                push_field(&mut buf, &name);
                push_field(&mut buf, &format!("{:016x}", hash));
            }
            let h = fnv1a_hash(buf.as_bytes());
            if let Some(parent) = dir.parent() {
                if parent.starts_with(&source_dir) && parent != dir {
                    children
                        .entry(parent.to_path_buf())
                        .or_default()
                        .push((
                            dir.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string(),
                            h,
                        ));
                }
            }
            dir_hash.insert(dir, h);
        }

        Self {
            source_dir,
            dir_hash,
        }
    }

    pub fn signature(&self, scopes: &[String], page_meta: &HashMap<String, PageMeta>) -> u64 {
        if scopes.is_empty() {
            return 0;
        }
        let mut buf = String::new();
        for scope in scopes {
            push_field(&mut buf, scope);
            if let Some(root) = scope.strip_prefix("root:") {
                let dir = if root == "/" {
                    self.source_dir.clone()
                } else if let Some(stripped) = root.strip_prefix('/') {
                    self.source_dir.join(stripped)
                } else {
                    self.source_dir.join(root.replace('.', "/"))
                };
                push_field(
                    &mut buf,
                    &format!("{:016x}", self.dir_hash.get(&dir).copied().unwrap_or(0)),
                );
            } else if let Some(page) = scope.strip_prefix("page:") {
                if let Some(pm) = page_meta.get(page) {
                    push_field(&mut buf, &format!("{:016x}", pm.hash));
                } else {
                    let base = self.source_dir.join(page.replace('.', "/"));
                    let mut found = 0u64;
                    for pm in page_meta.values() {
                        if pm.file_path == base.with_extension("wiki")
                            || pm.file_path == base.with_extension("md")
                            || pm.file_path == base
                        {
                            found = pm.hash;
                            break;
                        }
                    }
                    push_field(&mut buf, &format!("{:016x}", found));
                }
            }
        }
        fnv1a_hash(buf.as_bytes())
    }
}

pub fn scope_signature(
    scopes: &[String],
    page_meta: &HashMap<String, PageMeta>,
    source_dir: &Path,
) -> u64 {
    if scopes.is_empty() {
        return 0;
    }
    let mut buf = String::new();
    let mut entries: Vec<(&String, &PageMeta)> = page_meta.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));

    for scope in scopes {
        push_field(&mut buf, scope);
        if let Some(root) = scope.strip_prefix("root:") {
            let dir = if root == "/" {
                source_dir.to_path_buf()
            } else if let Some(stripped) = root.strip_prefix('/') {
                source_dir.join(stripped)
            } else {
                source_dir.join(root.replace('.', "/"))
            };
            for (slug, pm) in &entries {
                if pm.file_path.strip_prefix(&dir).is_ok() {
                    push_field(&mut buf, slug);
                    push_field(&mut buf, &pm.file_path.to_string_lossy());
                    push_field(&mut buf, &format!("{:016x}", pm.hash));
                }
            }
        } else if let Some(page) = scope.strip_prefix("page:") {
            if let Some(pm) = page_meta.get(page) {
                push_field(&mut buf, page);
                push_field(&mut buf, &pm.file_path.to_string_lossy());
                push_field(&mut buf, &format!("{:016x}", pm.hash));
            } else {
                let base = source_dir.join(page.replace('.', "/"));
                for (slug, pm) in &entries {
                    if pm.file_path == base.with_extension("wiki")
                        || pm.file_path == base.with_extension("md")
                        || pm.file_path == base
                    {
                        push_field(&mut buf, slug);
                        push_field(&mut buf, &pm.file_path.to_string_lossy());
                        push_field(&mut buf, &format!("{:016x}", pm.hash));
                        break;
                    }
                }
            }
        }
    }

    fnv1a_hash(buf.as_bytes())
}

pub fn refs_signature(refs: &HashMap<String, String>) -> u64 {
    let mut buf = String::new();
    let mut entries: Vec<(&String, &String)> = refs.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in entries {
        push_field(&mut buf, k);
        push_field(&mut buf, v);
    }
    fnv1a_hash(buf.as_bytes())
}

/// Returns the pages whose cached dependency flags are invalidated by the
/// current global signatures.

pub fn final_signature(body_sig: u64, search_js_sig: u64, bundle_sig: u64) -> u64 {
    let mut buf = String::new();
    push_field(&mut buf, "final-v2");
    push_field(&mut buf, &format!("{:016x}", body_sig));
    push_field(&mut buf, &format!("{:016x}", search_js_sig));
    push_field(&mut buf, &format!("{:016x}", bundle_sig));
    fnv1a_hash(buf.as_bytes())
}

pub fn body_signature(
    build_version: &str,
    content_hash: u64,
    flags: u8,
    hierarchy_sig: u64,
    listing_sig: u64,
    refs_sig: u64,
    scope_sig: u64,
) -> u64 {
    let mut buf = String::new();
    push_field(&mut buf, "body-v1");
    push_field(&mut buf, build_version);
    push_field(&mut buf, &format!("{:016x}", content_hash));
    push_field(&mut buf, &flags.to_string());
    if flags & DEP_HIERARCHY != 0 {
        push_field(&mut buf, &format!("{:016x}", hierarchy_sig));
    }
    if flags & DEP_LISTING != 0 {
        push_field(&mut buf, &format!("{:016x}", listing_sig));
    }
    if flags & DEP_REFS != 0 {
        push_field(&mut buf, &format!("{:016x}", refs_sig));
    }
    if scope_sig != 0 {
        push_field(&mut buf, &format!("{:016x}", scope_sig));
    }
    fnv1a_hash(buf.as_bytes())
}

pub fn dependent_dirty_pages(
    previous: &DepCache,
    page_meta: &HashMap<String, PageMeta>,
    meta_sigs: &HashMap<String, u64>,
    hierarchy_sig: u64,
    listing_sig: u64,
    refs_sig: u64,
    scope_index: &ScopeIndex,
) -> HashSet<String> {
    if !previous.complete {
        return page_meta.keys().cloned().collect();
    }

    let page_set_changed = previous.pages.len() != page_meta.len()
        || page_meta
            .keys()
            .any(|slug| !previous.pages.contains_key(slug));
    let hierarchy_changed = previous.hierarchy_sig != hierarchy_sig || page_set_changed;
    let listing_changed = previous.listing_sig != listing_sig || page_set_changed;
    let refs_changed = previous.refs_sig != refs_sig;

    let mut dirty = HashSet::new();
    for (slug, dep) in &previous.pages {
        if !page_meta.contains_key(slug) {
            continue;
        }
        let meta_changed = meta_sigs
            .get(slug)
            .map(|sig| *sig != dep.meta_sig)
            .unwrap_or(true);
        let scope_changed =
            !dep.scopes.is_empty() && scope_index.signature(&dep.scopes, page_meta) != dep.scope_sig;
        if meta_changed
            || scope_changed
            || (dep.flags & DEP_HIERARCHY != 0 && hierarchy_changed)
            || (dep.flags & DEP_LISTING != 0 && listing_changed)
            || (dep.flags & DEP_REFS != 0 && refs_changed)
        {
            dirty.insert(slug.clone());
        }
    }
    dirty
}

fn for_each_tag_inner(text: &str, mut f: impl FnMut(&str)) {
    let mut rem = text;
    while let Some(i1) = rem.find("{{") {
        let rest = &rem[i1 + 2..];
        let Some(i2) = rest.find("}}") else {
            break;
        };
        f(rest[..i2].trim());
        rem = &rest[i2 + 2..];
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetectedDeps {
    pub flags: u8,
    pub scopes: Vec<String>,
}

/// Inspects the raw page content and the fully expanded layout to determine
/// which global inputs influence the rendered page.
pub fn detect_page_deps(
    content: &str,
    layout: &str,
    menu_enabled: bool,
    breadcrumb_enabled: bool,
    featured_enabled: bool,
) -> DetectedDeps {
    let mut flags = 0u8;
    let mut scopes: Vec<String> = Vec::new();
    let has_menu = layout.contains("wiki.menu")
        || layout.contains("{{ menu")
        || content.contains("wiki.menu")
        || content.contains("{{ menu");
    let has_breadcrumb = layout.contains("wiki.breadcrumb")
        || layout.contains("{{ breadcrumb")
        || content.contains("wiki.breadcrumb")
        || content.contains("{{ breadcrumb");
    let has_featured = layout.contains("wiki.featured") || content.contains("wiki.featured");

    if (menu_enabled && has_menu)
        || (breadcrumb_enabled && has_breadcrumb)
        || (featured_enabled && has_featured)
    {
        flags |= DEP_HIERARCHY;
    }

    let has_related = layout.contains("wiki.related")
        || layout.contains("{{ related")
        || content.contains("wiki.related")
        || content.contains("{{ related");
    if has_related {
        flags |= DEP_LISTING;
    }

    for text in [content, layout] {
        for_each_tag_inner(text, |inner| {
            let is_list = inner.starts_with("list.");
            let is_count = inner.starts_with("count.");
            if is_list || is_count {
                let rest = if is_list {
                    &inner["list.".len()..]
                } else {
                    &inner["count.".len()..]
                };
                if rest.starts_with("pages") {
                    flags |= DEP_LISTING;
                } else if rest.starts_with("block.") {
                    // Unscoped block listings read only the current file. A
                    // scoped listing reads other page sources.
                    if let Some((_btype, args)) =
                        rest["block.".len()..].split_once(char::is_whitespace)
                    {
                        for (k, v) in parse_kv_args(args) {
                            if k == "root" {
                                scopes.push(format!("root:{}", v));
                            } else if k == "page" {
                                scopes.push(format!("page:{}", v));
                            }
                        }
                    }
                } else if let Some((_btype, page)) = rest.split_once(':') {
                    // Page-scoped form: `{{ list.def:page.slug }}`.
                    if !page.trim().is_empty() {
                        scopes.push(format!("page:{}", page.trim()));
                    }
                }
            }
            if inner.contains(':') {
                flags |= DEP_REFS;
            }
        });
    }

    scopes.sort();
    scopes.dedup();
    DetectedDeps { flags, scopes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_hierarchy_listing_scope_and_ref_dependencies() {
        let content = "{{ list.pages root=notes }} {{ list.block.def root=/notes }} {{def:group}}";
        let layout = "<head>{{ wiki.head }}</head>{{ wiki.menu }}{{ wiki.breadcrumb }}";
        let deps = detect_page_deps(content, layout, true, true, true);

        assert!(deps.flags & DEP_HIERARCHY != 0);
        assert!(deps.flags & DEP_LISTING != 0);
        assert!(deps.flags & DEP_REFS != 0);
        assert_eq!(deps.scopes, vec!["root:/notes".to_string()]);
    }

    #[test]
    fn unscoped_block_listing_does_not_add_global_dependencies() {
        let deps = detect_page_deps("{{ list.block.def }}", "", false, false, false);
        assert_eq!(deps.flags, 0);
        assert!(deps.scopes.is_empty());
    }

    #[test]
    fn does_not_mark_disabled_partials() {
        let deps = detect_page_deps("plain page", "{{ wiki.menu }}", false, false, false);
        assert_eq!(deps.flags, 0);
    }
}
