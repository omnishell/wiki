use crate::diagram::render_diagram;
use crate::model::{
    char_len, compact_search_text, fnv1a_hash, get_or_render_latex, get_style_attr,
    html_escape, json_escape, resolve_wiki_ref, slugify, strip_quotes, CachedBlock, DefRecord,
    RefRecord, RenderState,
};
use crate::parser::{parse_block_field, parse_inline_code_only};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::process::Command;

pub fn dispatch_block(state: &mut RenderState, bname: &str, buffer: &[String]) -> String {
    if bname == "def" {
        return render_def_block_cached(state, bname, buffer);
    }
    match bname {
        "def" => render_block_core(state, "def", buffer),
        "table" => render_block_table(state, buffer),
        "form" => render_block_form(state, buffer),
        "field" => render_block_field(state, buffer),
        "submit" => render_block_submit(state, buffer),
        "diagram" => render_diagram(state, buffer, false, ""),
        "hide" => render_block_hide(state, buffer),
        "row" => render_block_row(state, buffer),
        "carousel" => render_block_carousel(state, buffer),
        "card" => render_block_card(state, buffer),
        "buttons" => render_block_buttons(state, buffer),
        "text" => render_block_text(state, buffer),
        "image" => render_block_image(state, buffer),
        "grid" => render_block_grid(state, buffer),
        "plain" => render_block_plain(buffer),
        "pre" => render_block_pre(buffer),
        "tex" => render_block_tex(state, buffer),
        "quote" => render_block_quote(state, buffer),
        "globals" | "comment" => String::new(),
        "blockquote" => {
            let mut s = String::from("<blockquote>\n");
            for l in buffer {
                s.push_str(l);
                s.push('\n');
            }
            s.push_str("</blockquote>\n");
            s
        }
        other => {
            if let Some(cls) = state.ctx.omni.custom_blocks.get(other).cloned() {
                let mut s = format!("<div class=\"{}\">\n", cls);
                for l in buffer {
                    s.push_str(l);
                    s.push('\n');
                }
                s.push_str("</div>\n");
                s
            } else {
                render_block_core(state, other, buffer)
            }
        }
    }
}

pub fn dispatch_nested_block(
    state: &mut RenderState,
    bname: &str,
    buffer: &[String],
    inherited_ctx: &str,
) -> String {
    if bname == "diagram" {
        render_diagram(state, buffer, true, inherited_ctx)
    } else {
        dispatch_block(state, bname, buffer)
    }
}

fn strip_field_prefix(line: &str) -> &str {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix("::") {
        let rest = rest
            .strip_prefix(' ')
            .or_else(|| rest.strip_prefix('\t'))
            .unwrap_or(rest);
        return rest;
    }
    line
}

fn parse_kv_buffer(buffer: &[String], track_nesting: bool) -> (Vec<String>, HashMap<String, String>) {
    let mut keys: Vec<String> = Vec::new();
    let mut vals: HashMap<String, String> = HashMap::new();
    let mut current_key = String::new();
    let mut current_val = String::new();
    let mut nested_depth: usize = 0;

    for b_line in buffer {
        let mut l_trim = b_line.trim_start();
        if track_nesting {
            if let Some(after_col) = l_trim.strip_prefix("::") {
                let after_blank = after_col
                    .strip_prefix(' ')
                    .or_else(|| after_col.strip_prefix('\t'))
                    .unwrap_or(after_col);
                let sub_trim = after_blank.trim_start();
                if sub_trim.starts_with("{{") && sub_trim.contains("}}") {
                    l_trim = sub_trim;
                }
            }
            if l_trim.starts_with("{{") {
                let r_trim = l_trim.trim_end();
                if r_trim.ends_with("}}") {
                    let inner = r_trim[2..r_trim.len() - 2].trim();
                    if inner == "block.end" {
                        if nested_depth > 0 {
                            nested_depth -= 1;
                        }
                    } else if inner.starts_with("block.") && !r_trim.contains("block.end") {
                        nested_depth += 1;
                    }
                }
            }
        }

        if nested_depth == 0 && l_trim.starts_with("::") {
            let after_col = l_trim[2..].trim_start();
            if let Some(colon_idx) = after_col.find(':') {
                let k_part = &after_col[..colon_idx];
                if !k_part.is_empty()
                    && k_part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if !current_key.is_empty() {
                        if !vals.contains_key(&current_key) {
                            keys.push(current_key.clone());
                        }
                        vals.insert(current_key, current_val);
                    }
                    current_key = k_part.to_string();
                    current_val = after_col[colon_idx + 1..].trim().to_string();
                    continue;
                }
            }
        }

        if !current_key.is_empty() {
            current_val.push('\n');
            current_val.push_str(strip_field_prefix(b_line));
        }
    }

    if !current_key.is_empty() {
        if !vals.contains_key(&current_key) {
            keys.push(current_key.clone());
        }
        vals.insert(current_key, current_val);
    }

    (keys, vals)
}

