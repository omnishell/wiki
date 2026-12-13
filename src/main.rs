mod blocks;
mod bundle;
mod deps;
mod deploy;
mod diagram;
mod export;
mod minify;
mod model;
mod parser;
mod template;

use model::{
    compact_search_text, fnv1a_hash, json_escape, load_omni_env, render_latex_expr,
    scan_page_metadata_and_refs, slugify, sort_page_hierarchy, split_num_prefix, Config,
    DefRecord, PageMeta, PageRenderOutput, RefRecord, RenderState, WikiContext,
};
use parser::parse_page_body;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, RwLock};
use std::time::UNIX_EPOCH;
use template::{build_default_menu_html, build_featured_html, render_template};

fn main() {
    let cfg = parse_cli();

    // Subcommands that do not build the site (`target`/`deploy`) are handled
    // before any build directory or cache is touched.
    let raw_args: Vec<String> = env::args().skip(1).collect();
    if let Some(cmd) = raw_args.first() {
        if cmd == "target" || cmd == "deploy" {
            let omni = match find_arg_val("--config") {
                Some(cfg_file) => load_omni_env(Path::new(&cfg_file)),
                None => Default::default(),
            };
            deploy::run(cmd, &raw_args[1..], &omni);
            std::process::exit(0);
        }
    }

    if !cfg.export_target.is_empty() {
        let config_path = find_arg_val("--config");
        let omni = if let Some(cfg_file) = config_path.as_deref() {
            load_omni_env(Path::new(cfg_file))
        } else {
            Default::default()
        };
        let ok = export::run(
            &cfg,
            &omni,
            &cfg.export_target,
            &cfg.export_format,
            &cfg.export_out,
        );
        std::process::exit(if ok { 0 } else { 1 });
    }
    let _ = fs::create_dir_all(&cfg.cache_dir);
    let _ = fs::create_dir_all(&cfg.build_dir);

    let timings = env::var("WIKI_TIMINGS").is_ok();
    let mut timing_last = std::time::Instant::now();
    macro_rules! mark {
        ($name:expr) => {
            if timings {
                let now = std::time::Instant::now();
                eprintln!(
                    "wiki:timing: {:<14} {:>8.2} ms",
                    $name,
                    now.duration_since(timing_last).as_secs_f64() * 1000.0
                );
                timing_last = now;
            }
        };
    }

    let config_path = find_arg_val("--config");
    let omni = if let Some(cfg_file) = config_path.as_deref() {
        load_omni_env(Path::new(cfg_file))
    } else {
        Default::default()
    };

    let mut force_rebuild = cfg.force_rebuild;
    let clean_output = cfg.clean_output;
    let fresh_cache = cfg.fresh_cache;
    let hard_cache = cfg.hard_cache;
    let force_restore = cfg.force_restore;
    if fresh_cache {
        clear_all_caches(&cfg);
    } else if hard_cache {
        clear_incremental_caches(&cfg);
    }
    // 1. Check template + builder binary + registration config content fingerprint
    let mut tmpl_hash = compute_tree_fingerprint(&[
        cfg.template_dir.clone(),
        env::current_exe().unwrap_or_default(),
    ]);
    if let Some(cfg_file) = config_path.as_deref() {
        tmpl_hash.push_str(&compute_config_fingerprint(Path::new(cfg_file)));
    }
    let tmpl_cache_file = cfg.cache_dir.join("rust_tmpl.hash");
    let old_tmpl_hash = fs::read_to_string(&tmpl_cache_file).unwrap_or_default();
    let template_changed = tmpl_hash != old_tmpl_hash.trim();
    if template_changed {
        force_rebuild = true;
        let _ = fs::write(&tmpl_cache_file, format!("{}\n", tmpl_hash));
    }

    if cfg.target_page.is_empty() && clean_output {
        eprintln!(
            "wiki:info: Cleaning and preparing environment for '{}'...",
            cfg.wiki_name
        );
        if let Ok(entries) = fs::read_dir(&cfg.build_dir) {
            let cache_name = cfg.cache_dir.file_name();
            for entry in entries.flatten() {
                if Some(entry.file_name().as_os_str()) != cache_name {
                    let p = entry.path();
                    if p.is_dir() {
                        let _ = fs::remove_dir_all(p);
                    } else {
                        let _ = fs::remove_file(p);
                    }
                }
            }
        }
        let _ = fs::remove_file(cfg.cache_dir.join("rust_meta.cache"));
    }

    mark!("fingerprint");

    // 2. Sync _static only if static fingerprint changed or force_rebuild
    sync_static_if_needed(&cfg, force_rebuild);
    parser::sync_builtin_assets(&cfg.build_dir);
    mark!("static");

    // 3. Bundle & minify CSS/JS referenced by {{ wiki.head }}
    let bundles = bundle::prepare_bundles(&cfg, &omni);
    let bundle_sig = bundles_signature(&bundles);
    let bundle_hash_path = cfg.cache_dir.join("rust_bundle.hash");
    let old_bundle_sig = fs::read_to_string(&bundle_hash_path).unwrap_or_default();
    let bundle_changed = old_bundle_sig.trim() != format!("{:016x}", bundle_sig);
    mark!("bundles");

    // 3b. Fast path: if sources, templates, binary, config, static and assets
    // are all unchanged, every generated output is still valid.
    let content_fp = compute_dir_stat_fingerprint(&cfg.source_dir);
    let content_hash_path = cfg.cache_dir.join("rust_content.hash");
    let old_content_fp = fs::read_to_string(&content_hash_path).unwrap_or_default();
    if cfg.target_page.is_empty() {
        sync_assets_if_needed(&cfg, force_rebuild);
    }
    mark!("assets");
    if !fresh_cache
        && !template_changed
        && !bundle_changed
        && cfg.target_page.is_empty()
        && content_fp == old_content_fp.trim()
    {
        let cached_deps = deps::DepCache::load(&cfg.cache_dir.join("rust_deps.cache"));
        let caches_complete = cached_deps.complete
            && cached_deps.pages.keys().all(|slug| {
                cfg.cache_dir
                    .join(format!("{}_html.cache", slug))
                    .is_file()
                    && cfg
                        .cache_dir
                        .join(format!("{}_html.sig", slug))
                        .is_file()
                    && cfg.cache_dir.join(format!("{}_rust.idx", slug)).is_file()
            });
        if caches_complete
            && cfg.cache_dir.join("rust_search_manifest.json").is_file()
            && cfg.cache_dir.join("search_shards").is_dir()
            && cfg.cache_dir.join("rust_defs_manifest.json").is_file()
            && cfg.cache_dir.join("defs_shards").is_dir()
            && cfg.cache_dir.join("rust_refs_manifest.json").is_file()
            && cfg.cache_dir.join("refs_shards").is_dir()
            && (cfg.domain.is_empty() || cfg.cache_dir.join("rust_sitemap.xml").is_file())
        {
            let outputs_complete = cached_deps.pages.keys().all(|slug| {
                cfg.build_dir
                    .join(format!("{}.html", slug.replace('.', "/")))
                    .is_file()
            }) && cfg.build_dir.join("index.json").is_file()
                && cfg.build_dir.join("defs.json").is_file()
                && cfg.build_dir.join("refs.json").is_file()
                && (cfg.domain.is_empty() || cfg.build_dir.join("sitemap.xml").is_file());

            if outputs_complete && !force_restore {
                eprintln!(
                    "wiki:success: Wiki '{}' is up to date (no changes detected).",
                    cfg.wiki_name
                );
                return;
            }

            if restore_cached_site(&cfg, &cached_deps) {
                eprintln!(
                    "wiki:success: Restored cached build for '{}'.",
                    cfg.wiki_name
                );
                return;
            }
        }
    }

    // 4. Walk SOURCEDIR for *.wiki and *.md files
    let mut source_files: Vec<PathBuf> = Vec::new();
    collect_wiki_files(&cfg.source_dir, &mut source_files);
    source_files.sort();

    // Load cached metadata & refs if available
    let meta_cache_path = cfg.cache_dir.join("rust_meta.cache");
    let cached_entries = if fresh_cache {
        HashMap::new()
    } else {
        load_meta_cache(&meta_cache_path)
    };

    let mut pages: Vec<String> = Vec::with_capacity(source_files.len());
    let mut global_pages: Vec<String> = Vec::new();
    let mut nested_pages: Vec<String> = Vec::new();
    let mut page_meta: HashMap<String, PageMeta> = HashMap::with_capacity(source_files.len());
    let mut dir_weights: HashMap<String, String> = HashMap::new();
    let mut refs: HashMap<String, String> = omni.external_refs.clone();
    let mut search_block_types: BTreeSet<String> = BTreeSet::new();
    let mut block_title_keys: HashMap<String, String> = HashMap::new();
    search_block_types.insert("page".to_string());

    let mut dirty_count = 0usize;
    let found_paths: HashSet<String> = source_files
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let mut page_sources: HashMap<String, String> = HashMap::new();

    // Derive slugs and directory weights in source order, then scan pages in
    // parallel. Directory weights depend on the first numbered directory seen.
    let mut derived: Vec<(String, String)> = Vec::with_capacity(source_files.len());
    for file_path in &source_files {
        let rel = file_path.strip_prefix(&cfg.source_dir).unwrap_or(file_path);
        derived.push(derive_slug_and_dir_weights(rel, &mut dir_weights));
    }

    let scanned: Mutex<Vec<ScannedPage>> = Mutex::new(Vec::with_capacity(source_files.len()));
    let scan_queue = Mutex::new((0..source_files.len()).into_iter());
    let scan_jobs = cfg.jobs.max(1);
    std::thread::scope(|s| {
        for _ in 0..scan_jobs {
            let queue_ref = &scan_queue;
            let out_ref = &scanned;
            let cfg_ref = &cfg;
            let cached_ref = &cached_entries;
            let files_ref = &source_files;
            let derived_ref = &derived;
            s.spawn(move || loop {
                let index = {
                    let mut queue = queue_ref.lock().unwrap();
                    queue.next()
                };
                let Some(index) = index else { break };
                let file_path = &files_ref[index];
                let (clean_slug, implicit_weight) = derived_ref[index].clone();
                let (mtime, size) = file_mtime_size(file_path);

                let out_html = cfg_ref
                    .build_dir
                    .join(format!("{}.html", clean_slug.replace('.', "/")));
                let idx_cache = cfg_ref.cache_dir.join(format!("{}_rust.idx", clean_slug));

                let mut pm = PageMeta {
                    slug: clean_slug.clone(),
                    file_path: file_path.clone(),
                    mtime,
                    size,
                    implicit_weight,
                    dirty: true,
                    ..Default::default()
                };
                let mut page_refs = Vec::new();
                let mut content = None;
                let mut used_cache = false;

                if !force_rebuild {
                    if let Some(ce) = cached_ref.get(&file_path.to_string_lossy().into_owned()) {
                        if ce.mtime == mtime
                            && ce.size == size
                            && out_html.is_file()
                            && idx_cache.is_file()
                        {
                            pm.hash = ce.hash;
                            pm.title = ce.title.clone();
                            pm.weight = ce.weight.clone();
                            pm.template = ce.template.clone();
                            pm.tags = ce.tags.clone();
                            pm.thumb = ce.thumb.clone();
                            pm.related = ce.related.clone();
                            pm.author = ce.author.clone();
                            pm.partials = ce.partials.clone();
                            pm.vars = ce.vars.clone();
                            pm.block_types = ce.block_types.clone();
                            pm.block_title_keys = ce.block_title_keys.clone();
                            pm.dirty = false;
                            page_refs = ce.refs.clone();
                            used_cache = true;
                        }
                    }
                }

                if !used_cache {
                    let text = fs::read_to_string(file_path).unwrap_or_default();
                    pm.hash = fnv1a_hash(text.as_bytes());
                    scan_page_metadata_and_refs(&text, &clean_slug, &mut pm, &mut page_refs);

                    if let Some(ce) = cached_ref.get(&file_path.to_string_lossy().into_owned()) {
                        if !force_rebuild
                            && ce.hash == pm.hash
                            && out_html.is_file()
                            && idx_cache.is_file()
                        {
                            pm.dirty = false;
                        }
                    }
                    content = Some(text);
                }

                out_ref.lock().unwrap().push(ScannedPage {
                    index,
                    clean_slug,
                    pm,
                    refs: page_refs,
                    content,
                });
            });
        }
    });

    let mut scanned = scanned.into_inner().unwrap();
    scanned.sort_by_key(|item| item.index);
    for item in scanned {
        let clean_slug = item.clean_slug;
        let pm = item.pm;
        if pm.dirty {
            dirty_count += 1;
        }
        for (btype, rkey, anc) in item.refs {
            refs.insert(
                format!("{}::{}", btype, rkey),
                format!("{}:{}", clean_slug, anc),
            );
            refs.insert(
                format!("{}::{}::{}::{}", cfg.wiki_name, cfg.wiki_env, btype, rkey),
                format!("{}:{}", clean_slug, anc),
            );
        }
        if let Some(content) = item.content {
            page_sources.insert(clean_slug.clone(), content);
        }

        for bt in &pm.block_types {
            search_block_types.insert(bt.clone());
        }
        for (bk, bv) in &pm.block_title_keys {
            block_title_keys
                .entry(bk.clone())
                .or_insert_with(|| bv.clone());
        }

        if clean_slug.contains('.') {
            nested_pages.push(clean_slug.clone());
        } else {
            global_pages.push(clean_slug.clone());
        }
        pages.push(clean_slug.clone());
        page_meta.insert(clean_slug, pm);
    }

    mark!("scan");

    let deleted_count = cached_entries
        .keys()
        .filter(|k| !found_paths.contains(*k))
        .count();
    if deleted_count > 0 {
        remove_deleted_page_outputs(&cfg, &cached_entries, &found_paths);
    }

    // 4. Compute directory hierarchy & best pages
    let mut page_weights_map: HashMap<String, String> = dir_weights.clone();
    for (slug, pm) in &page_meta {
        if !page_weights_map.contains_key(slug) || pm.weight != "9999999" {
            page_weights_map.insert(slug.clone(), pm.weight.clone());
        }
    }

    let mut is_dir_page: HashSet<String> = HashSet::new();
    let mut dir_best_page: HashMap<String, String> = HashMap::new();
    let mut dir_best_weight: HashMap<String, u64> = HashMap::new();

    for p in &pages {
        let w = page_weights_map
            .get(p)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(9999999);
        let mut prefix = String::new();
        let parts: Vec<&str> = p.split('.').collect();
        for &head in &parts[..parts.len().saturating_sub(1)] {
            if prefix.is_empty() {
                prefix.push_str(head);
            } else {
                prefix.push('.');
                prefix.push_str(head);
            }
            is_dir_page.insert(prefix.clone());
            let cur_best_w = *dir_best_weight.get(&prefix).unwrap_or(&9999999);
            let cur_best_p = dir_best_page.get(&prefix).map(|s| s.as_str()).unwrap_or("");
            if w < cur_best_w || (w == cur_best_w && (cur_best_p.is_empty() || p.as_str() < cur_best_p))
            {
                dir_best_weight.insert(prefix.clone(), w);
                dir_best_page.insert(prefix.clone(), p.clone());
            }
        }
    }

    let sorted_pages_leaf_first = sort_page_hierarchy(
        &pages,
        '.',
        "leaf_first",
        None,
        &page_weights_map,
        "",
        Some(&dir_weights),
    );

    // 5. Build the content dependency graph before deciding what to render.
    let meta_sigs: HashMap<String, u64> = page_meta
        .iter()
        .map(|(slug, pm)| (slug.clone(), deps::page_meta_signature(pm)))
        .collect();
    let hierarchy_sig = deps::hierarchy_signature(
        &pages,
        &page_meta,
        &dir_weights,
        &is_dir_page,
        &dir_best_page,
        &sorted_pages_leaf_first,
    );
    let listing_sig = deps::listing_signature(&page_meta, &dir_weights);
    let refs_sig = deps::refs_signature(&refs);
    let scope_index = deps::ScopeIndex::new(&page_meta, &cfg.source_dir);
    let deps_cache_path = cfg.cache_dir.join("rust_deps.cache");
    let previous_deps = if fresh_cache {
        deps::DepCache::default()
    } else {
        deps::DepCache::load(&deps_cache_path)
    };
    let dep_dirty = if force_rebuild {
        HashSet::new()
    } else {
        deps::dependent_dirty_pages(
            &previous_deps,
            &page_meta,
            &meta_sigs,
            hierarchy_sig,
            listing_sig,
            refs_sig,
            &scope_index,
        )
    };

    let search_js = format_search_config_js(&search_block_types, &block_title_keys);
    let search_js_sig = fnv1a_hash(search_js.as_bytes());

    // A page body depends only on its source, refs, listings, and scoped
    // listings, not on the layout. Reuse it when those inputs are unchanged.
    let body_sigs: HashMap<String, u64> = if previous_deps.complete {
        page_meta
            .iter()
            .filter_map(|(slug, pm)| {
                let idx_cache = cfg.cache_dir.join(format!("{}_rust.idx", slug));
                if !idx_cache.is_file() {
                    return None;
                }
                let dep = previous_deps.pages.get(slug);
                let flags = dep.map(|d| d.flags).unwrap_or(0);
                let scopes = dep.map(|d| d.scopes.as_slice()).unwrap_or(&[]);
                let scope_sig = scope_index.signature(scopes, &page_meta);
                Some((
                    slug.clone(),
                    deps::body_signature(
                        &tmpl_hash,
                        pm.hash,
                        flags,
                        hierarchy_sig,
                        listing_sig,
                        refs_sig,
                        scope_sig,
                    ),
                ))
            })
            .collect()
    } else {
        HashMap::new()
    };
    let final_sigs: HashMap<String, u64> = body_sigs
        .iter()
        .map(|(slug, sig)| {
            (
                slug.clone(),
                deps::final_signature(*sig, search_js_sig, bundle_sig),
            )
        })
        .collect();

    // 6. Instantaneous short-circuit if nothing changed!
    if !force_rebuild
        && !bundle_changed
        && dirty_count == 0
        && deleted_count == 0
        && dep_dirty.is_empty()
        && cfg.target_page.is_empty()
        && cfg.build_dir.join("index.json").is_file()
        && cfg.build_dir.join("defs.json").is_file()
    {
        eprintln!(
            "wiki:success: Wiki '{}' is up to date (no changes detected).",
            cfg.wiki_name
        );
        return;
    }

    mark!("deps");

    // 9. Determine targets to render
    let build_targets: Vec<String> = if !cfg.target_page.is_empty() {
        if page_meta.contains_key(&cfg.target_page) {
            vec![cfg.target_page.clone()]
        } else {
            eprintln!("wiki:error: Page '{}' not found.", cfg.target_page);
            std::process::exit(1);
        }
    } else {
        pages.clone()
    };

    let mut render_targets: Vec<String> = build_targets
        .iter()
        .filter(|p| {
            let normally_needed = force_rebuild
                || bundle_changed
                || !cfg.target_page.is_empty()
                || page_meta.get(*p).map(|m| m.dirty).unwrap_or(true)
                || dep_dirty.contains(*p);
            if !normally_needed {
                return false;
            }
            if !cfg.target_page.is_empty() {
                return true;
            }
            let Some(final_sig) = final_sigs.get(*p) else {
                return true;
            };
            let out_html = cfg
                .build_dir
                .join(format!("{}.html", p.replace('.', "/")));
            let idx_cache = cfg.cache_dir.join(format!("{}_rust.idx", p));
            let html_cache = cfg.cache_dir.join(format!("{}_html.cache", p));
            !(out_html.is_file()
                && idx_cache.is_file()
                && html_cache_has_sig(&html_cache, *final_sig))
        })
        .cloned()
        .collect();
    // Largest-first scheduling keeps the parallel render tail short.
    render_targets.sort_by_key(|p| {
        std::cmp::Reverse(page_meta.get(p).map(|m| m.size).unwrap_or(0))
    });

    // 9. Load templates & LaTeX cache only if rendering pages
    let latex_cache_file = cfg.cache_dir.join("latex.cache");
    let initial_latex = if !render_targets.is_empty() {
        load_latex_cache(&latex_cache_file)
    } else {
        HashMap::new()
    };

    let mut layout_cache: HashMap<PathBuf, String> = HashMap::new();
    let mut page_tmpl_paths: HashMap<String, PathBuf> = HashMap::new();

    for p in &render_targets {
        if let Some(tmpl_path) = resolve_template_path(p, &page_meta, &omni, &cfg.template_dir) {
            if !layout_cache.contains_key(&tmpl_path) {
                if let Ok(raw) = fs::read_to_string(&tmpl_path) {
                    let expanded = template::expand_layout(&cfg, &tmpl_path, &raw);
                    layout_cache.insert(tmpl_path.clone(), expanded);
                }
            }
            page_tmpl_paths.insert(p.clone(), tmpl_path);
        }
    }

    let path_hashes: HashMap<PathBuf, u64> = page_meta
        .values()
        .map(|pm| (pm.file_path.clone(), pm.hash))
        .collect();
    let path_slugs: HashMap<PathBuf, String> = page_meta
        .values()
        .map(|pm| (pm.file_path.clone(), pm.slug.clone()))
        .collect();

    let mut ctx = WikiContext {
        cfg: cfg.clone(),
        omni,
        pages: pages.clone(),
        global_pages,
        nested_pages,
        sorted_pages_leaf_first,
        page_meta,
        path_hashes,
        path_slugs,
        dir_weights,
        is_dir_page,
        dir_best_page,
        refs,
        latex_cache: RwLock::new(initial_latex),
        layout_cache,
        css_bundles: bundles.css,
        js_bundles: bundles.js,
        wiki_menu_html: String::new(),
        wiki_featured_html: String::new(),
        search_js,
        block_cache_version: fnv1a_hash(format!("{}\x1f{:016x}", tmpl_hash, refs_sig).as_bytes()),
    };

    ctx.wiki_featured_html = build_featured_html(&ctx);
    ctx.wiki_menu_html = build_default_menu_html(&ctx, None);
    mark!("context");

    // 10. Pre-batch uncached LaTeX expressions in parallel before page rendering
    if !render_targets.is_empty() {
        prewarm_latex_parallel(&ctx, &render_targets, &page_sources);
    }
    mark!("latex");

    // 11. Render dirty pages in parallel across worker threads
    let rendered_outputs: Mutex<Vec<PageRenderOutput>> = Mutex::new(Vec::new());
    if !render_targets.is_empty() {
        let jobs = ctx.cfg.jobs.max(1);
        let queue = Mutex::new(render_targets.iter());
        std::thread::scope(|s| {
            for _ in 0..jobs {
                let q_ref = &queue;
                let ctx_ref = &ctx;
                let tmpl_ref = &page_tmpl_paths;
                let out_ref = &rendered_outputs;
                let sources_ref = &page_sources;
                let bodies_ref = &body_sigs;
                let tmpl_hash_ref = &tmpl_hash;
                s.spawn(move || loop {
                    let next_slug = {
                        let mut q = q_ref.lock().unwrap();
                        q.next().cloned()
                    };
                    let Some(slug) = next_slug else { break };
                    if let Some(tmpl_p) = tmpl_ref.get(&slug) {
                        if let Some(out) = render_single_page(
                            ctx_ref,
                            &slug,
                            tmpl_p,
                            sources_ref,
                            bodies_ref,
                            tmpl_hash_ref,
                            hierarchy_sig,
                            listing_sig,
                            refs_sig,
                            search_js_sig,
                            bundle_sig,
                        ) {
                            write_page_idx_cache(&ctx_ref.cfg.cache_dir, &out);
                            out_ref.lock().unwrap().push(out);
                        }
                    }
                });
            }
        });

        save_latex_cache(&latex_cache_file, &ctx.latex_cache.read().unwrap());
    }

    mark!("render");

    // Save updated metadata cache
    save_meta_cache(&meta_cache_path, &ctx);
    mark!("cache-meta");

    // Save the content dependency graph. A single-page build updates only the
    // rendered page entry and keeps the previous global signatures, so the next
    // full build still detects and rebuilds its dependents.
    {
        let outputs = rendered_outputs.lock().unwrap();
        let mut next_pages = previous_deps.pages.clone();
        let current_pages: HashSet<&str> = ctx.page_meta.keys().map(|s| s.as_str()).collect();
        next_pages.retain(|slug, _| current_pages.contains(slug.as_str()));
        for slug in &ctx.pages {
            if !next_pages.contains_key(slug) {
                if let Some(sig) = meta_sigs.get(slug) {
                    next_pages.insert(
                        slug.clone(),
                        deps::PageDep {
                            meta_sig: *sig,
                            flags: 0,
                            scope_sig: 0,
                            scopes: Vec::new(),
                        },
                    );
                }
            }
        }
        for out in outputs.iter() {
            if let Some(sig) = meta_sigs.get(&out.slug) {
                next_pages.insert(
                    out.slug.clone(),
                    deps::PageDep {
                        meta_sig: *sig,
                        flags: out.deps,
                        scope_sig: out.scope_sig,
                        scopes: out.scopes.clone(),
                    },
                );
            }
        }

        let is_full_build = ctx.cfg.target_page.is_empty();
        let cache = deps::DepCache {
            complete: is_full_build || previous_deps.complete,
            hierarchy_sig: if is_full_build {
                hierarchy_sig
            } else {
                previous_deps.hierarchy_sig
            },
            listing_sig: if is_full_build {
                listing_sig
            } else {
                previous_deps.listing_sig
            },
            refs_sig: if is_full_build {
                refs_sig
            } else {
                previous_deps.refs_sig
            },
            pages: next_pages,
        };
        cache.save(&deps_cache_path);
    }
    mark!("deps-cache");

    // If single-page build, we're done!
    if !ctx.cfg.target_page.is_empty() {
        return;
    }

    // 12. Merge search index & defs.json in memory
    let mut merged_shards: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut defs_records: Vec<DefRecord> = Vec::new();
    let mut refs_records: Vec<RefRecord> = Vec::new();
    let mut fresh_map: HashMap<String, PageRenderOutput> = rendered_outputs
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|o| (o.slug.clone(), o))
        .collect();

    for p in &ctx.pages {
        let category = p.rfind('.').map(|i| &p[..i]).unwrap_or(".");
        let shard = format!("shard-{:03}", fnv1a_hash(category.as_bytes()) % 16);
        if let Some(fresh) = fresh_map.remove(p) {
            for (k, v) in fresh.search_entries {
                merged_shards
                    .entry((k, shard.clone()))
                    .or_default()
                    .push_str(&v);
            }
            for (k, tk) in fresh.title_keys {
                block_title_keys.entry(k).or_insert(tk);
            }
            defs_records.extend(fresh.defs);
            refs_records.extend(fresh.refs);
        } else if let Some((entries, tkeys, defs, refs)) =
            read_page_idx_cache(&ctx.cfg.cache_dir, p)
        {
            for (k, v) in entries {
                merged_shards
                    .entry((k, shard.clone()))
                    .or_default()
                    .push_str(&v);
            }
            for (k, tk) in tkeys {
                block_title_keys.entry(k).or_insert(tk);
            }
            defs_records.extend(defs);
            refs_records.extend(refs);
        }
    }

    mark!("merge-index");
    std::thread::scope(|s| {
        let search_path = ctx.cfg.build_dir.join("index.json");
        let defs_path = ctx.cfg.build_dir.join("defs.json");
        let refs_path = ctx.cfg.build_dir.join("refs.json");
        let cache_dir = &ctx.cfg.cache_dir;
        let use_cache = true;
        s.spawn(move || write_search_index_json(&search_path, cache_dir, use_cache, &merged_shards));
        s.spawn(move || write_defs_index_json(&defs_path, cache_dir, use_cache, &defs_records));
        s.spawn(move || write_refs_index_json(&refs_path, cache_dir, use_cache, &refs_records));
        write_sitemap_xml(&ctx);
    });
    mark!("outputs");
    if ctx.cfg.target_page.is_empty() {
        let _ = fs::write(&content_hash_path, format!("{}\n", content_fp));
        let _ = fs::write(&bundle_hash_path, format!("{:016x}\n", bundle_sig));
    }
    let _ = timing_last;
}