pub fn render_block_core(state: &mut RenderState, bname: &str, buffer: &[String]) -> String {
    let (mut block_keys, mut block_vals) = parse_kv_buffer(buffer, true);
    let mut display_keys: HashMap<String, String> = HashMap::new();
    let mut display_vals: HashMap<String, String> = HashMap::new();

    for k in &block_keys {
        display_keys.insert(k.clone(), k.clone());
        if let Some(v) = block_vals.get(k) {
            display_vals.insert(k.clone(), v.clone());
        }
    }

    if bname == "def" {
        apply_def_hook(
            &mut block_keys,
            &mut block_vals,
            &mut display_keys,
            &mut display_vals,
        );
    }

    let block_entry = block_vals.get("__entry__").cloned().unwrap_or_default();
    let block_context = block_vals.get("__context__").cloned().unwrap_or_default();

    let mut first_content_key = String::new();
    let mut first_content_val = String::new();

    if let Some(t) = block_vals.get("term").filter(|s| !s.is_empty()) {
        first_content_key = "term".to_string();
        first_content_val = t.clone();
    } else if let Some(t) = block_vals.get("type").filter(|s| !s.is_empty()) {
        first_content_key = "type".to_string();
        first_content_val = t.clone();
    } else {
        for k in &block_keys {
            if !matches!(
                k.as_str(),
                "__id__" | "__context__" | "context" | "__entry__" | "__refs__"
            ) {
                first_content_key = k.clone();
                first_content_val = block_vals.get(k).cloned().unwrap_or_default();
                break;
            }
        }
    }

    let mut raw_id = block_vals.get("__id__").cloned().unwrap_or_default();
    if raw_id.is_empty() {
        raw_id = if !block_entry.is_empty() {
            block_entry.clone()
        } else {
            first_content_val.clone()
        };
    }
    if raw_id.is_empty() && !block_keys.is_empty() {
        raw_id = block_vals
            .get(&block_keys[0])
            .cloned()
            .unwrap_or_default();
    }

    let mut clean_id = slugify(&raw_id);
    if clean_id.is_empty() {
        clean_id = format!("rnd-{}", state.page_table_count + state.page_diagram_count + 1);
    }
    let ref_key = if !block_context.is_empty() && !raw_id.contains('.') {
        slugify(&format!("{}.{}", block_context, raw_id))
    } else {
        clean_id.clone()
    };

    let anchor_id_slug = ref_key.replace(['/', '.'], "-");
    let anchor_id = format!("block-{}-{}", bname, anchor_id_slug);
    let block_title = if !block_entry.is_empty() {
        block_entry
    } else if !first_content_val.is_empty() {
        first_content_val.clone()
    } else {
        raw_id.clone()
    };

    if !block_context.is_empty() {
        let mut first_dk = None;
        for k in &block_keys {
            if let Some(dk) = display_keys.get(k) {
                if !dk.is_empty()
                    && !matches!(
                        k.as_str(),
                        "__id__" | "__context__" | "__entry__" | "__refs__"
                    )
                {
                    first_dk = Some(k.clone());
                    break;
                }
            }
        }
        if let Some(fdk) = first_dk {
            if let Some(dv) = display_vals.get_mut(&fdk) {
                dv.push_str(&format!(
                    " <span class=\"block-context-delimiter\">(</span><span class=\"block-context\">{}</span><span class=\"block-context-delimiter\">)</span>",
                    block_context
                ));
            }
        }
    }

    let mut html_out = String::with_capacity(512);
    let ref_attr = if bname == "ref" {
        format!(" data-ref-key=\"{}\"", json_escape(&ref_key))
    } else {
        String::new()
    };
    html_out.push_str(&format!(
        "<block id=\"{}\" class=\"block-{}\"{}>\n    <fields id=\"fields-{}-{}\" class=\"fields-{}\">\n",
        anchor_id, bname, ref_attr, bname, anchor_id_slug, bname
    ));

    let page_url = format!("/{}.html#{}", state.pagename.replace('.', "/"), anchor_id);
    if bname == "ref" {
        let title = block_vals
            .get("ref")
            .or_else(|| block_vals.get("title"))
            .cloned()
            .unwrap_or_default();
        let authors = block_vals
            .get("authors")
            .or_else(|| block_vals.get("author"))
            .cloned()
            .unwrap_or_default();
        let date = block_vals.get("date").cloned().unwrap_or_default();
        let desc = block_vals.get("desc").cloned().unwrap_or_default();
        let links = block_vals.get("links").cloned().unwrap_or_default();
        let bibtex = build_bibtex(&ref_key, &title, &authors, &date, &desc, &links);
        state.refs.push(RefRecord {
            ref_key: ref_key.clone(),
            url: page_url.clone(),
            title,
            authors,
            date,
            desc,
            links,
            bibtex,
        });
    }
    let mut def_record: Option<DefRecord> = None;
    if bname == "def" {
        let raw_id = block_vals
            .get("__id__")
            .filter(|s| !s.is_empty())
            .or_else(|| block_vals.get("term").filter(|s| !s.is_empty()));
        if let Some(raw_id) = raw_id {
            let def_ref_key = if !block_context.is_empty() && !raw_id.contains('.') {
                slugify(&format!("{}.{}", block_context, raw_id))
            } else {
                slugify(raw_id)
            };
            def_record = Some(DefRecord {
                ref_key: def_ref_key,
                url: page_url.clone(),
                related: block_vals.get("related").cloned().unwrap_or_default(),
            });
        }
    }
    let mut json_s = format!("{{\"url\":\"{}\"", json_escape(&page_url));
    if !block_context.is_empty() {
        json_s.push_str(&format!(",\"__context__\":\"{}\"", json_escape(&block_context)));
    }

    for k in &block_keys {
        // These fields are metadata, not rendered in the block body.
        if matches!(k.as_str(), "__id__" | "__context__" | "__entry__") {
            continue;
        }
        let orig_v = block_vals.get(k).map(|s| s.as_str()).unwrap_or("");
        // Search shards omit redundant fields (related refs and diagrams are
        // already indexed through their own records), but those fields still
        // have to be rendered in the block body.
        if !matches!(k.as_str(), "related" | "__refs__" | "diagrams") {
            // Search shards keep a compact text version of each field. Raw wiki
            // markup (long cross-references, emphasis, whitespace) made them much
            // larger than needed and the search UI only displays the title.
            let search_v = compact_search_text(orig_v, 1000);
            let _ = write!(json_s, ",\"{}\":\"{}\"", k, json_escape(&search_v));
        }

        let dk_raw = display_keys.get(k).map(|s| s.as_str()).unwrap_or("");
        if dk_raw.is_empty() {
            continue;
        }
        let mut dk = std::borrow::Cow::Borrowed(dk_raw);
        let mut dv = std::borrow::Cow::Borrowed(
            display_vals.get(k).map(|s| s.as_str()).unwrap_or(""),
        );

        if k == "__refs__" || dk.as_ref() == "__refs__" {
            let prefix_name = if k != "__refs__" {
                k.as_str()
            } else {
                "refs"
            };
            let mut rel_out = String::from("<ul>\n");
            for r_item in dv.split(',') {
                let r_item = r_item.trim();
                if r_item.is_empty() {
                    continue;
                }
                if let Some(dot) = r_item.find('.') {
                    let r_topic = &r_item[..dot];
                    let r_ref = &r_item[dot + 1..];
                    let slug_ref = slugify(r_ref);
                    if r_topic == "page" {
                        rel_out.push_str(&format!(
                            "        <li><a href=\"/{}.html\">{}</a></li>\n",
                            slug_ref.replace('.', "/"),
                            r_ref
                        ));
                    } else {
                        let resolved = resolve_wiki_ref(state.ctx, r_topic, &slug_ref, r_ref);
                        rel_out.push_str(&format!("        <li>{}</li>\n", resolved));
                    }
                }
            }
            rel_out.push_str("    </ul>");
            dv = std::borrow::Cow::Owned(rel_out);
            dk = std::borrow::Cow::Owned(prefix_name.to_string());
        } else if orig_v == dv.as_ref() {
            dv = std::borrow::Cow::Owned(parse_block_field(state, dv.as_ref(), &block_context));
        } else {
            // Even when wrapped in <u>...</u> or context span, parse inline refs/tex if needed
        }

        let multiline_class = if orig_v.contains('\n') {
            " field-multiline"
        } else {
            ""
        };
        let _ = write!(
            html_out,
            "        <field id=\"field-{}-{}-{}\" class=\"field-{}-{}{}\">\n            <prefix id=\"prefix-{}-{}-{}\" class=\"prefix-{}-{}\">{}: </prefix><div id=\"text-{}-{}-{}\" class=\"text-prefix-{}-{}\">{}</div>\n        </field>\n",
            bname, dk, anchor_id_slug, bname, dk, multiline_class,
            bname, dk, anchor_id_slug, bname, dk, dk,
            bname, dk, anchor_id_slug, bname, dk, dv
        );
    }

    html_out.push_str("    </fields>\n</block>\n");
    json_s.push_str("},\n");

    if let Some(def) = def_record.clone() {
        state.defs.push(def);
    }

    state
        .search_index_map
        .entry(bname.to_string())
        .or_default()
        .push_str(&json_s);

    let title_key = if !state.page_title_keys.contains_key(bname) {
        let tk = if !first_content_key.is_empty() {
            first_content_key
        } else if !block_keys.is_empty() {
            block_keys[0].clone()
        } else {
            bname.to_string()
        };
        state.page_title_keys.insert(bname.to_string(), tk.clone());
        Some((bname.to_string(), tk))
    } else {
        None
    };

    let list_html = format!(
        "<li><a href=\"#{}\">{}</a></li>\n",
        anchor_id, block_title
    );
    state
        .list_html_map
        .entry(bname.to_string())
        .or_default()
        .push_str(&list_html);

    if bname == "def" {
        let cached = CachedBlock {
            html: html_out.clone(),
            json: json_s,
            def: def_record,
            list_html,
            title_key,
        };
        let key = block_cache_key(state, bname, buffer);
        state.block_cache_out.insert(key, cached.clone());
        write_block_cache(&state.ctx.cfg.cache_dir, key, &cached);
    }

    html_out
}

fn block_cache_key(state: &RenderState, bname: &str, buffer: &[String]) -> u64 {
    let mut buf = String::with_capacity(128);
    buf.push_str("wbc2\x1f");
    buf.push_str(&format!("{:016x}\x1f", state.ctx.block_cache_version));
    buf.push_str(&state.pagename);
    buf.push('\x1f');
    buf.push_str(&state.current_dir);
    buf.push('\x1f');
    buf.push_str(&format!(
        "{}\x1f{}\x1f",
        state.page_table_count, state.page_diagram_count
    ));
    buf.push_str(bname);
    buf.push('\x1f');
    for line in buffer {
        buf.push_str(line);
        buf.push('\x1e');
    }
    fnv1a_hash(buf.as_bytes())
}

fn block_cache_path(cache_dir: &std::path::Path, key: u64) -> std::path::PathBuf {
    cache_dir
        .join("block_html")
        .join(format!("{:02x}", key & 0xff))
        .join(format!("{:016x}.cache", key))
}

fn render_def_block_cached(
    state: &mut RenderState,
    bname: &str,
    buffer: &[String],
) -> String {
    let key = block_cache_key(state, bname, buffer);
    if let Some(cached) = state.block_cache_in.get(&key).cloned() {
        return replay_cached_block(state, bname, cached);
    }
    if let Some(cached) = state.block_cache_out.get(&key).cloned() {
        return replay_cached_block(state, bname, cached);
    }
    let path = block_cache_path(&state.ctx.cfg.cache_dir, key);
    if let Some(cached) = read_block_cache(&path) {
        state.block_cache_in.insert(key, cached.clone());
        return replay_cached_block(state, bname, cached);
    }
    render_block_core(state, bname, buffer)
}

fn replay_cached_block(state: &mut RenderState, bname: &str, cached: CachedBlock) -> String {
    if let Some(def) = cached.def {
        state.defs.push(def);
    }
    if !cached.json.is_empty() {
        state
            .search_index_map
            .entry(bname.to_string())
            .or_default()
            .push_str(&cached.json);
    }
    if !cached.list_html.is_empty() {
        state
            .list_html_map
            .entry(bname.to_string())
            .or_default()
            .push_str(&cached.list_html);
    }
    if let Some((k, v)) = cached.title_key {
        state.page_title_keys.entry(k).or_insert(v);
    }
    cached.html
}

fn push_u32(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v as u32).to_le_bytes());
}

fn push_cache_str(out: &mut Vec<u8>, s: &str) {
    push_u32(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

fn write_block_cache(cache_dir: &std::path::Path, key: u64, cached: &CachedBlock) {
    let path = block_cache_path(cache_dir, key);
    if path.is_file() {
        return;
    }
    let mut out = Vec::with_capacity(cached.html.len() + cached.json.len() + 128);
    out.extend_from_slice(b"WBC2");
    push_cache_str(&mut out, &cached.html);
    push_cache_str(&mut out, &cached.json);
    push_cache_str(&mut out, &cached.list_html);
    match &cached.def {
        Some(def) => {
            out.push(1);
            push_cache_str(&mut out, &def.ref_key);
            push_cache_str(&mut out, &def.url);
            push_cache_str(&mut out, &def.related);
        }
        None => out.push(0),
    }
    match &cached.title_key {
        Some((k, v)) => {
            out.push(1);
            push_cache_str(&mut out, k);
            push_cache_str(&mut out, v);
        }
        None => out.push(0),
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = path.with_extension(format!("{}.tmp", suffix));
    if std::fs::write(&tmp, &out).is_ok() {
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

struct BlockCacheReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BlockCacheReader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.buf.len() {
            return None;
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn string(&mut self) -> Option<String> {
        let raw = self.take(4)?;
        let len = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).ok()
    }
}

fn read_block_cache(path: &std::path::Path) -> Option<CachedBlock> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 4 || &data[..4] != b"WBC2" {
        return None;
    }
    let mut r = BlockCacheReader {
        buf: &data,
        pos: 4,
    };
    let html = r.string()?;
    let json = r.string()?;
    let list_html = r.string()?;
    let def = if r.u8()? == 1 {
        Some(DefRecord {
            ref_key: r.string()?,
            url: r.string()?,
            related: r.string()?,
        })
    } else {
        None
    };
    let title_key = if r.u8()? == 1 {
        Some((r.string()?, r.string()?))
    } else {
        None
    };
    Some(CachedBlock {
        html,
        json,
        def,
        list_html,
        title_key,
    })
}

fn bibtex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '&' => out.push_str("\\&"),
            '%' => out.push_str("\\%"),
            '#' => out.push_str("\\#"),
            '_' => out.push_str("\\_"),
            _ => out.push(c),
        }
    }
    out
}

fn first_link_url(links: &str) -> String {
    if let Some(i) = links.find("](") {
        let rest = &links[i + 2..];
        if let Some(j) = rest.find(')') {
            return rest[..j].trim().to_string();
        }
    }
    String::new()
}

fn extract_year(date: &str) -> String {
    let bytes = date.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i..i + 4].iter().all(|b| b.is_ascii_digit()) {
            return date[i..i + 4].to_string();
        }
        i += 1;
    }
    String::new()
}

fn build_bibtex(
    ref_key: &str,
    title: &str,
    authors: &str,
    date: &str,
    desc: &str,
    links: &str,
) -> String {
    let mut key = ref_key.replace(['/', '.'], "-");
    if key.is_empty() {
        key.push_str("ref");
    }
    let mut out = format!("@misc{{{},\n", key);
    let author_list = authors
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" and ");
    if !author_list.is_empty() {
        out.push_str(&format!("  author = {{{}}},\n", bibtex_escape(&author_list)));
    }
    if !title.is_empty() {
        out.push_str(&format!("  title = {{{}}},\n", bibtex_escape(title)));
    }
    let year = extract_year(date);
    if !year.is_empty() {
        out.push_str(&format!("  year = {{{}}},\n", year));
    }
    if !desc.is_empty() {
        out.push_str(&format!("  note = {{{}}},\n", bibtex_escape(desc)));
    }
    let url = first_link_url(links);
    if !url.is_empty() {
        out.push_str(&format!("  url = {{{}}},\n", url));
    }
    out.push_str("}\n");
    out
}

fn apply_def_hook(
    block_keys: &mut Vec<String>,
    block_vals: &mut HashMap<String, String>,
    display_keys: &mut HashMap<String, String>,
    display_vals: &mut HashMap<String, String>,
) {
    if display_keys.get("term").map(|s| !s.is_empty()).unwrap_or(false) {
        display_keys.insert("term".to_string(), "def".to_string());
        if let Some(t) = block_vals.get("term") {
            display_vals.insert("term".to_string(), format!("<u>{}</u>", t));
        }
    }
    if let Some(ctx) = block_vals.get("context").filter(|s| !s.is_empty()).cloned() {
        block_vals.insert("__context__".to_string(), ctx);
        display_keys.insert("context".to_string(), String::new());
    }

    let def_ctx = block_vals.get("__context__").cloned().unwrap_or_default();
    let self_raw = block_vals
        .get("__id__")
        .or_else(|| block_vals.get("__entry__"))
        .or_else(|| block_vals.get("term"))
        .cloned()
        .unwrap_or_default();

    let self_slug = if !self_raw.is_empty() {
        if !def_ctx.is_empty() && !self_raw.contains('.') {
            slugify(&format!("{}.{}", def_ctx, self_raw))
        } else {
            slugify(&self_raw)
        }
    } else {
        String::new()
    };

    let has_related = block_vals.get("related").map(|s| !s.is_empty()).unwrap_or(false);
    let has_refs = block_vals.get("__refs__").map(|s| !s.is_empty()).unwrap_or(false);

    if !has_related && !has_refs {
        let idea = block_vals.get("idea").map(|s| s.as_str()).unwrap_or("");
        let details = block_vals.get("details").map(|s| s.as_str()).unwrap_or("");
        let scan_str = format!("{}\n{}", idea, details);

        if scan_str.contains("{{") && scan_str.contains("}}") {
            let mut extracted: Vec<String> = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();
            let mut rem = scan_str.as_str();

            while let Some(i1) = rem.find("{{") {
                rem = &rem[i1 + 2..];
                let Some(i2) = rem.find("}}") else { break };
                let inner = rem[..i2].trim();
                rem = &rem[i2 + 2..];

                if let Some(colon) = inner.find(':') {
                    let t_topic = &inner[..colon];
                    if !t_topic.is_empty()
                        && t_topic
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                        && t_topic != "page"
                        && t_topic != "block"
                        && t_topic != "diagram"
                    {
                        let t_rest = &inner[colon + 1..];
                        let t_ref_raw = t_rest.split(':').next().unwrap_or("").trim();
                        if !t_ref_raw.is_empty() {
                            let mut t_ref = t_ref_raw.to_string();
                            if t_topic == "def" && !def_ctx.is_empty() && !t_ref.contains('.') {
                                t_ref = format!("{}.{}", def_ctx, t_ref);
                            }
                            let ref_slug = slugify(&t_ref);
                            if t_topic == "def" && !self_slug.is_empty() && ref_slug == self_slug {
                                continue;
                            }
                            let full_ref = format!("{}.{}", t_topic, t_ref);
                            if seen.insert(full_ref.clone()) {
                                extracted.push(full_ref);
                            }
                        }
                    }
                }
            }

            if !extracted.is_empty() {
                let joined = extracted.join(", ");
                block_vals.insert("related".to_string(), joined.clone());
                if !display_keys.contains_key("related") {
                    block_keys.push("related".to_string());
                }
                display_keys.insert("related".to_string(), "related".to_string());
                display_vals.insert("related".to_string(), joined);
            }
        }
    }

    if let Some(rel) = block_vals.get("related").filter(|s| !s.is_empty()).cloned() {
        let mut new_items = Vec::new();
        for item in rel.split(',') {
            let r_item = item.trim();
            if r_item.is_empty() {
                continue;
            }
            let dot_count = r_item.matches('.').count();
            if dot_count < 2 && !r_item.starts_with("def.") {
                new_items.push(format!("def.{}", r_item));
            } else {
                new_items.push(r_item.to_string());
            }
        }
        display_vals.insert("related".to_string(), new_items.join(", "));
        display_keys.insert("related".to_string(), "__refs__".to_string());
    }
}

pub fn render_block_table(state: &mut RenderState, raw_buffer: &[String]) -> String {
    if raw_buffer.len() < 3 {
        return String::new();
    }
    let mut cleaned: Vec<String> = Vec::with_capacity(raw_buffer.len());
    let mut sep_indices: Vec<usize> = Vec::new();

    for (i, line) in raw_buffer.iter().enumerate() {
        let mut tmp = line.replace('\t', "    ");
        tmp = tmp.replace('\u{00A0}', " ");
        tmp.retain(|c| !c.is_control());
        let no_spaces: String = tmp.chars().filter(|&c| c != ' ').collect();
        if !no_spaces.is_empty() && no_spaces.chars().all(|c| matches!(c, '-' | '=' | '_')) {
            sep_indices.push(i);
        }
        cleaned.push(tmp);
    }

    if sep_indices.is_empty() {
        return String::new();
    }

    let sep1 = sep_indices[0];
    let mut sep2 = cleaned.len();
    let mut caption_line = String::new();

    if sep_indices.len() >= 2 {
        sep2 = *sep_indices.last().unwrap();
        for item in cleaned.iter().skip(sep2 + 1) {
            let cl = item.trim_matches(' ');
            if !cl.is_empty() {
                caption_line = cl.to_string();
                break;
            }
        }
    }

    let header_line = cleaned[0].trim_matches(' ');
    let headers = split_two_spaces(header_line);
    let num_columns = headers.len();
    if num_columns == 0 {
        return String::new();
    }

    let mut max_widths: Vec<usize> = headers.iter().map(|h| char_len(h)).collect();
    let mut parsed_rows: Vec<Vec<String>> = Vec::new();

    for item in cleaned.iter().take(sep2).skip(sep1 + 1) {
        let row_str = item.trim_matches(' ');
        if row_str.is_empty() {
            continue;
        }
        let mut cols = split_two_spaces(row_str);
        if cols.len() > num_columns {
            let rest = cols[num_columns - 1..].join(" ");
            cols.truncate(num_columns - 1);
            cols.push(rest);
        }
        for (j, col) in cols.iter().enumerate().take(num_columns) {
            let flen = char_len(col);
            if flen > max_widths[j] {
                max_widths[j] = flen;
            }
        }
        parsed_rows.push(cols);
    }

    state.page_table_count += 1;
    let table_id = format!("table-{}", state.page_table_count);

    let mut sep_row_html = String::from("<tr class=\"ascii-separator\">");
    for &mw in &max_widths {
        let dashes = "-".repeat(mw + 4);
        sep_row_html.push_str(&format!("<td><p>{}</p></td>", dashes));
    }
    sep_row_html.push_str("</tr>\n");

    let mut table_html = format!(
        "<div id=\"{}\" class=\"captioned-table\">\n<table class=\"custom-pre-table\">\n<thead>\n<tr>",
        table_id
    );

    for h in &headers {
        let f = parse_inline_code_only(&html_escape(h.trim_matches(' ')));
        table_html.push_str(&format!("<th><p>{}</p></th>", f));
    }
    table_html.push_str("</tr>\n</thead>\n<tbody>\n");
    table_html.push_str(&sep_row_html);

    for cols in &parsed_rows {
        table_html.push_str("<tr>");
        for j in 0..num_columns {
            let raw_c = cols.get(j).map(|s| s.as_str()).unwrap_or("");
            let f = parse_inline_code_only(&html_escape(raw_c.trim_matches(' ')));
            table_html.push_str(&format!("<td><p>{}</p></td>", f));
        }
        table_html.push_str("</tr>\n");
    }

    if sep_indices.len() >= 2 {
        table_html.push_str(&sep_row_html);
    }
    table_html.push_str("</tbody>\n</table>\n");

    let safe_cap = html_escape(&caption_line);
    if !safe_cap.is_empty() {
        table_html.push_str(&format!(
            "<p><a href=\"#\" class=\"table-caption\">{}</a></p>\n",
            safe_cap
        ));
    }
    table_html.push_str("</div>\n");

    let enc_url = json_escape(&format!("/{}.html", state.pagename.replace('.', "/")));
    let enc_headers = json_escape(header_line);
    let enc_lines = json_escape(&cleaned.join(" "));
    state
        .search_index_map
        .entry("table".to_string())
        .or_default()
        .push_str(&format!(
            "{{\"url\":\"{}\",\"headers\":\"{}\",\"columns\":\"{}\",\"lines\":\"{}\"}},\n",
            enc_url, enc_headers, num_columns, enc_lines
        ));

    let list_label = if safe_cap.is_empty() {
        format!("Table {}", state.page_table_count)
    } else {
        safe_cap
    };
    state
        .list_html_map
        .entry("table".to_string())
        .or_default()
        .push_str(&format!("<li><a href=\"#{}\">{}</a></li>\n", table_id, list_label));

    table_html
}