fn render_single_page(
    ctx: &WikiContext,
    pagename: &str,
    tmpl_path: &Path,
    page_sources: &HashMap<String, String>,
    body_sigs: &HashMap<String, u64>,
    build_version: &str,
    hierarchy_sig: u64,
    listing_sig: u64,
    refs_sig: u64,
    search_js_sig: u64,
    bundle_sig: u64,
) -> Option<PageRenderOutput> {
    let pm = ctx.page_meta.get(pagename)?;
    let out_path = ctx
        .cfg
        .build_dir
        .join(format!("{}.html", pagename.replace('.', "/")));
    let idx_cache = ctx.cfg.cache_dir.join(format!("{}_rust.idx", pagename));
    let html_cache_path = ctx.cfg.cache_dir.join(format!("{}_html.cache", pagename));
    let body_sig = body_sigs.get(pagename).copied();
    let final_sig = body_sig.map(|sig| deps::final_signature(sig, search_js_sig, bundle_sig));

    if let (Some(sig), true) = (final_sig, idx_cache.is_file()) {
        if let Some(cached_html) = read_html_cache(&html_cache_path, sig) {
            if !out_path.is_file() {
                write_cached_html(&out_path, &cached_html, &ctx.cfg);
                println!("wiki:success: Cached -> {}", out_path.display());
            }
            return None;
        }
    }

    let raw_layout = ctx.layout_cache.get(tmpl_path)?;
    let raw_content = match page_sources.get(pagename) {
        Some(content) => std::borrow::Cow::Borrowed(content.as_str()),
        None => std::borrow::Cow::Owned(fs::read_to_string(&pm.file_path).ok()?),
    };

    let current_dir = pagename
        .rfind('.')
        .map(|i| &pagename[..i])
        .unwrap_or(".")
        .to_string();

    let body_cache_path = ctx.cfg.cache_dir.join(format!("{}_body.cache", pagename));
    let cached_body = body_sig.and_then(|sig| read_body_cache(&body_cache_path, sig));
    let body_reused = cached_body.is_some();

    let mut state = RenderState {
        ctx,
        pagename: pagename.to_string(),
        file_path: pm.file_path.clone(),
        current_dir: current_dir.clone(),
        page_vars: pm.vars.clone(),
        toc_html: String::new(),
        page_table_count: 0,
        page_diagram_count: 0,
        search_index_map: BTreeMap::new(),
        list_html_map: HashMap::new(),
        page_title_keys: HashMap::new(),
        defs: Vec::new(),
        refs: Vec::new(),
        block_cache_in: HashMap::new(),
        block_cache_out: HashMap::new(),
    };

    let body_html = if let Some(body) = cached_body {
        body
    } else {
        let body = parse_page_body(&mut state, &raw_content);

        // Add page & tag entries to search_index_map
        let plain_text = compact_search_text(&strip_html_tags(&body), 2000);
        let enc_url = json_escape(&format!("/{}.html", pagename.replace('.', "/")));
        let enc_pagename = json_escape(pagename);
        let enc_category = json_escape(&current_dir);
        let file_tags = state
            .page_vars
            .get("page.tags")
            .or_else(|| state.page_vars.get("tags"))
            .cloned()
            .unwrap_or_else(|| pm.tags.clone());
        let enc_tags = json_escape(&file_tags);

        state
            .search_index_map
            .entry("page".to_string())
            .or_default()
            .push_str(&format!(
                "{{\"url\":\"{}\",\"pagename\":\"{}\",\"category\":\"{}\",\"content\":\"{}\",\"globals.tags\":\"{}\"}},\n",
                enc_url,
                enc_pagename,
                enc_category,
                json_escape(&plain_text),
                enc_tags
            ));

        if !file_tags.is_empty() {
            let tag_buf = state.search_index_map.entry("tag".to_string()).or_default();
            for t in file_tags.split([',', ' ']) {
                let t = t.trim();
                if !t.is_empty() {
                    tag_buf.push_str(&format!(
                        "{{\"url\":\"{}\",\"tag\":\"{}\",\"pagename\":\"{}\"}},\n",
                        enc_url,
                        json_escape(t),
                        enc_pagename
                    ));
                }
            }
        }
        body
    };

    let rendered = render_template(&state, raw_layout, &body_html, &raw_content);
    let unminified_html = rendered.html;
    let body_sig = body_sig.unwrap_or_else(|| {
        deps::body_signature(
            build_version,
            pm.hash,
            rendered.flags,
            hierarchy_sig,
            listing_sig,
            refs_sig,
            rendered.scope_sig,
        )
    });
    if !body_reused {
        write_body_cache(&body_cache_path, body_sig, &body_html);
    }
    let final_sig = deps::final_signature(body_sig, search_js_sig, bundle_sig);
    write_html_cache(&html_cache_path, final_sig, &unminified_html);
    write_cached_html(&out_path, &unminified_html, &ctx.cfg);
    println!("wiki:success: Rendered -> {}", out_path.display());

    if body_reused {
        None
    } else {
        Some(PageRenderOutput {
            slug: pagename.to_string(),
            search_entries: state.search_index_map,
            title_keys: state.page_title_keys,
            deps: rendered.flags,
            scope_sig: rendered.scope_sig,
            scopes: rendered.scopes,
            defs: state.defs,
            refs: state.refs,
        })
    }
}