fn split_two_spaces(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ' ' && i + 1 < chars.len() && chars[i + 1] == ' ' {
            let trimmed = cur.trim_matches(' ');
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
    let trimmed = cur.trim_matches(' ');
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    out
}

pub fn render_block_plain(buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    format!(
        "<plain style=\"white-space: pre; overflow-x: auto; display: block;\">\n{}\n</plain>\n",
        buffer.join("\n")
    )
}

pub fn render_block_pre(buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    format!(
        "<pre class=\"block-pre\" style=\"white-space: pre; overflow-x: auto; display: block;\">\n{}\n</pre>\n",
        html_escape(&buffer.join("\n"))
    )
}

pub fn render_block_tex(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let tex_content = buffer.join("\n");
    let svg = get_or_render_latex(state.ctx, &tex_content, false).unwrap_or(tex_content);
    format!("<div class=\"latex\">\n{}\n</div>\n", svg)
}

pub fn render_block_quote(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let mut b_id = "rnd-quote".to_string();
    let mut b_width = String::new();
    let mut b_style = String::new();
    let mut q_cite = String::new();
    let mut q_text = String::new();
    let mut current_key = String::new();
    let mut current_val = String::new();

    let flush = |key: &str,
                 val: &str,
                 b_id: &mut String,
                 b_width: &mut String,
                 b_style: &mut String,
                 q_cite: &mut String,
                 q_text: &mut String| {
        match key {
            "__id__" => *b_id = val.to_string(),
            "__width__" => *b_width = val.to_string(),
            "__style__" => *b_style = val.to_string(),
            "cite" => *q_cite = val.to_string(),
            "text" => {
                if !q_text.is_empty() {
                    q_text.push('\n');
                }
                q_text.push_str(val);
            }
            _ => {}
        }
    };

    for b_line in buffer {
        let l_trim = b_line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if let Some(idx) = after_col.find(':') {
                let k_part = &after_col[..idx];
                if !k_part.is_empty()
                    && k_part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut b_id,
                            &mut b_width,
                            &mut b_style,
                            &mut q_cite,
                            &mut q_text,
                        );
                    }
                    current_key = k_part.to_string();
                    current_val = after_col[idx + 1..].trim().to_string();
                    continue;
                }
            }
        }
        if !current_key.is_empty() {
            current_val.push('\n');
            current_val.push_str(strip_field_prefix(b_line));
        } else {
            if !q_text.is_empty() {
                q_text.push('\n');
            }
            q_text.push_str(b_line);
        }
    }
    if !current_key.is_empty() {
        flush(
            &current_key,
            &current_val,
            &mut b_id,
            &mut b_width,
            &mut b_style,
            &mut q_cite,
            &mut q_text,
        );
    }

    let parsed = parse_block_field(state, q_text.trim(), "");
    let style_attr = get_style_attr(&b_width, &b_style);
    let cite_attr = if q_cite.is_empty() {
        String::new()
    } else {
        format!(" cite=\"{}\"", q_cite)
    };
    format!(
        "<blockquote id=\"block-quote-{}\" class=\"block-quote\"{}{}>\n    {}\n</blockquote>\n",
        b_id, style_attr, cite_attr, parsed
    )
}

pub fn render_block_image(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let (_, vals) = parse_kv_buffer(buffer, false);
    let b_id = vals.get("__id__").cloned().unwrap_or_else(|| "rnd-img".to_string());
    let mut b_img = vals.get("image").cloned().unwrap_or_default();
    let b_alt = vals.get("alt").cloned().unwrap_or_default();
    let b_cap = vals.get("__caption__").cloned().unwrap_or_default();
    let b_align = vals.get("align").cloned().unwrap_or_default();
    let b_width = vals.get("__width__").cloned().unwrap_or_default();
    let mut b_style = vals.get("__style__").cloned().unwrap_or_default();
    let i_width = vals.get("width").cloned().unwrap_or_default();
    let i_style = vals.get("style").cloned().unwrap_or_default();

    if !b_img.is_empty()
        && !b_img.starts_with("http://")
        && !b_img.starts_with("https://")
        && !b_img.starts_with('/')
    {
        let mut target_dir = String::new();
        if let Some(stripped) = b_img.strip_prefix("./") {
            let dir_path = if state.current_dir == "." || state.current_dir == "/" {
                String::new()
            } else {
                state.current_dir.replace('.', "/")
            };
            if !dir_path.is_empty() {
                target_dir = format!("/{}", dir_path);
            }
            b_img = stripped.to_string();
        }
        if !b_img.contains('.') {
            let assets_base = state
                .ctx
                .cfg
                .build_dir
                .join(format!("_assets{}", target_dir));
            let mut found_ext = String::new();
            for ext in ["webp", "png", "jpg", "jpeg"] {
                if assets_base.join(format!("{}.{}", b_img, ext)).exists() {
                    found_ext = ext.to_string();
                    break;
                }
            }
            if !found_ext.is_empty() && found_ext != "webp" {
                let webp_target = assets_base.join(format!("{}.webp", b_img));
                if !webp_target.exists() {
                    let src_img = assets_base.join(format!("{}.{}", b_img, found_ext));
                    if Command::new("cwebp")
                        .args(["-q", "80"])
                        .arg(&src_img)
                        .arg("-o")
                        .arg(&webp_target)
                        .output()
                        .map(|o| o.status.success())
                        .unwrap_or(false)
                    {
                        found_ext = "webp".to_string();
                    }
                }
            }
            if !found_ext.is_empty() {
                b_img = format!("{}.{}", b_img, found_ext);
            }
        }
        b_img = format!("/_assets{}/{}", target_dir, b_img);
    }

    if !b_align.is_empty() {
        b_style = format!(
            "display: flex; flex-direction: column; align-items: {}; justify-content: {}; text-align: {}; {}",
            b_align, b_align, b_align, b_style
        );
    }

    let style_attr = get_style_attr(&b_width, &b_style);
    let mut img_style_attr = get_style_attr(&i_width, &i_style);
    if img_style_attr.is_empty() {
        img_style_attr = " style=\"width: inherit;\"".to_string();
    } else if !img_style_attr.contains("width") {
        img_style_attr.pop(); // remove trailing quote
        img_style_attr.push_str(" width: inherit;\"");
    }

    let mut html = format!(
        "<figure id=\"block-image-{}\" class=\"block-image\"{}>\n    <img src=\"{}\" alt=\"{}\" class=\"block-image-img\"{}>\n",
        b_id, style_attr, b_img, b_alt, img_style_attr
    );
    if !b_cap.is_empty() {
        html.push_str(&format!(
            "    <figcaption class=\"block-image-caption\">{}</figcaption>\n",
            b_cap
        ));
    }
    html.push_str("</figure>\n");
    html
}

pub fn render_block_hide(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let (_, vals) = parse_kv_buffer(buffer, true);
    let raw_title = vals.get("title").cloned().unwrap_or_default();
    let raw_hide = vals.get("hide").cloned().unwrap_or_default();
    let b_width = vals.get("__width__").cloned().unwrap_or_default();
    let b_style = vals.get("__style__").cloned().unwrap_or_default();

    let h_hide = parse_block_field(state, &raw_hide, "");
    let h_title = parse_inline_code_only(&html_escape(&raw_title));
    let style_attr = get_style_attr(&b_width, &b_style);

    format!(
        "<details class=\"hide-block\"{}>\n<summary class=\"hide-title\">{}</summary>\n<div class=\"hide-content\">\n{}\n</div>\n</details>\n",
        style_attr, h_title, h_hide
    )
}

fn parse_form_props(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in s.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((k, v)) = part.split_once('=') {
            out.push((
                k.trim().to_ascii_lowercase(),
                v.trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .to_string(),
            ));
        } else {
            out.push((part.to_ascii_lowercase(), "true".to_string()));
        }
    }
    out
}

fn form_prop<'a>(props: &'a [(String, String)], key: &str) -> Option<&'a str> {
    props
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn class_attr(class: &str) -> String {
    if class.trim().is_empty() {
        String::new()
    } else {
        format!(" class=\"{}\"", html_escape(class))
    }
}

struct FormChild {
    kind: String,
    id: String,
    props: Vec<(String, String)>,
}

fn collect_block_props(buffer: &[String]) -> Vec<(String, String)> {
    let mut props: Vec<(String, String)> = Vec::new();
    let mut current_key: Option<String> = None;
    let mut current_val = String::new();

    for line in buffer {
        let mut matched = false;
        let l_trim = line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if let Some((key, value)) = after_col.split_once(':') {
                let key = key.trim();
                if !key.is_empty()
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if let Some(k) = current_key.take() {
                        props.push((k, current_val.trim().to_string()));
                    }
                    current_key = Some(key.to_string());
                    current_val = value.trim().to_string();
                    matched = true;
                }
            }
        }
        if !matched {
            if current_key.is_some() {
                current_val.push('\n');
                current_val.push_str(strip_field_prefix(line));
            }
        }
    }
    if let Some(k) = current_key.take() {
        props.push((k, current_val.trim().to_string()));
    }
    props
}