fn strip_html_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut text_start = 0;
    let mut in_tag = false;

    while i < bytes.len() {
        if in_tag {
            if bytes[i] == b'>' {
                in_tag = false;
                text_start = i + 1;
            }
        } else if bytes[i] == b'<' {
            if text_start < i {
                out.push_str(&html[text_start..i]);
            }
            in_tag = true;
        }
        i += 1;
    }
    if !in_tag && text_start < bytes.len() {
        out.push_str(&html[text_start..]);
    }
    out
}

fn prewarm_latex_parallel(
    ctx: &WikiContext,
    render_targets: &[String],
    page_sources: &HashMap<String, String>,
) {
    let mut tasks: Vec<(bool, String)> = Vec::new();
    let mut seen: HashSet<(bool, String)> = HashSet::new();

    {
        let cache = ctx.latex_cache.read().unwrap();
        for slug in render_targets {
            let Some(pm) = ctx.page_meta.get(slug) else {
                continue;
            };
            let text = match page_sources.get(slug) {
                Some(content) => std::borrow::Cow::Borrowed(content.as_str()),
                None => match fs::read_to_string(&pm.file_path) {
                    Ok(content) => std::borrow::Cow::Owned(content),
                    Err(_) => continue,
                },
            };
            extract_latex_from_source(&text, &mut |inline, expr| {
                let key = if inline {
                    format!("inline:{}", expr)
                } else {
                    format!("block:{}", expr)
                };
                if !cache.contains_key(&key) && seen.insert((inline, expr.to_string())) {
                    tasks.push((inline, expr.to_string()));
                }
            });
        }
    }

    if tasks.is_empty() {
        return;
    }

    let jobs = ctx.cfg.jobs.max(1);
    let q = Mutex::new(tasks.into_iter());
    std::thread::scope(|s| {
        for _ in 0..jobs {
            let q_ref = &q;
            let ctx_ref = ctx;
            s.spawn(move || loop {
                let item = q_ref.lock().unwrap().next();
                let Some((inline, expr)) = item else { break };
                if let Some(svg) = render_latex_expr(&ctx_ref.cfg.wiki_dir, &expr, inline) {
                    let key = if inline {
                        format!("inline:{}", expr)
                    } else {
                        format!("block:{}", expr)
                    };
                    ctx_ref.latex_cache.write().unwrap().insert(key, svg);
                }
            });
        }
    });
}