fn collect_form_parts(buffer: &[String]) -> (Vec<(String, String)>, Vec<FormChild>) {
    let mut props: Vec<(String, String)> = Vec::new();
    let mut children: Vec<FormChild> = Vec::new();
    let mut current_key: Option<String> = None;
    let mut current_val = String::new();

    let mut in_child = false;
    let mut child_kind = String::new();
    let mut child_indent = String::new();
    let mut child_buffer: Vec<String> = Vec::new();

    for line in buffer {
        if in_child {
            if let Some((ind, btype)) = parse_open_block_line(line) {
                if btype == "end" && ind == child_indent {
                    let child_props = collect_block_props(&child_buffer);
                    let child_id = form_prop(&child_props, "__id__")
                        .unwrap_or("")
                        .to_string();
                    children.push(FormChild {
                        kind: child_kind.clone(),
                        id: child_id,
                        props: child_props,
                    });
                    in_child = false;
                    continue;
                }
            }
            child_buffer.push(line.clone());
            continue;
        }

        if let Some((ind, btype)) = parse_open_block_line(line) {
            if btype != "end" {
                if let Some(k) = current_key.take() {
                    props.push((k, current_val.trim().to_string()));
                    current_val.clear();
                }
                in_child = true;
                child_kind = btype.to_string();
                child_indent = ind.to_string();
                child_buffer.clear();
                continue;
            }
        }

        let mut matched = false;
        let l_trim = line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if let Some((key, value)) = after_col.split_once(':') {
                let key = key.trim();
                if !key.is_empty()
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if let Some(k) = current_key.take() {
                        props.push((k, current_val.trim().to_string()));
                    }
                    current_key = Some(key.to_string());
                    current_val = value.trim().to_string();
                    matched = true;
                }
            }
        }
        if !matched {
            if current_key.is_some() {
                current_val.push('\n');
                current_val.push_str(strip_field_prefix(line));
            }
        }
    }
    if let Some(k) = current_key.take() {
        props.push((k, current_val.trim().to_string()));
    }
    (props, children)
}

fn render_form_field(
    form_id: &str,
    default_class: &str,
    props: &[(String, String)],
) -> String {
    let Some(name) = form_prop(props, "name").or_else(|| form_prop(props, "__id__")) else {
        return String::new();
    };
    if name.is_empty() {
        return String::new();
    }
    let kind = form_prop(props, "type").unwrap_or("text");
    let label = form_prop(props, "label").unwrap_or(name);
    let field_id = form_prop(props, "id")
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}-{}", form_id, name));
    let field_class = form_prop(props, "field_class")
        .or_else(|| form_prop(props, "class"))
        .unwrap_or(default_class);
    let required = form_prop(props, "required")
        .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "false" | "0"))
        .unwrap_or(false);
    let required_attr = if required { " required" } else { "" };
    let value = form_prop(props, "value").unwrap_or("");

    let mut attrs = String::new();
    for key in [
        "autocomplete",
        "inputmode",
        "placeholder",
        "pattern",
        "min",
        "max",
        "step",
        "minlength",
        "maxlength",
        "rows",
        "cols",
    ] {
        if let Some(value) = form_prop(props, key) {
            attrs.push_str(&format!(" {}=\"{}\"", key, html_escape(value)));
        }
    }

    if kind.eq_ignore_ascii_case("hidden") {
        return format!(
            "<input id=\"{}\" name=\"{}\" type=\"hidden\" value=\"{}\">\n",
            html_escape(&field_id),
            html_escape(name),
            html_escape(value)
        );
    }

    let mut html = String::new();
    html.push_str(&format!("<div{}>\n", class_attr(field_class)));
    if !label.is_empty() {
        let required_marker = if required {
            " <span class=\"block-form-required\" aria-hidden=\"true\">*</span>"
        } else {
            ""
        };
        html.push_str(&format!(
            "<label for=\"{}\">{}{}</label>\n",
            html_escape(&field_id),
            html_escape(label),
            required_marker
        ));
    }
    if kind.eq_ignore_ascii_case("select") {
        let mut select_attrs = String::new();
        if let Some(value) = form_prop(props, "autocomplete") {
            select_attrs.push_str(&format!(" autocomplete=\"{}\"", html_escape(value)));
        }
        html.push_str(&format!(
            "<select id=\"{}\" name=\"{}\"{}{}>\n",
            html_escape(&field_id),
            html_escape(name),
            select_attrs,
            required_attr
        ));
        if let Some(placeholder) = form_prop(props, "placeholder").filter(|v| !v.is_empty()) {
            let disabled_attr = if required { " disabled" } else { "" };
            html.push_str(&format!(
                "<option value=\"\"{} selected>{}</option>\n",
                disabled_attr,
                html_escape(placeholder)
            ));
        }
        for (_, raw) in props.iter().filter(|(k, _)| k == "option") {
            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }
            let (option_value, option_label) = match raw.split_once('|') {
                Some((value, label)) => (value.trim(), label.trim()),
                None => (raw, raw),
            };
            let selected_attr = if !value.is_empty() && value == option_value {
                " selected"
            } else {
                ""
            };
            html.push_str(&format!(
                "<option value=\"{}\"{}>{}</option>\n",
                html_escape(option_value),
                selected_attr,
                html_escape(option_label)
            ));
        }
        html.push_str("</select>\n");
    } else if kind.eq_ignore_ascii_case("textarea") {
        html.push_str(&format!(
            "<textarea id=\"{}\" name=\"{}\"{}{}>{}</textarea>\n",
            html_escape(&field_id),
            html_escape(name),
            attrs,
            required_attr,
            html_escape(value)
        ));
    } else {
        let value_attr = if value.is_empty() {
            String::new()
        } else {
            format!(" value=\"{}\"", html_escape(value))
        };
        html.push_str(&format!(
            "<input id=\"{}\" name=\"{}\" type=\"{}\"{}{}{}>\n",
            html_escape(&field_id),
            html_escape(name),
            html_escape(kind),
            attrs,
            value_attr,
            required_attr
        ));
    }
    html.push_str("</div>\n");
    html
}

pub fn render_block_field(_state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let props = collect_block_props(buffer);
    render_form_field("form", "block-form-field", &props)
}

pub fn render_block_submit(_state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let props = collect_block_props(buffer);
    let label = form_prop(&props, "label")
        .or_else(|| form_prop(&props, "text"))
        .unwrap_or("enviar");
    let id_attr = form_prop(&props, "id")
        .map(|v| format!(" id=\"{}\"", html_escape(v)))
        .unwrap_or_default();
    let class_attr_value = form_prop(&props, "class")
        .map(|v| format!(" class=\"{}\"", html_escape(v)))
        .unwrap_or_default();
    format!(
        "<button type=\"submit\"{}{}>{}</button>\n",
        id_attr,
        class_attr_value,
        html_escape(label)
    )
}

pub fn render_block_form(_state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }

    let (props, children) = collect_form_parts(buffer);
    let prop = |key: &str| form_prop(&props, key);

    let id = prop("id").unwrap_or("");
    let wrapper_class = prop("class")
        .or_else(|| prop("wrapper_class"))
        .unwrap_or("block-form");
    let form_class = prop("form_class").unwrap_or("block-form-form");
    let field_class = prop("field_class").unwrap_or("block-form-field");
    let actions_class = prop("actions_class").unwrap_or("block-form-actions");
    let status_class = prop("status_class").unwrap_or("block-form-status");
    let note_class = prop("note_class").unwrap_or("block-form-note");
    let honeypot_class = prop("honeypot_class").unwrap_or("block-form-honeypot");
    let action = prop("action").unwrap_or("");
    let method = prop("method").unwrap_or("post");
    let note = prop("note").unwrap_or("");
    let note_id = prop("note_id").unwrap_or("");
    let is_contact = prop("handler")
        .map(|v| v.eq_ignore_ascii_case("contact"))
        .unwrap_or(false);

    let field_prefix = if id.is_empty() { "form" } else { id };
    let id_attr = if id.is_empty() {
        String::new()
    } else {
        format!(" id=\"{}\"", html_escape(id))
    };
    let action_attr = if action.is_empty() {
        String::new()
    } else {
        format!(" action=\"{}\"", html_escape(action))
    };
    let data_attr = if is_contact { " data-contact-form" } else { "" };

    let submit_child = children.iter().find(|c| c.kind == "submit");
    let submit_label = submit_child
        .and_then(|c| form_prop(&c.props, "label").or_else(|| form_prop(&c.props, "text")))
        .or_else(|| prop("submit"))
        .unwrap_or("enviar");
    let submit_id_attr = submit_child
        .and_then(|c| form_prop(&c.props, "id"))
        .map(|v| format!(" id=\"{}\"", html_escape(v)))
        .unwrap_or_default();
    let submit_class_attr = submit_child
        .and_then(|c| form_prop(&c.props, "class"))
        .map(|v| format!(" class=\"{}\"", html_escape(v)))
        .unwrap_or_default();

    let mut html = format!(
        "<div{}{}>\n<form{}{} method=\"{}\"{}>\n",
        id_attr,
        class_attr(wrapper_class),
        class_attr(form_class),
        action_attr,
        html_escape(method),
        data_attr
    );

    for field in props.iter().filter(|(k, _)| k == "field") {
        let reference = strip_quotes(field.1.trim()).trim();
        if reference.is_empty() {
            continue;
        }
        if let Some(child) = children
            .iter()
            .find(|c| c.kind == "field" && c.id == reference)
        {
            html.push_str(&render_form_field(field_prefix, field_class, &child.props));
        } else if reference.contains('=') || reference.contains(',') {
            let fprops = parse_form_props(reference);
            html.push_str(&render_form_field(field_prefix, field_class, &fprops));
        }
    }

    for honeypot in props.iter().filter(|(k, _)| k == "honeypot") {
        let name = honeypot.1.trim();
        if name.is_empty() {
            continue;
        }
        let field_id = format!("{}-{}", field_prefix, name);
        html.push_str(&format!(
            "<div{} aria-hidden=\"true\">\n",
            class_attr(honeypot_class)
        ));
        html.push_str(&format!(
            "<label for=\"{}\">{}</label>\n",
            html_escape(&field_id),
            html_escape(name)
        ));
        html.push_str(&format!(
            "<input id=\"{}\" name=\"{}\" type=\"text\" tabindex=\"-1\" autocomplete=\"off\">\n",
            html_escape(&field_id),
            html_escape(name)
        ));
        html.push_str("</div>\n");
    }

    let submit_data = if is_contact { " data-contact-submit" } else { "" };
    let status_data = if is_contact { " data-contact-status" } else { "" };
    html.push_str(&format!("<div{}>\n", class_attr(actions_class)));
    html.push_str(&format!(
        "<button type=\"submit\"{}{}{}>{}</button>\n",
        submit_id_attr,
        submit_class_attr,
        submit_data,
        html_escape(submit_label)
    ));
    html.push_str(&format!(
        "<p{} role=\"status\" aria-live=\"polite\"{}></p>\n",
        class_attr(status_class),
        status_data
    ));
    html.push_str("</div>\n</form>\n");

    if !note.is_empty() {
        let note_id_attr = if note_id.is_empty() {
            String::new()
        } else {
            format!(" id=\"{}\"", html_escape(note_id))
        };
        html.push_str(&format!(
            "<p{}{}>{}</p>\n",
            class_attr(note_class),
            note_id_attr,
            html_escape(note)
        ));
    }
    html.push_str("</div>\n");
    html
}