fn extract_latex_from_source<F: FnMut(bool, &str)>(text: &str, cb: &mut F) {
    let mut in_tex = 0u8;
    let mut tex_buf = String::new();

    for raw_line in text.lines() {
        let mut c_line = raw_line.trim_end_matches('\r').trim_start();
        if let Some(after) = c_line.strip_prefix("::") {
            c_line = after.trim_start();
        }
        let r_line = c_line.trim_end();

        if in_tex == 1 {
            if r_line.starts_with("{{")
                && r_line.ends_with("}}")
                && r_line[2..r_line.len() - 2].trim() == "block.end"
            {
                if !tex_buf.is_empty() {
                    cb(false, &tex_buf);
                }
                in_tex = 0;
                tex_buf.clear();
            } else {
                if !tex_buf.is_empty() {
                    tex_buf.push('\n');
                }
                tex_buf.push_str(c_line);
            }
            continue;
        } else if in_tex == 2 {
            if r_line == "$$" {
                if !tex_buf.is_empty() {
                    cb(false, &tex_buf);
                }
                in_tex = 0;
                tex_buf.clear();
            } else {
                if !tex_buf.is_empty() {
                    tex_buf.push('\n');
                }
                tex_buf.push_str(c_line);
            }
            continue;
        }

        if r_line.starts_with("{{")
            && r_line.ends_with("}}")
            && r_line[2..r_line.len() - 2].trim() == "block.tex"
        {
            in_tex = 1;
            tex_buf.clear();
            continue;
        }
        if r_line == "$$" {
            in_tex = 2;
            tex_buf.clear();
            continue;
        }
        if r_line.starts_with("$$") && r_line.ends_with("$$") && r_line.len() > 4 {
            let b_m = &r_line[2..r_line.len() - 2];
            if !b_m.is_empty() {
                cb(false, b_m);
            }
            continue;
        }

        if raw_line.contains('$') {
            let mut s = raw_line.replace("$$", "");
            while let Some(i1) = s.find('`') {
                let rest = &s[i1 + 1..];
                if let Some(i2) = rest.find('`') {
                    s = format!("{}{}", &s[..i1], &rest[i2 + 1..]);
                } else {
                    break;
                }
            }
            let mut rem = s.as_str();
            while let Some(i1) = rem.find('$') {
                let rest = &rem[i1 + 1..];
                if let Some(i2) = rest.find('$') {
                    let m = &rest[..i2];
                    if !m.is_empty() {
                        cb(true, m);
                    }
                    rem = &rest[i2 + 1..];
                } else {
                    break;
                }
            }
        }
    }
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

fn def_shard_id(key: &str) -> String {
    let shard = fnv1a_hash(key.as_bytes()) % 64;
    format!("shard-{:03}", shard)
}

fn remove_json_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            remove_json_files(&p);
            let _ = fs::remove_dir(&p);
        } else if p.extension().and_then(|e| e.to_str()) == Some("json") {
            let _ = fs::remove_file(p);
        }
    }
}

fn write_search_index_json(
    path: &Path,
    cache_dir: &Path,
    use_cache: bool,
    shards: &BTreeMap<(String, String), String>,
) {
    let Some(build_root) = path.parent() else {
        return;
    };
    let search_root = build_root.join("search");
    let cache_root = cache_dir.join("search_shards");
    let layout_path = cache_dir.join("rust_search_shard_layout");
    let layout = "fixed-16-v2";
    if fs::read_to_string(&layout_path).unwrap_or_default().trim() != layout {
        let _ = fs::remove_dir_all(&search_root);
        let _ = fs::remove_dir_all(&cache_root);
        let _ = fs::write(&layout_path, format!("{}\n", layout));
    }
    let _ = fs::create_dir_all(&search_root);
    let _ = fs::create_dir_all(&cache_root);

    let mut manifest_shards: Vec<(String, String)> = Vec::new();
    let mut build_sig = String::from("search-v3\x1f");
    for ((kind, shard), chunk) in shards {
        let items = chunk.trim_end_matches('\n').trim_end_matches(',');
        let body = format!(
            "{{\"type\":\"{}\",\"items\":[{}]}}\n",
            json_escape(kind),
            items
        );
        build_sig.push_str(kind);
        build_sig.push('\x1f');
        build_sig.push_str(shard);
        build_sig.push('\x1f');
        build_sig.push_str(&body);
        build_sig.push('\x1e');
        let rel = format!("{}/{}.json", kind, shard);
        let out_path = search_root.join(&rel);
        let cache_path = cache_root.join(&rel);
        write_if_changed(&out_path, &body);
        if use_cache {
            write_if_changed(&cache_path, &body);
        }
        manifest_shards.push((kind.clone(), format!("/search/{}", rel)));
    }
    let build_hash = fnv1a_hash(build_sig.as_bytes());

    let mut manifest = format!(
        "{{\n  \"version\": 3,\n  \"build\": \"{:016x}\",\n  \"shards\": [",
        build_hash
    );
    for (i, (kind, url)) in manifest_shards.iter().enumerate() {
        if i > 0 {
            manifest.push(',');
        }
        manifest.push_str(&format!(
            "\n    {{\"type\":\"{}\",\"url\":\"{}\"}}",
            json_escape(kind),
            json_escape(url)
        ));
    }
    manifest.push_str("\n  ]\n}\n");
    write_if_changed(path, &manifest);
    if use_cache {
        write_if_changed(&cache_dir.join("rust_search_manifest.json"), &manifest);
    }
    println!(
        "wiki:success: Generated sharded search index -> {}",
        search_root.display()
    );
}

fn write_defs_index_json(path: &Path, cache_dir: &Path, use_cache: bool, defs: &[DefRecord]) {
    let Some(build_root) = path.parent() else {
        return;
    };
    let defs_root = build_root.join("defs");
    let cache_shards = cache_dir.join("defs_shards");
    let cache_sigs = cache_dir.join("defs_sigs");
    let _ = fs::create_dir_all(&defs_root);
    let _ = fs::create_dir_all(&cache_shards);
    let _ = fs::create_dir_all(&cache_sigs);
    let layout_path = cache_dir.join("rust_defs_shard_layout");
    let layout = "fixed-64-v3";
    if fs::read_to_string(&layout_path).unwrap_or_default().trim() != layout {
        remove_json_files(&defs_root);
        remove_json_files(&cache_shards);
        let _ = fs::remove_dir_all(&cache_sigs);
        let _ = fs::create_dir_all(&cache_sigs);
        let _ = fs::write(&layout_path, format!("{}\n", layout));
    }

    let mut grouped: BTreeMap<String, Vec<&DefRecord>> = BTreeMap::new();
    for def in defs {
        grouped
            .entry(def_shard_id(&def.ref_key))
            .or_default()
            .push(def);
    }

    let mut shard_names: Vec<String> = Vec::new();
    let mut build_sig = String::from("defs-manifest-v3\x1f");

    for (shard, records) in grouped {
        let mut urls: HashMap<String, String> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        let mut deps: HashMap<String, Vec<String>> = HashMap::new();
        let mut seen_deps: HashSet<(String, String)> = HashSet::new();
        let mut slug_cache: HashMap<&str, String> = HashMap::new();
        for def in &records {
            let key = def.ref_key.clone();
            if !urls.contains_key(&key) {
                urls.insert(key.clone(), def.url.clone());
                order.push(key.clone());
            }
            if !def.related.is_empty() {
                for item in def.related.split(',') {
                    let raw = item.trim().strip_prefix("def.").unwrap_or(item.trim());
                    if raw.is_empty() {
                        continue;
                    }
                    let slug = match slug_cache.get(raw) {
                        Some(s) => s.clone(),
                        None => {
                            let s = slugify(raw);
                            slug_cache.insert(raw, s.clone());
                            s
                        }
                    };
                    if !slug.is_empty() && seen_deps.insert((key.clone(), slug.clone())) {
                        deps.entry(key.clone()).or_default().push(slug);
                    }
                }
            }
        }

        let mut sig_buf = String::from("defs-shard-v1\x1f");
        for key in &order {
            sig_buf.push_str(key);
            sig_buf.push('\x1f');
            sig_buf.push_str(urls.get(key).map(|s| s.as_str()).unwrap_or(""));
            sig_buf.push('\x1f');
            for d in deps.get(key).map(|v| v.as_slice()).unwrap_or(&[]) {
                sig_buf.push_str(d);
                sig_buf.push('\x1e');
            }
            sig_buf.push('\x1f');
        }
        let sig = fnv1a_hash(sig_buf.as_bytes());
        build_sig.push_str(&shard);
        build_sig.push('\x1f');
        build_sig.push_str(&format!("{:016x}", sig));
        build_sig.push('\x1e');
        let safe = shard.replace('/', "_");
        let sig_path = cache_sigs.join(format!("{}.sig", safe));
        let shard_path = defs_root.join(format!("{}.json", shard));
        let cache_shard_path = cache_shards.join(format!("{}.json", shard));
        let sig_matches = use_cache
            && fs::read_to_string(&sig_path)
                .map(|old| old.trim() == format!("{:016x}", sig))
                .unwrap_or(false)
            && shard_path.is_file();

        if !sig_matches {
            let mut out = String::from("{");
            for (i, key) in order.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&format!(
                    "\n  \"{}\": {{ \"url\": \"{}\", \"deps\": [{}] }}",
                    json_escape(key),
                    json_escape(urls.get(key).map(|s| s.as_str()).unwrap_or("")),
                    deps.get(key)
                        .map(|v| v.iter().map(|d| format!("\"{}\"", json_escape(d))).collect::<Vec<_>>().join(","))
                        .unwrap_or_default()
                ));
            }
            out.push_str("\n}\n");
            write_if_changed(&shard_path, &out);
            write_if_changed(&cache_shard_path, &out);
            let _ = fs::write(&sig_path, format!("{:016x}\n", sig));
        }

        shard_names.push(shard);
    }

    // Manifests used to embed a `key -> shard` map, which grew to hundreds of
    // kilobytes on large wikis and delayed opening the graph. Shards are now
    // located deterministically with FNV-1a in the client, so only the shard
    // list is needed. `build` lets clients cache shards safely.
    let build_hash = fnv1a_hash(build_sig.as_bytes());
    let mut manifest = format!(
        "{{\n  \"version\": 3,\n  \"build\": \"{:016x}\",\n  \"shardCount\": 64,\n  \"hash\": \"fnv1a64\",\n  \"shards\": [",
        build_hash
    );
    for (i, shard) in shard_names.iter().enumerate() {
        if i > 0 {
            manifest.push(',');
        }
        manifest.push_str(&format!("\"{}\"", json_escape(shard)));
    }
    manifest.push_str("]\n}\n");
    write_if_changed(path, &manifest);
    write_if_changed(&cache_dir.join("rust_defs_manifest.json"), &manifest);
    println!("wiki:success: Generated sharded defs index -> {}", defs_root.display());
}
fn ref_shard_id(key: &str) -> String {
    let shard = fnv1a_hash(key.as_bytes()) % 64;
    format!("shard-{:03}", shard)
}

fn write_refs_index_json(path: &Path, cache_dir: &Path, use_cache: bool, refs: &[RefRecord]) {
    let Some(build_root) = path.parent() else {
        return;
    };
    let refs_root = build_root.join("refs");
    let cache_shards = cache_dir.join("refs_shards");
    let cache_sigs = cache_dir.join("refs_sigs");
    let _ = fs::create_dir_all(&refs_root);
    let _ = fs::create_dir_all(&cache_shards);
    let _ = fs::create_dir_all(&cache_sigs);
    let layout_path = cache_dir.join("rust_refs_shard_layout");
    let layout = "fixed-64-v2";
    if fs::read_to_string(&layout_path).unwrap_or_default().trim() != layout {
        remove_json_files(&refs_root);
        remove_json_files(&cache_shards);
        let _ = fs::remove_dir_all(&cache_sigs);
        let _ = fs::create_dir_all(&cache_sigs);
        let _ = fs::write(&layout_path, format!("{}\n", layout));
    }

    let mut grouped: BTreeMap<String, BTreeMap<String, &RefRecord>> = BTreeMap::new();
    for r in refs {
        grouped
            .entry(ref_shard_id(&r.ref_key))
            .or_default()
            .entry(r.ref_key.clone())
            .or_insert(r);
    }

    let mut shard_names: Vec<String> = Vec::new();
    let mut build_sig = String::from("refs-manifest-v3\x1f");

    for (shard, unique) in grouped {
        let mut sig_buf = String::from("refs-shard-v1\x1f");
        for (key, r) in &unique {
            sig_buf.push_str(key);
            sig_buf.push('\x1f');
            sig_buf.push_str(&r.url);
            sig_buf.push('\x1f');
            sig_buf.push_str(&r.title);
            sig_buf.push('\x1f');
            sig_buf.push_str(&r.authors);
            sig_buf.push('\x1f');
            sig_buf.push_str(&r.date);
            sig_buf.push('\x1f');
            sig_buf.push_str(&r.desc);
            sig_buf.push('\x1f');
            sig_buf.push_str(&r.links);
            sig_buf.push('\x1f');
            sig_buf.push_str(&r.bibtex);
            sig_buf.push('\x1e');
        }
        let sig = fnv1a_hash(sig_buf.as_bytes());
        build_sig.push_str(&shard);
        build_sig.push('\x1f');
        build_sig.push_str(&format!("{:016x}", sig));
        build_sig.push('\x1e');
        let safe = shard.replace('/', "_");
        let sig_path = cache_sigs.join(format!("{}.sig", safe));
        let shard_path = refs_root.join(format!("{}.json", shard));
        let cache_shard_path = cache_shards.join(format!("{}.json", shard));
        let sig_matches = use_cache
            && fs::read_to_string(&sig_path)
                .map(|old| old.trim() == format!("{:016x}", sig))
                .unwrap_or(false)
            && shard_path.is_file();

        if !sig_matches {
            let mut out = String::from("{");
            for (i, (key, r)) in unique.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&format!(
                    "\n  \"{}\": {{ \"url\": \"{}\", \"title\": \"{}\", \"authors\": \"{}\", \"date\": \"{}\", \"desc\": \"{}\", \"links\": \"{}\", \"bibtex\": \"{}\" }}",
                    json_escape(key),
                    json_escape(&r.url),
                    json_escape(&r.title),
                    json_escape(&r.authors),
                    json_escape(&r.date),
                    json_escape(&r.desc),
                    json_escape(&r.links),
                    json_escape(&r.bibtex)
                ));
            }
            out.push_str("\n}\n");
            write_if_changed(&shard_path, &out);
            write_if_changed(&cache_shard_path, &out);
            let _ = fs::write(&sig_path, format!("{:016x}\n", sig));
        }

        shard_names.push(shard);
    }

    // Like defs, the manifest stays tiny: clients compute the shard for a key
    // with FNV-1a instead of downloading a full key map.
    let build_hash = fnv1a_hash(build_sig.as_bytes());
    let mut manifest = format!(
        "{{\n  \"version\": 3,\n  \"build\": \"{:016x}\",\n  \"shardCount\": 64,\n  \"hash\": \"fnv1a64\",\n  \"shards\": [",
        build_hash
    );
    for (i, shard) in shard_names.iter().enumerate() {
        if i > 0 {
            manifest.push(',');
        }
        manifest.push_str(&format!("\"{}\"", json_escape(shard)));
    }
    manifest.push_str("]\n}\n");
    write_if_changed(path, &manifest);
    if use_cache {
        write_if_changed(&cache_dir.join("rust_refs_manifest.json"), &manifest);
    }
    println!(
        "wiki:success: Generated sharded refs index -> {}",
        refs_root.display()
    );
}

fn write_sitemap_xml(ctx: &WikiContext) {
    if ctx.cfg.domain.is_empty() {
        return;
    }
    let mut domain = ctx.cfg.domain.trim_end_matches('/').to_string();
    if !domain.starts_with("http://") && !domain.starts_with("https://") {
        domain = format!("https://{}", domain);
    }

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for p in &ctx.pages {
        let path = format!("{}.html", p.replace('.', "/"));
        let loc = if path == "index.html" {
            format!("{}/", domain)
        } else {
            format!("{}/{}", domain, path)
        };
        xml.push_str(&format!(
            "  <url>\n    <loc>{}</loc>\n    <lastmod>{}</lastmod>\n  </url>\n",
            loc, ctx.cfg.build_date_iso
        ));
    }
    xml.push_str("</urlset>\n");
    let out_p = ctx.cfg.build_dir.join("sitemap.xml");
    let _ = fs::write(&out_p, &xml);
    let _ = fs::write(ctx.cfg.cache_dir.join("rust_sitemap.xml"), xml);
    println!("wiki:success: Generated sitemap -> {}", out_p.display());
}