pub fn render_block_buttons(_state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let mut b_id = "rnd-btns".to_string();
    let mut b_width = String::new();
    let mut b_style = String::new();
    let mut btns: Vec<String> = Vec::new();

    let mut current_key = String::new();
    let mut current_val = String::new();
    let flush = |k: &str,
                 v: &str,
                 b_id: &mut String,
                 b_width: &mut String,
                 b_style: &mut String,
                 btns: &mut Vec<String>| {
        match k {
            "__id__" => *b_id = v.to_string(),
            "button" => btns.push(v.to_string()),
            "__width__" => *b_width = v.to_string(),
            "__style__" => *b_style = v.to_string(),
            _ => {}
        }
    };

    for b_line in buffer {
        let l_trim = b_line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if let Some(idx) = after_col.find(':') {
                let k_part = &after_col[..idx];
                if !k_part.is_empty()
                    && k_part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut b_id,
                            &mut b_width,
                            &mut b_style,
                            &mut btns,
                        );
                    }
                    current_key = k_part.to_string();
                    current_val = after_col[idx + 1..].trim().to_string();
                    continue;
                }
            }
        }
        if !current_key.is_empty() {
            current_val.push('\n');
            current_val.push_str(strip_field_prefix(b_line));
        }
    }
    if !current_key.is_empty() {
        flush(
            &current_key,
            &current_val,
            &mut b_id,
            &mut b_width,
            &mut b_style,
            &mut btns,
        );
    }

    let style_attr = get_style_attr(&b_width, &b_style);
    let mut html = format!(
        "<buttons id=\"block-card-buttons-{}\" class=\"block-card-buttons\"{}>\n",
        b_id, style_attr
    );

    for (idx, btn) in btns.iter().enumerate() {
        let mut temp_text = extract_prop_val(btn, "text").unwrap_or_default();
        let mut temp_url = extract_prop_val(btn, "url").unwrap_or_default();

        if temp_url.is_empty() {
            if let Some(p) = extract_prop_val(btn, "path") {
                temp_url = if p.starts_with('/') {
                    p
                } else {
                    format!("/{}", p)
                };
                if let Some(stem) = temp_url.strip_suffix(".md") {
                    temp_url = format!("{}.html", stem);
                } else if !temp_url.contains('.') {
                    temp_url.push_str(".html");
                }
            }
        }
        if temp_text.is_empty() && !temp_url.is_empty() {
            let fname = temp_url.rsplit('/').next().unwrap_or(&temp_url);
            let stem = fname.split('.').next().unwrap_or(fname);
            temp_text = stem.replace(['-', '_'], " ");
        }
        let js_click = if temp_url.starts_with("http://") || temp_url.starts_with("https://") {
            format!("window.open('{}', '_blank');", temp_url)
        } else {
            format!("window.location.href='{}';", temp_url)
        };
        html.push_str(&format!(
            "    <button id=\"block-card-button-{}-{}\" class=\"block-card-button-{}\" href=\"{}\" onclick=\"{}\">{}</button>\n",
            idx + 1,
            b_id,
            idx + 1,
            temp_url,
            js_click,
            temp_text
        ));
    }
    html.push_str("</buttons>\n");
    html
}

fn extract_prop_val(s: &str, key: &str) -> Option<String> {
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
        let end = rest.find(',').unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    }
}

pub fn render_block_card(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let mut b_id = "rnd-card".to_string();
    let mut c_cover = String::new();
    let mut c_text = String::new();
    let mut b_width = String::new();
    let mut b_style = String::new();
    let mut btns: Vec<String> = Vec::new();

    let mut current_key = String::new();
    let mut current_val = String::new();

    let flush = |k: &str,
                 v: &str,
                 b_id: &mut String,
                 c_cover: &mut String,
                 c_text: &mut String,
                 btns: &mut Vec<String>,
                 b_width: &mut String,
                 b_style: &mut String| {
        match k {
            "__id__" => *b_id = v.to_string(),
            "cover" => *c_cover = v.to_string(),
            "text" => *c_text = v.to_string(),
            "button" => btns.push(v.to_string()),
            "__width__" => *b_width = v.to_string(),
            "__style__" => *b_style = v.to_string(),
            _ => {}
        }
    };

    for b_line in buffer {
        let l_trim = b_line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if let Some(idx) = after_col.find(':') {
                let k_part = &after_col[..idx];
                if !k_part.is_empty()
                    && k_part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut b_id,
                            &mut c_cover,
                            &mut c_text,
                            &mut btns,
                            &mut b_width,
                            &mut b_style,
                        );
                    }
                    current_key = k_part.to_string();
                    current_val = after_col[idx + 1..].trim().to_string();
                    continue;
                }
            }
        }
        if !current_key.is_empty() {
            current_val.push('\n');
            current_val.push_str(strip_field_prefix(b_line));
        }
    }
    if !current_key.is_empty() {
        flush(
            &current_key,
            &current_val,
            &mut b_id,
            &mut c_cover,
            &mut c_text,
            &mut btns,
            &mut b_width,
            &mut b_style,
        );
    }

    let style_attr = get_style_attr(&b_width, &b_style);
    let mut html = format!(
        "<card id=\"block-card-{}\" class=\"block-card\"{}>\n",
        b_id, style_attr
    );

    if !c_cover.is_empty() {
        let mut cover_src = c_cover;
        if !cover_src.starts_with("http://")
            && !cover_src.starts_with("https://")
            && !cover_src.starts_with('/')
        {
            if !cover_src.contains('.') {
                let base = state.ctx.cfg.build_dir.join("_assets");
                for ext in ["webp", "png", "jpg", "jpeg"] {
                    if base.join(format!("{}.{}", cover_src, ext)).exists() {
                        cover_src = format!("{}.{}", cover_src, ext);
                        break;
                    }
                }
            }
            cover_src = format!("/_assets/{}", cover_src);
        }
        html.push_str(&format!(
            "    <cover id=\"block-card-cover-{}\" class=\"block-card-cover\">\n        <img id=\"block-card-cover-img-{}\" class=\"block-card-cover-img\" src=\"{}\"></img>\n    </cover>\n",
            b_id, b_id, cover_src
        ));
    }

    if !c_text.is_empty() {
        let expanded = c_text.replace("\\n", "\n");
        let parsed = parse_block_field(state, &expanded, "");
        html.push_str(&format!(
            "    <text id=\"block-card-text-{}\" class=\"block-card-text\">{}</text>\n",
            b_id, parsed
        ));
    }

    if !btns.is_empty() {
        let mut fake = vec![format!(":: __id__: {}", b_id)];
        for btn in btns {
            fake.push(format!(":: button: {}", btn));
        }
        html.push_str(&render_block_buttons(state, &fake));
    }
    html.push_str("</card>\n");
    html
}

fn extract_child_id(child_buffer: &[String]) -> Option<String> {
    for l in child_buffer {
        let t = l.trim_start();
        if let Some(after) = t.strip_prefix("::") {
            let after = after.trim_start();
            if let Some(rest) = after.strip_prefix("__id__") {
                let rest = rest.trim_start();
                if let Some(val) = rest.strip_prefix(':') {
                    return Some(val.trim().to_string());
                }
            }
        }
    }
    None
}

fn parse_open_block_line(line: &str) -> Option<(&str, &str)> {
    let trimmed_end = line.trim_end();
    let trimmed_start = trimmed_end.trim_start();
    let indent = &line[..line.len() - line.trim_start().len()];
    if trimmed_start.starts_with("{{") && trimmed_start.ends_with("}}") {
        let inner = trimmed_start[2..trimmed_start.len() - 2].trim();
        if inner == "block.end" {
            return Some((indent, "end"));
        } else if let Some(bname) = inner.strip_prefix("block.") {
            if !bname.is_empty()
                && bname
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Some((indent, bname));
            }
        }
    }
    None
}

pub fn render_block_text(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let mut t_id = "rnd-text".to_string();
    let mut t_text = String::new();
    let mut b_width = String::new();
    let mut b_style = String::new();
    let mut t_width = String::new();
    let mut t_style = String::new();

    let mut child_html: HashMap<String, String> = HashMap::new();
    let mut child_order: Vec<String> = Vec::new();
    let mut in_child = false;
    let mut child_name = String::new();
    let mut child_indent = String::new();
    let mut child_buffer: Vec<String> = Vec::new();

    let mut current_key = String::new();
    let mut current_val = String::new();

    let flush = |k: &str,
                 v: &str,
                 t_id: &mut String,
                 t_text: &mut String,
                 b_width: &mut String,
                 b_style: &mut String,
                 t_width: &mut String,
                 t_style: &mut String| {
        let v_clean = v.trim_start_matches(['\n', '\r']).trim_end();
        match k {
            "__id__" => *t_id = v_clean.to_string(),
            "text" => *t_text = v_clean.to_string(),
            "__width__" => *b_width = v_clean.to_string(),
            "__style__" => *b_style = v_clean.to_string(),
            "width" => *t_width = v_clean.to_string(),
            "style" => *t_style = v_clean.to_string(),
            _ => {}
        }
    };

    for b_line in buffer {
        if in_child {
            if let Some((ind, btype)) = parse_open_block_line(b_line) {
                if btype == "end" && ind == child_indent {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut t_id,
                            &mut t_text,
                            &mut b_width,
                            &mut b_style,
                            &mut t_width,
                            &mut t_style,
                        );
                        current_key.clear();
                    }
                    let cid = extract_child_id(&child_buffer)
                        .unwrap_or_else(|| format!("child-{}", child_order.len()));
                    let rendered = dispatch_block(state, &child_name, &child_buffer);
                    child_html.insert(cid.clone(), rendered);
                    child_order.push(cid);
                    in_child = false;
                    continue;
                }
            }
            child_buffer.push(b_line.clone());
            continue;
        }

        if let Some((ind, btype)) = parse_open_block_line(b_line) {
            if btype != "end" {
                in_child = true;
                child_indent = ind.to_string();
                child_name = btype.to_string();
                child_buffer.clear();
                if !current_key.is_empty() {
                    flush(
                        &current_key,
                        &current_val,
                        &mut t_id,
                        &mut t_text,
                        &mut b_width,
                        &mut b_style,
                        &mut t_width,
                        &mut t_style,
                    );
                    current_key.clear();
                }
                continue;
            }
        }

        let l_trim = b_line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if after_col.starts_with("end:") || after_col.starts_with("end ") {
                if !current_key.is_empty() {
                    flush(
                        &current_key,
                        &current_val,
                        &mut t_id,
                        &mut t_text,
                        &mut b_width,
                        &mut b_style,
                        &mut t_width,
                        &mut t_style,
                    );
                    current_key.clear();
                }
                continue;
            }
            if let Some(idx) = after_col.find(':') {
                let k_part = &after_col[..idx];
                if !k_part.is_empty()
                    && k_part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut t_id,
                            &mut t_text,
                            &mut b_width,
                            &mut b_style,
                            &mut t_width,
                            &mut t_style,
                        );
                    }
                    current_key = k_part.to_string();
                    current_val = after_col[idx + 1..].trim().to_string();
                    continue;
                }
            }
        }
        if !current_key.is_empty() {
            current_val.push('\n');
            current_val.push_str(strip_field_prefix(b_line));
        }
    }
    if !current_key.is_empty() {
        flush(
            &current_key,
            &current_val,
            &mut t_id,
            &mut t_text,
            &mut b_width,
            &mut b_style,
            &mut t_width,
            &mut t_style,
        );
    }

    let parsed_text = parse_block_field(state, &t_text, "");
    let style_attr = get_style_attr(&b_width, &b_style);
    let tag_style_attr = get_style_attr(&t_width, &t_style);

    let mut html = format!(
        "<div id=\"block-text-wrapper-{}\" class=\"block-text-wrapper\"{}>\n    <text id=\"block-text-{}\" class=\"block-text\"{}>\n        {}\n",
        t_id, style_attr, t_id, tag_style_attr, parsed_text
    );
    for cid in &child_order {
        if let Some(ch) = child_html.get(cid) {
            html.push_str(ch);
            html.push('\n');
        }
    }
    html.push_str("    </text>\n</div>\n");
    html
}

pub fn render_block_row(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let mut r_id = "rnd-row".to_string();
    let mut r_gap = String::new();
    let mut b_width = String::new();
    let mut b_style = String::new();
    let mut items: Vec<String> = Vec::new();
    let mut child_html: HashMap<String, String> = HashMap::new();

    let mut in_child = false;
    let mut child_name = String::new();
    let mut child_indent = String::new();
    let mut child_buffer: Vec<String> = Vec::new();

    let mut current_key = String::new();
    let mut current_val = String::new();

    let flush = |k: &str,
                 v: &str,
                 r_id: &mut String,
                 r_gap: &mut String,
                 items: &mut Vec<String>,
                 b_width: &mut String,
                 b_style: &mut String| {
        let v_clean = v.trim_start_matches(['\n', '\r']).trim_end();
        match k {
            "__id__" => *r_id = v_clean.to_string(),
            "gap" => *r_gap = v_clean.to_string(),
            "item" => items.push(v_clean.to_string()),
            "__width__" => *b_width = v_clean.to_string(),
            "__style__" => *b_style = v_clean.to_string(),
            _ => {}
        }
    };

    for b_line in buffer {
        if in_child {
            if let Some((ind, btype)) = parse_open_block_line(b_line) {
                if btype == "end" && ind == child_indent {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut r_id,
                            &mut r_gap,
                            &mut items,
                            &mut b_width,
                            &mut b_style,
                        );
                        current_key.clear();
                    }
                    let cid_opt = extract_child_id(&child_buffer);
                    let rendered = dispatch_block(state, &child_name, &child_buffer);
                    if let Some(cid) = cid_opt {
                        child_html.insert(cid, rendered);
                    }
                    in_child = false;
                    continue;
                }
            }
            child_buffer.push(b_line.clone());
            continue;
        }

        if let Some((ind, btype)) = parse_open_block_line(b_line) {
            if btype != "end" {
                in_child = true;
                child_indent = ind.to_string();
                child_name = btype.to_string();
                child_buffer.clear();
                if !current_key.is_empty() {
                    flush(
                        &current_key,
                        &current_val,
                        &mut r_id,
                        &mut r_gap,
                        &mut items,
                        &mut b_width,
                        &mut b_style,
                    );
                    current_key.clear();
                }
                continue;
            }
        }

        let l_trim = b_line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if let Some(idx) = after_col.find(':') {
                let k_part = &after_col[..idx];
                if !k_part.is_empty()
                    && k_part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut r_id,
                            &mut r_gap,
                            &mut items,
                            &mut b_width,
                            &mut b_style,
                        );
                    }
                    current_key = k_part.to_string();
                    current_val = after_col[idx + 1..].trim().to_string();
                    continue;
                }
            }
        }
        if !current_key.is_empty() {
            current_val.push('\n');
            current_val.push_str(strip_field_prefix(b_line));
        }
    }
    if !current_key.is_empty() {
        flush(
            &current_key,
            &current_val,
            &mut r_id,
            &mut r_gap,
            &mut items,
            &mut b_width,
            &mut b_style,
        );
    }

    let items_style = if !r_gap.is_empty() {
        let gap_v = if r_gap.bytes().all(|b| b.is_ascii_digit()) {
            format!("{}px", r_gap)
        } else {
            r_gap
        };
        format!(" style=\"gap: {};\"", gap_v)
    } else {
        String::new()
    };

    let style_attr = get_style_attr(&b_width, &b_style);
    let mut html = format!(
        "<row id=\"block-row-{}\" class=\"block-row\"{}>\n    <items id=\"block-row-items-{}\" class=\"block-row-items\"{}>\n",
        r_id, style_attr, r_id, items_style
    );

    for (idx, it) in items.iter().enumerate() {
        let (it_id, it_pos) = parse_id_pos_spec(it);
        let mut class_attr = format!("block-row-item-{}", idx + 1);
        let mut inline_child_style = String::new();
        if !it_pos.is_empty() {
            class_attr.push_str(&format!(" pos-{}", it_pos));
            match it_pos.as_str() {
                "center" => inline_child_style = " style=\"display: flex; flex-direction: column; justify-content: center; align-items: center; text-align: center;\"".to_string(),
                "left" => inline_child_style = " style=\"display: flex; flex-direction: column; justify-content: flex-start; align-items: flex-start; text-align: left;\"".to_string(),
                "right" => inline_child_style = " style=\"display: flex; flex-direction: column; justify-content: flex-end; align-items: flex-end; text-align: right;\"".to_string(),
                _ => {}
            }
        }
        let child_content = child_html.get(&it_id).map(|s| s.as_str()).unwrap_or("");
        html.push_str(&format!(
            "        <item id=\"block-row-item-{}-{}\" class=\"{}\" data-pos=\"{}\"{}>\n{}        </item>\n",
            idx + 1,
            r_id,
            class_attr,
            it_pos,
            inline_child_style,
            child_content
        ));
    }
    html.push_str("    </items>\n</row>\n");
    html
}

fn parse_id_pos_spec(spec: &str) -> (String, String) {
    let mut id = String::new();
    let mut pos = String::new();
    if spec.contains('=') {
        for tok in spec.split(',') {
            let tok = tok.trim();
            if let Some(v) = tok.strip_prefix("id=") {
                id = strip_quotes(v).trim().to_string();
            } else if let Some(v) = tok.strip_prefix("pos=") {
                pos = strip_quotes(v).trim().to_string();
            }
        }
    } else {
        id = strip_quotes(spec).trim().to_string();
    }
    (id, pos)
}