fn resolve_template_path(
    pagename: &str,
    page_meta: &HashMap<String, PageMeta>,
    omni: &model::OmniEnv,
    template_dir: &Path,
) -> Option<PathBuf> {
    let mut p_tmpl = page_meta
        .get(pagename)
        .map(|m| m.template.clone())
        .unwrap_or_default();

    if p_tmpl.is_empty() {
        let cur_dir = pagename.rfind('.').map(|i| &pagename[..i]).unwrap_or(".");
        let idx_slug = if cur_dir == "." {
            "index".to_string()
        } else {
            format!("{}.index", cur_dir)
        };
        if pagename != idx_slug {
            if let Some(m) = page_meta.get(&idx_slug) {
                p_tmpl = m.template.clone();
            }
        }
    }

    if let Some(mapped) = omni.templates.get(&p_tmpl) {
        let pb = PathBuf::from(mapped);
        if pb.is_dir() {
            return Some(pb.join("layout.html"));
        } else if pb.is_file() {
            return Some(pb);
        }
    }

    let cand = if p_tmpl.is_empty() {
        template_dir.to_path_buf()
    } else {
        let with_ext = if p_tmpl.contains('.') {
            p_tmpl
        } else {
            format!("{}.html", p_tmpl)
        };
        let p = PathBuf::from(&with_ext);
        if p.is_absolute() {
            p
        } else {
            template_dir.join(with_ext)
        }
    };

    if cand.is_dir() {
        let l = cand.join("layout.html");
        if l.is_file() {
            return Some(l);
        }
    } else if cand.is_file() {
        return Some(cand);
    }
    eprintln!(
        "wiki:error: Template file missing for page {} at {}",
        pagename,
        cand.display()
    );
    None
}

fn format_search_config_js(
    types: &BTreeSet<String>,
    title_keys: &HashMap<String, String>,
) -> String {
    let mut s = String::from("const SEARCH_CONFIG = [");
    let mut first = true;
    for sk in types {
        if !first {
            s.push(',');
        }
        first = false;
        let mut chars = sk.chars();
        let fallback = match chars.next() {
            None => String::new(),
            Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        };
        let tkey = match sk.as_str() {
            "page" | "tag" => "pagename",
            "table" => "caption",
            other => title_keys.get(other).map(|v| v.as_str()).unwrap_or(other),
        };
        s.push_str(&format!(
            " {{ id: '{}', others: ['{}s'], titleKey: '{}', fallback: '{}' }}",
            sk, sk, tkey, fallback
        ));
    }
    s.push_str(" ];");
    s
}

fn collect_wiki_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_wiki_files(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if ext == "wiki" || ext == "md" {
                out.push(p);
            }
        }
    }
}

fn clear_all_caches(cfg: &Config) {
    let _ = fs::remove_dir_all(cfg.cache_dir.join("defs_shards"));
    let _ = fs::remove_dir_all(cfg.cache_dir.join("defs_sigs"));
    let _ = fs::remove_dir_all(cfg.cache_dir.join("refs_shards"));
    let _ = fs::remove_dir_all(cfg.cache_dir.join("refs_sigs"));
    let _ = fs::remove_dir_all(cfg.cache_dir.join("search_shards"));
    let _ = fs::remove_dir_all(cfg.cache_dir.join("block_html"));
    let _ = fs::remove_dir_all(cfg.cache_dir.join("lists"));
    let Ok(entries) = fs::read_dir(&cfg.cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let remove = matches!(
            name.as_ref(),
            "rust_meta.cache"
                | "rust_static.hash"
                | "rust_assets.hash"
                | "rust_tmpl.hash"
                | "rust_deps.cache"
                | "rust_content.hash"
                | "rust_bundle.hash"
                | "rust_options.hash"
                | "rust_defs.hash"
                | "rust_defs.json"
                | "rust_defs_manifest.json"
                | "rust_defs_shard_layout"
                | "rust_refs_manifest.json"
                | "rust_refs_shard_layout"
                | "rust_index.json"
                | "rust_search_manifest.json"
                | "rust_sitemap.xml"
                | "latex.cache"
        ) || name.ends_with("_rust.idx")
            || name.ends_with("_body.cache")
            || name.ends_with("_html.cache")
            || name.ends_with("_html.sig");
        if remove {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn clear_incremental_caches(cfg: &Config) {
    let Ok(entries) = fs::read_dir(&cfg.cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let remove = matches!(
            name.as_ref(),
            "rust_meta.cache" | "rust_options.hash" | "latex.cache"
        ) || name.ends_with("_body.cache");
        if remove {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn restore_cached_site(cfg: &Config, dep_cache: &deps::DepCache) -> bool {
    let slugs: Vec<String> = dep_cache.pages.keys().cloned().collect();
    let queue = Mutex::new(slugs.into_iter());
    let ok = Mutex::new(true);
    let jobs = cfg.jobs.max(1);
    std::thread::scope(|s| {
        for _ in 0..jobs {
            let queue_ref = &queue;
            let ok_ref = &ok;
            s.spawn(move || loop {
                let next = {
                    let mut queue = queue_ref.lock().unwrap();
                    queue.next()
                };
                let Some(slug) = next else { break };
                let cache_path = cfg.cache_dir.join(format!("{}_html.cache", slug));
                let out_path = cfg
                    .build_dir
                    .join(format!("{}.html", slug.replace('.', "/")));
                if !cfg.minify_html && out_path.is_file() {
                    continue;
                }
                if let Some(parent) = out_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if cfg.minify_html {
                    match fs::read_to_string(&cache_path) {
                        Ok(html) => {
                            let minified = minify::minify_html(&html);
                            write_output_html(&out_path, &minified);
                        }
                        Err(_) => {
                            *ok_ref.lock().unwrap() = false;
                            break;
                        }
                    }
                } else {
                    let tmp = out_path.with_extension("restore.tmp");
                    let _ = fs::remove_file(&tmp);
                    let linked = fs::hard_link(&cache_path, &tmp).is_ok()
                        && fs::rename(&tmp, &out_path).is_ok();
                    if !linked {
                        let _ = fs::remove_file(&tmp);
                        if fs::copy(&cache_path, &out_path).is_err() {
                            *ok_ref.lock().unwrap() = false;
                            break;
                        }
                    }
                }
            });
        }
    });
    if !*ok.lock().unwrap() {
        return false;
    }

    let index_target = cfg.build_dir.join("index.json");
    if !index_target.is_file()
        && fs::copy(cfg.cache_dir.join("rust_search_manifest.json"), &index_target).is_err()
    {
        return false;
    }
    let search_dir = cfg.build_dir.join("search");
    let cache_search = cfg.cache_dir.join("search_shards");
    if cache_search.is_dir() && copy_dir_recursive(&cache_search, &search_dir).is_err() {
        return false;
    }
    let defs_target = cfg.build_dir.join("defs.json");
    if !defs_target.is_file()
        && fs::copy(cfg.cache_dir.join("rust_defs_manifest.json"), &defs_target).is_err()
    {
        return false;
    }
    let defs_dir = cfg.build_dir.join("defs");
    let cache_defs = cfg.cache_dir.join("defs_shards");
    if cache_defs.is_dir() && copy_dir_recursive(&cache_defs, &defs_dir).is_err() {
        return false;
    }
    let refs_target = cfg.build_dir.join("refs.json");
    if !refs_target.is_file()
        && fs::copy(cfg.cache_dir.join("rust_refs_manifest.json"), &refs_target).is_err()
    {
        return false;
    }
    let refs_dir = cfg.build_dir.join("refs");
    let cache_refs = cfg.cache_dir.join("refs_shards");
    if cache_refs.is_dir() && copy_dir_recursive(&cache_refs, &refs_dir).is_err() {
        return false;
    }
    let lists_dir = cfg.build_dir.join("lists");
    let cache_lists = cfg.cache_dir.join("lists");
    if cache_lists.is_dir() {
        if let Ok(entries) = fs::read_dir(&cache_lists) {
            for entry in entries.flatten() {
                let src = entry.path();
                if src.is_dir() && src.join("manifest.json").is_file() {
                    let dst = lists_dir.join(entry.file_name());
                    if copy_listing_dir(&src, &dst).is_err() {
                        return false;
                    }
                }
            }
        }
    }
    if !cfg.domain.is_empty() {
        let target = cfg.build_dir.join("sitemap.xml");
        if !target.is_file()
            && fs::copy(cfg.cache_dir.join("rust_sitemap.xml"), target).is_err()
        {
            return false;
        }
    }
    true
}

fn remove_deleted_page_outputs(
    cfg: &Config,
    cached_entries: &HashMap<String, CachedMetaEntry>,
    found_paths: &HashSet<String>,
) {
    let mut tmp_weights: HashMap<String, String> = HashMap::new();
    for old_path in cached_entries.keys() {
        if found_paths.contains(old_path) {
            continue;
        }
        let path = Path::new(old_path);
        let rel = path.strip_prefix(&cfg.source_dir).unwrap_or(path);
        let (slug, _) = derive_slug_and_dir_weights(rel, &mut tmp_weights);
        let _ = fs::remove_file(
            cfg.build_dir
                .join(format!("{}.html", slug.replace('.', "/"))),
        );
        let _ = fs::remove_file(cfg.cache_dir.join(format!("{}_rust.idx", slug)));
        let _ = fs::remove_file(cfg.cache_dir.join(format!("{}_body.cache", slug)));
        let _ = fs::remove_file(cfg.cache_dir.join(format!("{}_html.cache", slug)));
        let _ = fs::remove_file(cfg.cache_dir.join(format!("{}_html.sig", slug)));
    }
}

fn derive_slug_and_dir_weights(
    rel: &Path,
    dir_weights: &mut HashMap<String, String>,
) -> (String, String) {
    let rel_str = rel.to_string_lossy();
    let dot = rel_str.rfind('.').unwrap_or(rel_str.len());
    let no_ext = &rel_str[..dot];
    let parts: Vec<&str> = no_ext.split('/').collect();

    let mut clean_slug = String::new();
    let mut implicit_weight = String::new();

    for (i, &raw_part) in parts.iter().enumerate() {
        let (part_w, part) = if let Some((w, r)) = split_num_prefix(raw_part) {
            (w.to_string(), r)
        } else if !raw_part.is_empty() && raw_part.bytes().all(|b| b.is_ascii_digit()) {
            (raw_part.to_string(), raw_part)
        } else {
            (String::new(), raw_part)
        };

        if clean_slug.is_empty() {
            clean_slug.push_str(part);
        } else {
            clean_slug.push('.');
            clean_slug.push_str(part);
        }

        if i == parts.len() - 1 {
            implicit_weight = part_w;
        } else if !part_w.is_empty() && !dir_weights.contains_key(&clean_slug) {
            dir_weights.insert(clean_slug.clone(), part_w);
        }
    }
    (clean_slug, implicit_weight)
}

fn file_mtime_size(p: &Path) -> (u64, u64) {
    if let Ok(md) = fs::metadata(p) {
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        (mtime, md.len())
    } else {
        (0, 0)
    }
}

fn compute_tree_fingerprint(paths: &[PathBuf]) -> String {
    let mut acc: Vec<String> = Vec::new();
    fn walk(base: &Path, p: &Path, acc: &mut Vec<String>) {
        if p.is_file() {
            let h = fs::read(p).map(|b| fnv1a_hash(&b)).unwrap_or(0);
            let rel = if base == p {
                p.file_name().map(Path::new).unwrap_or(p)
            } else {
                p.strip_prefix(base).unwrap_or(p)
            };
            acc.push(format!("{:016x}_{}", h, rel.to_string_lossy()));
        } else if p.is_dir() {
            if let Ok(entries) = fs::read_dir(p) {
                for e in entries.flatten() {
                    walk(base, &e.path(), acc);
                }
            }
        }
    }
    for p in paths {
        walk(p, p, &mut acc);
    }
    acc.sort();
    format!("{:016x}", fnv1a_hash(acc.join("\n").as_bytes()))
}

fn compute_config_fingerprint(path: &Path) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return String::new();
    };
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines.sort_unstable();
    format!("{:016x}", fnv1a_hash(lines.join("\n").as_bytes()))
}

fn bundles_signature(bundles: &bundle::Bundles) -> u64 {
    let mut buf = String::new();
    let mut css: Vec<(&String, &String)> = bundles.css.iter().collect();
    css.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in css {
        buf.push_str(k);
        buf.push('\x1f');
        buf.push_str(v);
        buf.push('\x1e');
    }
    let mut js: Vec<(&String, &String)> = bundles.js.iter().collect();
    js.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in js {
        buf.push_str(k);
        buf.push('\x1f');
        buf.push_str(v);
        buf.push('\x1e');
    }
    fnv1a_hash(buf.as_bytes())
}

fn compute_dir_stat_fingerprint(dir: &Path) -> String {
    let mut acc: Vec<String> = Vec::new();
    fn walk(base: &Path, p: &Path, acc: &mut Vec<String>) {
        if p.is_file() {
            let (m, s) = file_mtime_size(p);
            let rel = p.strip_prefix(base).unwrap_or(p);
            acc.push(format!("{}_{}_{}", m, s, rel.to_string_lossy()));
        } else if p.is_dir() {
            if let Ok(entries) = fs::read_dir(p) {
                for e in entries.flatten() {
                    walk(base, &e.path(), acc);
                }
            }
        }
    }
    walk(dir, dir, &mut acc);
    acc.sort();
    format!("{:016x}", fnv1a_hash(acc.join("\n").as_bytes()))
}

fn sync_static_if_needed(cfg: &Config, force: bool) {
    let defaults = bundle::default_static_dir(cfg);
    let out_static = cfg.build_dir.join("_static");
    let hash_file = cfg.cache_dir.join("rust_static.hash");
    let fp = format!(
        "{}:{}",
        compute_dir_stat_fingerprint(&cfg.static_dir),
        compute_dir_stat_fingerprint(&defaults)
    );
    let old_fp = fs::read_to_string(&hash_file).unwrap_or_default();
    if !force && fp == old_fp.trim() && out_static.is_dir() {
        return;
    }
    if defaults.is_dir() {
        let _ = copy_dir_recursive_overlay(&defaults, &out_static);
    }
    if cfg.static_dir.is_dir() {
        let _ = copy_dir_recursive_overlay(&cfg.static_dir, &out_static);
    }
    let _ = fs::write(&hash_file, format!("{}\n", fp));
}

fn sync_assets_if_needed(cfg: &Config, force: bool) {
    let out_assets = cfg.build_dir.join("_assets");
    let out_existed = out_assets.is_dir();
    let _ = fs::create_dir_all(&out_assets);
    if !cfg.assets_dir.is_dir() {
        return;
    }
    let hash_file = cfg.cache_dir.join("rust_assets.hash");
    let fp = compute_dir_stat_fingerprint(&cfg.assets_dir);
    let old_fp = fs::read_to_string(&hash_file).unwrap_or_default();
    if !force && out_existed && fp == old_fp.trim() {
        return;
    }

    let cwebp_bin = find_cwebp_bin(&cfg.wiki_dir);
    let mut images: Vec<PathBuf> = Vec::new();
    collect_convertible_images(&cfg.assets_dir, &mut images);

    if !images.is_empty() {
        if let Some(ref bin) = cwebp_bin {
            let jobs = cfg.jobs.max(1);
            let q = Mutex::new(images.into_iter());
            std::thread::scope(|s| {
                for _ in 0..jobs {
                    let q_ref = &q;
                    s.spawn(move || loop {
                        let next_img = q_ref.lock().unwrap().next();
                        let Some(img) = next_img else { break };
                        let webp = img.with_extension("webp");
                        if !webp.exists() {
                            let _ = Command::new(bin)
                                .args(["-q", "80"])
                                .arg(&img)
                                .arg("-o")
                                .arg(&webp)
                                .output();
                        }
                    });
                }
            });
        }
    }

    let _ = copy_dir_recursive(&cfg.assets_dir, &out_assets);
    let fp_after = compute_dir_stat_fingerprint(&cfg.assets_dir);
    let _ = fs::write(&hash_file, format!("{}\n", fp_after));
}


fn collect_convertible_images(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_convertible_images(&p, out);
        } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
            if matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")
                && !p.with_extension("webp").exists()
            {
                out.push(p);
            }
        }
    }
}

fn find_cwebp_bin(wiki_dir: &Path) -> Option<PathBuf> {
    for cand in [wiki_dir.join("bin/cwep"), wiki_dir.join("bin/cwebp")] {
        if cand.is_file() {
            return Some(cand);
        }
    }
    if Command::new("cwebp").arg("-version").output().is_ok() {
        return Some(PathBuf::from("cwebp"));
    }
    None
}

fn copy_listing_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst.join("chunks"))?;
    let manifest = src.join("manifest.json");
    if manifest.is_file() {
        fs::copy(&manifest, dst.join("manifest.json"))?;
    }
    let src_chunks = src.join("chunks");
    let dst_chunks = dst.join("chunks");
    let Ok(entries) = fs::read_dir(&src_chunks) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        fs::copy(&path, dst_chunks.join(entry.file_name()))?;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            let need_copy = if let (Ok(sm), Ok(dm)) = (fs::metadata(&sp), fs::metadata(&dp)) {
                sm.len() != dm.len() || sm.modified().ok() > dm.modified().ok()
            } else {
                true
            };
            if need_copy {
                fs::copy(&sp, &dp)?;
            }
        }
    }
    Ok(())
}

/// Copies `src` over `dst`, always overwriting existing files. Used for static
/// assets so project files deterministically win over built-in defaults.
fn copy_dir_recursive_overlay(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_dir_recursive_overlay(&sp, &dp)?;
        } else {
            fs::copy(&sp, &dp)?;
        }
    }
    Ok(())
}

struct ScannedPage {
    index: usize,
    clean_slug: String,
    pm: PageMeta,
    refs: Vec<(String, String, String)>,
    content: Option<String>,
}

#[derive(Default)]
struct CachedMetaEntry {
    mtime: u64,
    size: u64,
    hash: u64,
    title: String,
    weight: String,
    template: String,
    tags: String,
    thumb: String,
    related: String,
    author: String,
    partials: String,
    vars: HashMap<String, String>,
    block_types: HashSet<String>,
    block_title_keys: HashMap<String, String>,
    refs: Vec<(String, String, String)>,
}

fn save_meta_cache(path: &Path, ctx: &WikiContext) {
    // Group references by page in one pass. The previous nested scan was
    // O(pages * refs) and dominated full rebuilds on larger wikis.
    let mut refs_by_page: HashMap<&str, Vec<String>> = HashMap::new();
    for (rk, rv) in &ctx.refs {
        let Some((btype, rkey)) = rk.split_once("::") else {
            continue;
        };
        if rkey.contains("::") {
            continue;
        }
        let Some((page, anc)) = rv.split_once(':') else {
            continue;
        };
        if page.starts_with("http://") || page.starts_with("https://") {
            continue;
        }
        refs_by_page
            .entry(page)
            .or_default()
            .push(format!("{}\x1D{}\x1D{}", btype, rkey, anc));
    }

    let mut out = String::new();
    for p in &ctx.pages {
        let Some(pm) = ctx.page_meta.get(p) else {
            continue;
        };
        let p_str = pm.file_path.to_string_lossy();
        let btypes: Vec<&str> = pm.block_types.iter().map(|s| s.as_str()).collect();
        let bkeys: Vec<String> = pm
            .block_title_keys
            .iter()
            .map(|(k, v)| format!("{}={}", k, v))
            .collect();
        let vars_enc: Vec<String> = pm
            .vars
            .iter()
            .map(|(k, v)| {
                format!(
                    "{}\x1D{}",
                    k,
                    v.replace(['\n', '\r', '\x1F', '\x1E', '\x1D'], " ")
                )
            })
            .collect();

        let page_refs = refs_by_page.get(p.as_str());

        out.push_str(&format!(
            "{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\n",
            p_str,
            pm.mtime,
            pm.size,
            pm.hash,
            pm.title,
            pm.weight,
            pm.template,
            pm.tags,
            pm.thumb,
            pm.related,
            pm.author,
            pm.partials,
            btypes.join(","),
            bkeys.join(","),
            vars_enc.join("\x1E"),
            page_refs.map(|v| v.join("\x1E")).unwrap_or_default()
        ));
    }
    let _ = fs::write(path, out);
}

fn load_meta_cache(path: &Path) -> HashMap<String, CachedMetaEntry> {
    let mut map = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\x1F').collect();
        if fields.len() < 16 {
            continue;
        }
        let mut entry = CachedMetaEntry {
            mtime: fields[1].parse().unwrap_or(0),
            size: fields[2].parse().unwrap_or(0),
            hash: fields[3].parse().unwrap_or(0),
            title: fields[4].to_string(),
            weight: fields[5].to_string(),
            template: fields[6].to_string(),
            tags: fields[7].to_string(),
            thumb: fields[8].to_string(),
            related: fields[9].to_string(),
            author: fields[10].to_string(),
            partials: fields[11].to_string(),
            ..Default::default()
        };
        for bt in fields[12].split(',').filter(|s| !s.is_empty()) {
            entry.block_types.insert(bt.to_string());
        }
        for bk in fields[13].split(',').filter(|s| !s.is_empty()) {
            if let Some((k, v)) = bk.split_once('=') {
                entry.block_title_keys.insert(k.to_string(), v.to_string());
            }
        }
        for kv in fields[14].split('\x1E').filter(|s| !s.is_empty()) {
            if let Some((k, v)) = kv.split_once('\x1D') {
                entry.vars.insert(k.to_string(), v.to_string());
            }
        }
        for rf in fields[15].split('\x1E').filter(|s| !s.is_empty()) {
            let mut sp = rf.splitn(3, '\x1D');
            if let (Some(bt), Some(rk), Some(anc)) = (sp.next(), sp.next(), sp.next()) {
                entry
                    .refs
                    .push((bt.to_string(), rk.to_string(), anc.to_string()));
            }
        }
        map.insert(fields[0].to_string(), entry);
    }
    map
}