pub fn render_block_carousel(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let mut c_id = "rnd-carousel".to_string();
    let mut c_items = "1".to_string();
    let mut b_width = String::new();
    let mut b_style = String::new();
    let mut items: Vec<String> = Vec::new();
    let mut child_html: HashMap<String, String> = HashMap::new();

    let mut in_child = false;
    let mut child_name = String::new();
    let mut child_buffer: Vec<String> = Vec::new();
    let mut current_key = String::new();
    let mut current_val = String::new();

    let flush = |k: &str,
                 v: &str,
                 c_id: &mut String,
                 c_items: &mut String,
                 items: &mut Vec<String>,
                 b_width: &mut String,
                 b_style: &mut String| {
        let v_clean = v.trim_start_matches(['\n', '\r']).trim_end();
        match k {
            "__id__" => *c_id = v_clean.to_string(),
            "item" => {
                let id_part = v_clean.strip_prefix("id=").unwrap_or(v_clean);
                items.push(id_part.to_string());
            }
            "items" => *c_items = v_clean.to_string(),
            "__width__" => *b_width = v_clean.to_string(),
            "__style__" => *b_style = v_clean.to_string(),
            _ => {}
        }
    };

    for b_line in buffer {
        if in_child {
            if let Some((_, btype)) = parse_open_block_line(b_line) {
                if btype == "end" {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut c_id,
                            &mut c_items,
                            &mut items,
                            &mut b_width,
                            &mut b_style,
                        );
                        current_key.clear();
                    }
                    let cid_opt = extract_child_id(&child_buffer);
                    let rendered = dispatch_block(state, &child_name, &child_buffer);
                    if let Some(cid) = cid_opt {
                        child_html.insert(cid, rendered);
                    }
                    in_child = false;
                    continue;
                }
            }
            child_buffer.push(b_line.clone());
            continue;
        }

        if let Some((_, btype)) = parse_open_block_line(b_line) {
            if btype != "end" {
                in_child = true;
                child_name = btype.to_string();
                child_buffer.clear();
                if !current_key.is_empty() {
                    flush(
                        &current_key,
                        &current_val,
                        &mut c_id,
                        &mut c_items,
                        &mut items,
                        &mut b_width,
                        &mut b_style,
                    );
                    current_key.clear();
                }
                continue;
            }
        }

        let l_trim = b_line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if let Some(idx) = after_col.find(':') {
                let k_part = &after_col[..idx];
                if !k_part.is_empty()
                    && k_part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut c_id,
                            &mut c_items,
                            &mut items,
                            &mut b_width,
                            &mut b_style,
                        );
                    }
                    current_key = k_part.to_string();
                    current_val = after_col[idx + 1..].trim().to_string();
                    continue;
                }
            }
        }
        if !current_key.is_empty() {
            current_val.push('\n');
            current_val.push_str(strip_field_prefix(b_line));
        }
    }
    if !current_key.is_empty() {
        flush(
            &current_key,
            &current_val,
            &mut c_id,
            &mut c_items,
            &mut items,
            &mut b_width,
            &mut b_style,
        );
    }

    let raw_c_items = c_items.replace("&lt;", "<");
    let stripped: String = raw_c_items.chars().filter(|c| !c.is_whitespace()).collect();
    let (c_items_num, c_items_attr) = if let Some(num_s) = stripped.strip_prefix("<=") {
        if let Ok(n) = num_s.parse::<usize>() {
            (n.max(1), format!("<={}", n))
        } else {
            (1, "1".to_string())
        }
    } else if let Ok(n) = stripped.parse::<usize>() {
        (n.max(1), n.to_string())
    } else {
        (1, "1".to_string())
    };

    let style_attr = get_style_attr(&b_width, &b_style);
    let mut html = format!(
        "<carousel id=\"block-carousel-{}\" class=\"block-carousel\" data-items=\"{}\"{}>\n    <div class=\"carousel-wrapper\">\n        <button class=\"carousel-btn-prev\">Prev</button>\n        <slides id=\"block-carousel-slides-{}\" class=\"block-carousel-slides\">\n",
        c_id, c_items_attr, style_attr, c_id
    );

    for (idx, it) in items.iter().enumerate() {
        let clean_it = strip_quotes(it.split(',').next().unwrap_or(it)).trim();
        let display_style = if idx + 1 > c_items_num {
            " style=\"display: none;\""
        } else {
            ""
        };
        let child = child_html.get(clean_it).map(|s| s.as_str()).unwrap_or("");
        html.push_str(&format!(
            "            <slide id=\"block-carousel-slide-{}-{}\" class=\"block-carousel-slide\"{}>\n{}            </slide>\n",
            idx + 1,
            c_id,
            display_style,
            child
        ));
    }

    html.push_str("        </slides>\n        <button class=\"carousel-btn-next\">Next</button>\n    </div>\n    <nav class=\"carousel-dots\">\n");
    let dots_count = (items.len() + c_items_num - 1) / c_items_num;
    for j in 0..dots_count {
        let active = if j == 0 { " active" } else { "" };
        html.push_str(&format!(
            "        <button class=\"carousel-dot{}\" data-index=\"{}\"></button>\n",
            active, j
        ));
    }
    html.push_str("    </nav>\n</carousel>\n");
    html
}

pub fn render_block_grid(state: &mut RenderState, buffer: &[String]) -> String {
    if buffer.is_empty() {
        return String::new();
    }
    let mut g_id = "rnd-grid".to_string();
    let mut g_gap = String::new();
    let mut b_width = String::new();
    let mut b_style = String::new();
    let mut grid_rows: Vec<String> = Vec::new();
    let mut grid_child_html: HashMap<String, String> = HashMap::new();

    let mut in_child = false;
    let mut child_name = String::new();
    let mut child_indent = String::new();
    let mut child_buffer: Vec<String> = Vec::new();
    let mut current_key = String::new();
    let mut current_val = String::new();

    let flush = |k: &str,
                 v: &str,
                 g_id: &mut String,
                 g_gap: &mut String,
                 grid_rows: &mut Vec<String>,
                 b_width: &mut String,
                 b_style: &mut String| {
        let v_clean = v.trim_start_matches(['\n', '\r']).trim_end();
        match k {
            "__id__" => *g_id = v_clean.to_string(),
            "gap" => *g_gap = v_clean.to_string(),
            "row" => grid_rows.push(v_clean.to_string()),
            "__width__" => *b_width = v_clean.to_string(),
            "__style__" => *b_style = v_clean.to_string(),
            _ => {}
        }
    };

    for b_line in buffer {
        if in_child {
            if let Some((ind, btype)) = parse_open_block_line(b_line) {
                if btype == "end" && ind == child_indent {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut g_id,
                            &mut g_gap,
                            &mut grid_rows,
                            &mut b_width,
                            &mut b_style,
                        );
                        current_key.clear();
                    }
                    let cid_opt = extract_child_id(&child_buffer);
                    let rendered = dispatch_block(state, &child_name, &child_buffer);
                    if let Some(cid) = cid_opt {
                        grid_child_html.insert(cid, rendered);
                    }
                    in_child = false;
                    continue;
                }
            }
            child_buffer.push(b_line.clone());
            continue;
        }

        if let Some((ind, btype)) = parse_open_block_line(b_line) {
            if btype != "end" {
                in_child = true;
                child_indent = ind.to_string();
                child_name = btype.to_string();
                child_buffer.clear();
                if !current_key.is_empty() {
                    flush(
                        &current_key,
                        &current_val,
                        &mut g_id,
                        &mut g_gap,
                        &mut grid_rows,
                        &mut b_width,
                        &mut b_style,
                    );
                    current_key.clear();
                }
                continue;
            }
        }

        let l_trim = b_line.trim_start();
        if let Some(after_col) = l_trim.strip_prefix("::") {
            let after_col = after_col.trim_start();
            if let Some(idx) = after_col.find(':') {
                let k_part = &after_col[..idx];
                if !k_part.is_empty()
                    && k_part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if !current_key.is_empty() {
                        flush(
                            &current_key,
                            &current_val,
                            &mut g_id,
                            &mut g_gap,
                            &mut grid_rows,
                            &mut b_width,
                            &mut b_style,
                        );
                    }
                    current_key = k_part.to_string();
                    current_val = after_col[idx + 1..].trim().to_string();
                    continue;
                }
            }
        }
        if !current_key.is_empty() {
            current_val.push('\n');
            current_val.push_str(strip_field_prefix(b_line));
        }
    }
    if !current_key.is_empty() {
        flush(
            &current_key,
            &current_val,
            &mut g_id,
            &mut g_gap,
            &mut grid_rows,
            &mut b_width,
            &mut b_style,
        );
    }

    let rows_style = if !g_gap.is_empty() {
        let gap_v = if g_gap.bytes().all(|b| b.is_ascii_digit()) {
            format!("{}px", g_gap)
        } else {
            g_gap
        };
        format!(" style=\"gap: {};\"", gap_v)
    } else {
        String::new()
    };

    let style_attr = get_style_attr(&b_width, &b_style);
    let mut html = format!(
        "<grid id=\"block-grid-{}\" class=\"block-grid\"{}>\n    <rows id=\"block-grid-rows-{}\" class=\"block-grid-rows\"{}>\n",
        g_id, style_attr, g_id, rows_style
    );

    for r in &grid_rows {
        let (r_id, r_pos) = parse_id_pos_spec(r);
        let mut class_attr = "block-grid-row".to_string();
        let mut inline_child_style = String::new();
        if !r_pos.is_empty() {
            class_attr.push_str(&format!(" pos-{}", r_pos));
            match r_pos.as_str() {
                "center" => inline_child_style = " style=\"display: flex; flex-direction: column; justify-content: center; align-items: center; text-align: center;\"".to_string(),
                "left" => inline_child_style = " style=\"display: flex; flex-direction: column; justify-content: flex-start; align-items: flex-start; text-align: left;\"".to_string(),
                "right" => inline_child_style = " style=\"display: flex; flex-direction: column; justify-content: flex-end; align-items: flex-end; text-align: right;\"".to_string(),
                _ => {}
            }
        }
        let child_content = grid_child_html.get(&r_id).map(|s| s.as_str()).unwrap_or("");
        let target_tag = format!("<row id=\"block-row-{}\" class=\"block-row\">", r_id);
        if child_content.contains(&target_tag) {
            let new_tag = format!(
                "<row id=\"block-grid-row-{}\" class=\"block-row {}\" data-pos=\"{}\"{}>",
                r_id, class_attr, r_pos, inline_child_style
            );
            html.push_str(&child_content.replacen(&target_tag, &new_tag, 1));
        } else {
            html.push_str(&format!(
                "        <row id=\"block-grid-row-{}\" class=\"{}\" data-pos=\"{}\"{}>\n{}        </row>\n",
                r_id, class_attr, r_pos, inline_child_style, child_content
            ));
        }
    }
    html.push_str("    </rows>\n</grid>\n");
    html
}