fn write_page_idx_cache(cache_dir: &Path, out: &PageRenderOutput) {
    let p = cache_dir.join(format!("{}_rust.idx", out.slug));
    let mut buf = String::new();
    for (k, tk) in &out.title_keys {
        buf.push_str(&format!("TK\x1F{}\x1F{}\n", k, tk));
    }
    for (k, chunk) in &out.search_entries {
        let escaped = chunk.replace('\n', "\x01");
        buf.push_str(&format!("IDX\x1F{}\x1F{}\n", k, escaped));
    }
    for def in &out.defs {
        let related = def.related.replace('\n', "\x01");
        buf.push_str(&format!(
            "DEF\x1F{}\x1F{}\x1F{}\n",
            def.ref_key, def.url, related
        ));
    }
    for r in &out.refs {
        let title = r.title.replace('\n', "\x01");
        let authors = r.authors.replace('\n', "\x01");
        let desc = r.desc.replace('\n', "\x01");
        let links = r.links.replace('\n', "\x01");
        let bibtex = r.bibtex.replace('\n', "\x01");
        buf.push_str(&format!(
            "REF\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\x1F{}\n",
            r.ref_key, r.url, title, authors, r.date, desc, links, bibtex
        ));
    }
    let _ = fs::write(p, buf);
}

fn read_page_idx_cache(
    cache_dir: &Path,
    slug: &str,
) -> Option<(
    BTreeMap<String, String>,
    HashMap<String, String>,
    Vec<DefRecord>,
    Vec<RefRecord>,
)> {
    let p = cache_dir.join(format!("{}_rust.idx", slug));
    let text = fs::read_to_string(p).ok()?;
    let mut entries = BTreeMap::new();
    let mut tkeys = HashMap::new();
    let mut defs = Vec::new();
    let mut refs = Vec::new();
    for line in text.lines() {
        if line.starts_with("REF\x1F") {
            let mut sp = line.splitn(9, '\x1F');
            let _ = sp.next();
            let Some(ref_key) = sp.next() else { continue };
            let Some(url) = sp.next() else { continue };
            let Some(title) = sp.next() else { continue };
            let Some(authors) = sp.next() else { continue };
            let Some(date) = sp.next() else { continue };
            let Some(desc) = sp.next() else { continue };
            let Some(links) = sp.next() else { continue };
            let Some(bibtex) = sp.next() else { continue };
            refs.push(RefRecord {
                ref_key: ref_key.to_string(),
                url: url.to_string(),
                title: title.replace('\x01', "\n"),
                authors: authors.replace('\x01', "\n"),
                date: date.to_string(),
                desc: desc.replace('\x01', "\n"),
                links: links.replace('\x01', "\n"),
                bibtex: bibtex.replace('\x01', "\n"),
            });
            continue;
        }
        let mut sp = line.splitn(4, '\x1F');
        match (sp.next(), sp.next(), sp.next(), sp.next()) {
            (Some("TK"), Some(k), Some(tk), _) => {
                tkeys.insert(k.to_string(), tk.to_string());
            }
            (Some("IDX"), Some(k), Some(c), _) => {
                entries.insert(k.to_string(), c.replace('\x01', "\n"));
            }
            (Some("DEF"), Some(ref_key), Some(url), Some(related)) => {
                defs.push(DefRecord {
                    ref_key: ref_key.to_string(),
                    url: url.to_string(),
                    related: related.replace('\x01', "\n"),
                });
            }
            _ => {}
        }
    }
    Some((entries, tkeys, defs, refs))
}

fn html_cache_has_sig(path: &Path, expected_sig: u64) -> bool {
    let sig_path = path.with_extension("sig");
    let Ok(text) = fs::read_to_string(sig_path) else {
        return false;
    };
    u64::from_str_radix(text.trim(), 16).ok() == Some(expected_sig)
}

fn read_html_cache(path: &Path, expected_sig: u64) -> Option<String> {
    if !html_cache_has_sig(path, expected_sig) {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn write_html_cache(path: &Path, sig: u64, html: &str) {
    let sig_path = path.with_extension("sig");
    let _ = fs::write(sig_path, format!("{:016x}\n", sig));
    let tmp = path.with_extension("tmp");
    if fs::write(&tmp, html).is_ok() && fs::rename(&tmp, path).is_ok() {
        return;
    }
    let _ = fs::remove_file(&tmp);
    let _ = fs::write(path, html);
}

fn write_cached_html(path: &Path, unminified: &str, cfg: &Config) {
    if cfg.minify_html {
        let minified = minify::minify_html(unminified);
        write_output_html(path, &minified);
    } else {
        write_output_html(path, unminified);
    }
}

fn write_output_html(path: &Path, html: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("tmp");
    if fs::write(&tmp, html).is_ok() && fs::rename(&tmp, path).is_ok() {
        return;
    }
    let _ = fs::remove_file(&tmp);
    let _ = fs::write(path, html);
}

fn read_body_cache(path: &Path, expected_sig: u64) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let (header, body) = text.split_once('\n')?;
    let sig = header.strip_prefix("SIG\t")?;
    if u64::from_str_radix(sig.trim(), 16).ok()? == expected_sig {
        Some(body.to_string())
    } else {
        None
    }
}

fn write_body_cache(path: &Path, sig: u64, body: &str) {
    let mut out = String::with_capacity(body.len() + 32);
    out.push_str(&format!("SIG\t{:016x}\n", sig));
    out.push_str(body);
    let _ = fs::write(path, out);
}

fn load_latex_cache(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('\t') {
            map.insert(k.to_string(), v.replace('\x01', "\n"));
        }
    }
    map
}

fn save_latex_cache(path: &Path, map: &HashMap<String, String>) {
    if map.is_empty() {
        return;
    }
    let mut out = String::new();
    for (k, v) in map {
        out.push_str(k);
        out.push('\t');
        out.push_str(&v.replace('\n', "\x01"));
        out.push('\n');
    }
    let _ = fs::write(path, out);
}

fn find_arg_val(flag: &str) -> Option<String> {
    let args: Vec<String> = env::args().collect();
    for i in 1..args.len() {
        if args[i] == flag && i + 1 < args.len() {
            return Some(args[i + 1].clone());
        }
    }
    None
}

fn parse_cli() -> Config {
    let args: Vec<String> = env::args().collect();
    let mut wiki_name = String::new();
    let mut wiki_dir = PathBuf::from(".");
    let mut source_dir = PathBuf::from("content");
    let mut build_dir = PathBuf::from("dist");
    let mut template_dir = PathBuf::from("templates");
    let mut static_dir = PathBuf::from("static");
    let mut assets_dir = PathBuf::from("assets");
    let mut cache_dir = PathBuf::new();
    let mut domain = String::new();
    let mut target_page = String::new();
    let mut jobs = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let mut force_rebuild = false;
    let mut clean_output = false;
    let mut fresh_cache = false;
    let mut hard_cache = false;
    let mut force_restore = false;
    let mut minify_html = true;
    let mut export_target = String::new();
    let mut export_format = String::new();
    let mut export_out = String::new();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--wiki" if i + 1 < args.len() => {
                wiki_name = args[i + 1].clone();
                i += 2;
            }
            "--wiki-dir" if i + 1 < args.len() => {
                wiki_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--source" if i + 1 < args.len() => {
                source_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--dist" if i + 1 < args.len() => {
                build_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--templates" if i + 1 < args.len() => {
                template_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--static" if i + 1 < args.len() => {
                static_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--assets" if i + 1 < args.len() => {
                assets_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--cache" if i + 1 < args.len() => {
                cache_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--domain" if i + 1 < args.len() => {
                domain = args[i + 1].clone();
                i += 2;
            }
            "--page" if i + 1 < args.len() => {
                target_page = args[i + 1].clone();
                i += 2;
            }
            "--jobs" if i + 1 < args.len() => {
                jobs = args[i + 1].parse().unwrap_or(4).max(1);
                i += 2;
            }
            "--rebuild" => {
                force_rebuild = true;
                i += 1;
            }
            "--clean" => {
                clean_output = true;
                i += 1;
            }
            "--full" | "--fresh" | "--no-cache" => {
                force_rebuild = true;
                clean_output = true;
                fresh_cache = true;
                i += 1;
            }
            "--cold" => {
                force_rebuild = true;
                clean_output = true;
                hard_cache = true;
                force_restore = true;
                i += 1;
            }
            "--hard" => {
                force_rebuild = true;
                hard_cache = true;
                force_restore = true;
                i += 1;
            }
            "--minify" => {
                minify_html = true;
                i += 1;
            }
            "--no-minify" => {
                minify_html = false;
                i += 1;
            }
            "--config" if i + 1 < args.len() => {
                i += 2;
            }
            "--export" if i + 1 < args.len() => {
                export_target = args[i + 1].clone();
                i += 2;
            }
            "--format" if i + 1 < args.len() => {
                export_format = args[i + 1].clone();
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                export_out = args[i + 1].clone();
                i += 2;
            }
            _ => i += 1,
        }
    }

    if cache_dir.as_os_str().is_empty() {
        cache_dir = build_dir.join(".cache");
    }

    let (build_year, build_now, build_date_iso) = current_datetime_strings();
    let wiki_env = env::var("ENV").unwrap_or_default();

    Config {
        wiki_name,
        wiki_env,
        wiki_dir,
        source_dir,
        build_dir,
        template_dir,
        static_dir,
        assets_dir,
        cache_dir,
        domain,
        target_page,
        jobs,
        force_rebuild,
        clean_output,
        fresh_cache,
        hard_cache,
        force_restore,
        minify_html,
        build_year,
        build_now,
        build_date_iso,
        export_target,
        export_format,
        export_out,
    }
}

fn current_datetime_strings() -> (String, String, String) {
    if let Ok(out) = Command::new("date")
        .arg("+%Y|%Y/%m/%d at %H:%M|%Y-%m-%d")
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout);
            let parts: Vec<&str> = s.trim().split('|').collect();
            if parts.len() == 3 {
                return (
                    parts[0].to_string(),
                    parts[1].to_string(),
                    parts[2].to_string(),
                );
            }
        }
    }
    (
        "2026".to_string(),
        "2026/01/01 at 00:00".to_string(),
        "2026-01-01".to_string(),
    )
}
