use crate::model::{fnv1a_hash, load_omni_env, OmniEnv};
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// A registered publishing target.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub kind: String,
    pub vars: Vec<(String, String)>,
}

impl Target {
    pub fn get(&self, key: &str) -> &str {
        self.vars
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    fn prefix(&self) -> String {
        self.get("prefix").trim_matches('/').to_string()
    }

    /// Human-readable remote location, e.g. `s3://bucket/prefix` or `local:/path`.
    pub fn destination(&self) -> String {
        match self.kind.as_str() {
            "s3" => {
                let bucket = self.get("bucket");
                if self.prefix().is_empty() {
                    format!("s3://{}", bucket)
                } else {
                    format!("s3://{}/{}", bucket, self.prefix())
                }
            }
            "local" => format!(
                "local:{}/{}",
                self.get("path").trim_end_matches('/'),
                self.prefix()
            ),
            "rsync" => format!("rsync:{}", self.get("path")),
            "ftp" | "ftps" => format!(
                "{}://{}{}/{}",
                self.kind,
                self.get("host"),
                if self.get("port").is_empty() {
                    String::new()
                } else {
                    format!(":{}", self.get("port"))
                },
                self.get("path").trim_matches('/')
            ),
            other => format!("{}:{}", other, self.get("path")),
        }
    }

    /// Canonical `type:<kind>,<key>:<value>,...` registration string.
    pub fn serialize(&self) -> String {
        let mut parts = vec![format!("type:{}", self.kind)];
        for (k, v) in &self.vars {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(",")
    }

    /// Parse the comma-separated value stored in `WIKI_TARGETS`.
    pub fn parse(name: &str, record: &str) -> Target {
        let mut target = Target {
            name: name.to_string(),
            kind: "s3".to_string(),
            vars: Vec::new(),
        };
        for part in record.split(',') {
            let part = part.trim();
            let Some((k, v)) = part.split_once(':') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            if k.is_empty() {
                continue;
            }
            if k == "type" || k == "kind" {
                if !v.is_empty() {
                    target.kind = v.to_string();
                }
            } else {
                target.vars.push((k.to_string(), v.to_string()));
            }
        }
        target
    }
}

fn find_arg_val(flag: &str) -> Option<String> {
    let args: Vec<String> = env::args().collect();
    for i in 1..args.len() {
        if args[i] == flag && i + 1 < args.len() {
            return Some(args[i + 1].clone());
        }
        if let Some(rest) = args[i].strip_prefix(&format!("{}=", flag)) {
            return Some(rest.to_string());
        }
    }
    None
}

fn omni_env() -> OmniEnv {
    match find_arg_val("--config") {
        Some(cfg) => load_omni_env(Path::new(&cfg)),
        None => OmniEnv::default(),
    }
}

fn fail(msg: &str) -> ! {
    eprintln!("{}", msg);
    std::process::exit(1);
}

/// Target kinds and the option that carries their destination.
fn default_kind() -> &'static str {
    "s3"
}

fn kind_requires(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        "s3" => Some(("bucket", "-b/--bucket")),
        "local" | "rsync" => Some(("path", "-B/--path")),
        "ftp" | "ftps" => Some(("host", "--host")),
        _ => None,
    }
}

fn supported_kind(kind: &str) -> bool {
    matches!(kind, "s3" | "local" | "rsync" | "ftp" | "ftps")
}

// ---------------------------------------------------------------------------
// Argument parsing
// ---------------------------------------------------------------------------

fn positionals(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            out.extend(args[i + 1..].iter().cloned());
            break;
        }
        if arg.starts_with('-') && arg.len() > 1 {
            if !arg.contains('=') {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        out.push(arg.clone());
        i += 1;
    }
    out
}

/// Collect `key=value` pairs from `--flag value`, `--flag=value`, and the
/// per-kind short options. Unknown flags are ignored.
fn target_options(args: &[String], kind: &str) -> Vec<(String, String)> {
    // (flag, short, canonical key)
    let mut flags: Vec<(&str, &str, &str)> = vec![
        ("--type", "-t", "type"),
        ("--bucket", "-b", "bucket"),
        ("--prefix", "-p", "prefix"),
        ("--region", "-r", "region"),
        ("--endpoint", "-e", "endpoint"),
        ("--acl", "-a", "acl"),
        ("--path", "-B", "path"),
        ("--base", "", "path"),
        ("--host", "", "host"),
        ("--port", "", "port"),
        ("--key", "", "key"),
        ("--url", "", "public_url"),
        ("--public-url", "", "public_url"),
        ("--cache-control", "", "cache_control"),
        ("--keep", "-K", "keep"),
        ("--exclude", "-E", "exclude"),
    ];
    if kind == "s3" {
        flags.push(("--secret-env", "", "secret_env"));
        flags.push(("--access-env", "", "access_env"));
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let mut matched = None;
        for (long, short, key) in &flags {
            if arg == long || (!short.is_empty() && arg == short) {
                matched = Some((*key, None));
                break;
            }
            let long_eq = format!("{}=", long);
            if let Some(v) = arg.strip_prefix(&long_eq) {
                matched = Some((*key, Some(v.to_string())));
                break;
            }
        }
        match matched {
            Some((key, Some(v))) => {
                out.push((key.to_string(), v));
                i += 1;
            }
            Some((key, None)) => {
                if i + 1 < args.len() {
                    out.push((key.to_string(), args[i + 1].clone()));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            None => i += 1,
        }
    }
    out
}

// ---------------------------------------------------------------------------
// target ls | new | set | rm
// ---------------------------------------------------------------------------

fn split_key(key: &str) -> (&str, &str) {
    match key.split_once("::") {
        Some((w, n)) => (w, n),
        None => ("", key),
    }
}

fn cmd_target(args: &[String]) -> bool {
    let sub = args.get(0).map(|s| s.as_str()).unwrap_or("ls");
    let rest: &[String] = if args.len() > 1 { &args[1..] } else { &[] };
    let omni = omni_env();
    let filter_wiki = find_arg_val("--wiki").unwrap_or_default();

    match sub {
        "ls" | "list" => {
            let mut rows: Vec<(&String, Target)> = omni
                .targets
                .iter()
                .filter(|(k, _)| {
                    filter_wiki.is_empty() || split_key(k).0 == filter_wiki
                })
                .map(|(k, v)| {
                    let (w, name) = split_key(k);
                    let _ = w;
                    (k, Target::parse(name, v))
                })
                .collect();
            rows.sort_by(|a, b| a.0.cmp(b.0));
            if rows.is_empty() {
                eprintln!("wiki: No publishing targets registered.");
                return true;
            }
            println!("{:<28} {:<6} {}", "NAME", "TYPE", "DESTINATION");
            for (k, t) in rows {
                println!("{:<28} {:<6} {}", k, t.kind, t.destination());
            }
            true
        }
        "new" | "set" | "add" => {
            let pos = positionals(rest);
            let Some(name) = pos.first().cloned() else {
                fail("wiki:error: missing target name.");
            };
            let environment_default = find_arg_val("--env")
                .or_else(|| env::var("ENV").ok().filter(|v| !v.is_empty()))
                .unwrap_or_default();
            let wiki = find_arg_val("--wiki")
                .filter(|w| !w.is_empty())
                .or_else(|| env::var("WIKI_NAME").ok().filter(|w| !w.is_empty()))
                .or_else(|| {
                    omni.targets
                        .iter()
                        .find(|(_, v)| matches!(v.as_str(), "inline" | "*"))
                        .and_then(|(k, _)| Some(split_key(k).0.to_string()))
                        .filter(|w| !w.is_empty())
                })
                .unwrap_or_else(|| filter_wiki.clone());
            let _ = environment_default;
            let key = if wiki.is_empty() {
                name.clone()
            } else {
                format!("{}::{}", wiki, name)
            };

            let existing_record = omni.targets.get(&key).cloned();
            if sub != "set" && existing_record.is_some() {
                fail(&format!(
                    "wiki:error: target '{}' is already registered{} (use 'set' to update it).",
                    name,
                    if wiki.is_empty() {
                        String::new()
                    } else {
                        format!(" for wiki '{}'", wiki)
                    }
                ));
            }

            let mut target = match existing_record.as_deref() {
                Some(rec) => Target::parse(&name, rec),
                None => Target {
                    name: name.clone(),
                    kind: default_kind().to_string(),
                    vars: Vec::new(),
                },
            };

            let opts = target_options(rest, &target.kind);
            for (key_name, value) in opts {
                if key_name == "type" {
                    if value.trim().is_empty() {
                        target.kind = default_kind().to_string();
                    } else {
                        target.kind = value.trim().to_string();
                    }
                    continue;
                }
                let v = value.trim().to_string();
                // Target records are comma-separated, so exclude globs are
                // stored with `|` between patterns.
                let v = if key_name == "exclude" {
                    v.split(',').map(|p| p.trim()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("|")
                } else {
                    v
                };
                if let Some(slot) = target.vars.iter_mut().find(|(k, _)| *k == key_name) {
                    if v.is_empty() {
                        target.vars.retain(|(k, _)| *k != key_name);
                    } else {
                        slot.1 = v;
                    }
                } else if !v.is_empty() {
                    target.vars.push((key_name, v));
                }
            }
            target.vars.sort_by(|a, b| a.0.cmp(&b.0));

            if !supported_kind(&target.kind) {
                fail(&format!(
                    "wiki:error: unknown target type '{}' (supported: local, rsync, s3, ftp, ftps).",
                    target.kind
                ));
            }
            if let Some((field, flag)) = kind_requires(&target.kind) {
                if target.get(field).is_empty() {
                    fail(&format!(
                        "wiki:error: {} targets require {}.",
                        target.kind, flag
                    ));
                }
            }
            if target.kind == "s3" && target.get("endpoint").is_empty() {
                // Default to the regional AWS endpoint; `region` defaults to us-east-1.
                target.vars.push((
                    "endpoint".to_string(),
                    "https://s3.amazonaws.com".to_string(),
                ));
                target.vars.sort_by(|a, b| a.0.cmp(&b.0));
            }

            let record = target.serialize();
            let escaped = record.replace('\\', "\\\\").replace('"', "\\\"");
            let key_escaped = key.replace('\\', "\\\\").replace('"', "\\\"");
            println!("WIKI_TARGETS[\"{}\"]=\"{}\"", key_escaped, escaped);
            eprintln!(
                "wiki:success: Registered {} target '{}' ({}).",
                target.kind,
                name,
                target.destination()
            );
            true
        }
        "rm" | "remove" | "del" | "delete" => {
            let pos = positionals(rest);
            let Some(name) = pos.first().cloned() else {
                fail("wiki:error: missing target name.");
            };
            let wiki = find_arg_val("--wiki").unwrap_or_default();
            let key = if wiki.is_empty() {
                name.clone()
            } else {
                format!("{}::{}", wiki, name)
            };
            let found = omni.targets.keys().any(|k| *k == key || split_key(k).1 == name);
            if !found {
                fail(&format!(
                    "wiki:error: target '{}' is not registered.",
                    key
                ));
            }
            let key = if omni.targets.contains_key(&key) {
                key
            } else {
                omni.targets
                    .keys()
                    .find(|k| split_key(k).1 == name)
                    .cloned()
                    .unwrap_or(key)
            };
            println!(
                "WIKI_TARGETS[\"{}\"]=\"\"",
                key.replace('\\', "\\\\").replace('"', "\\\"")
            );
            eprintln!("wiki:success: Removed target '{}'.", key);
            true
        }
        other => {
            fail(&format!(
                "wiki:error: unknown target command '{}' (try new, set, ls, rm).",
                other
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// deploy
// ---------------------------------------------------------------------------

/// Returns (wiki, target, dist) from deploy arguments.
pub fn parse_deploy_args(args: &[String]) -> (String, String, String) {
    let mut target = String::new();
    let mut dist = String::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let next = args.get(i + 1).cloned();
        if arg == "-t" || arg == "--target" {
            target = next.unwrap_or_default();
            i += 2;
        } else if let Some(v) = arg.strip_prefix("--target=") {
            target = v.to_string();
            i += 1;
        } else if arg == "-o" || arg == "--out" || arg == "-d" || arg == "--dist" {
            dist = next.unwrap_or_default();
            i += 2;
        } else if let Some(v) = arg
            .strip_prefix("--out=")
            .or_else(|| arg.strip_prefix("--dist="))
        {
            dist = v.to_string();
            i += 1;
        } else {
            i += 1;
        }
    }
    (find_arg_val("--wiki").unwrap_or_default(), target, dist)
}

fn deploy(wiki: &str, target_name: &str, dist_override: &str) -> ! {
    if wiki.is_empty() {
        fail("wiki:error: missing wiki name.");
    }
    if target_name.is_empty() {
        fail("wiki:error: missing target (-t/--target <target>).");
    }
    let omni = omni_env();
    let key = format!("{}::{}", wiki, target_name);
    let mut target = omni
        .targets
        .get(&key)
        .or_else(|| omni.targets.get(target_name))
        .map(|rec| Target::parse(target_name, rec));
    if target.is_none() {
        if let Some(inline) = omni.inline_targets.get(target_name) {
            let mut t = Target::parse(target_name, inline);
            if t.kind.is_empty() {
                t.kind = default_kind().to_string();
            }
            target = Some(t);
        }
    }
    let Some(target) = target else {
        fail(&format!(
            "wiki:error: target '{}' is not registered for wiki '{}'. Register it with 'wiki target new {} -w {} ...'.",
            target_name, wiki, target_name, wiki
        ));
    };

    let dist = if dist_override.trim().is_empty() {
        find_arg_val("--dist").unwrap_or_else(|| "dist".to_string())
    } else {
        dist_override.to_string()
    };
    let dist_dir = PathBuf::from(&dist);
    if !dist_dir.is_dir() {
        fail(&format!(
            "wiki:error: output directory '{}' not found (run 'wiki build {}' first).",
            dist, wiki
        ));
    }

    let jobs = transfer_jobs();
    let ok = match target.kind.as_str() {
        "local" => deploy_local(&dist_dir, &target, jobs),
        "rsync" => deploy_rsync(&dist_dir, &target),
        "s3" => deploy_s3(&dist_dir, &target, jobs),
        "ftp" | "ftps" => deploy_ftp(&dist_dir, &target, jobs),
        other => fail(&format!(
            "wiki:error: unknown target type '{}' (supported: local, rsync, s3, ftp, ftps).",
            other
        )),
    };
    std::process::exit(if ok { 0 } else { 1 });
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn walk_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut items: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    items.sort();
    for p in items {
        if p.is_dir() {
            walk_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    loop {
        if ti < t.len() && pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            if st >= t.len() {
                return false;
            }
            // Backtrack: let the starred run absorb one more character.
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, ti));
        } else {
            return false;
        }
        if ti >= t.len() {
            while pi < p.len() && p[pi] == '*' {
                pi += 1;
            }
            return pi == p.len();
        }
    }
}

fn csv(value: &str) -> Vec<String> {
    value
        .split([',', '|'])
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

fn excluded(rel: &str, target: &Target) -> bool {
    if rel.split('/').any(|part| part == ".cache") {
        return true;
    }
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let parts: Vec<&str> = rel.split('/').collect();
    csv(target.get("exclude")).iter().any(|pat| {
        let pat = pat.trim_matches('/');
        if pat.is_empty() {
            return false;
        }
        if glob_match(pat, rel) || glob_match(pat, name) {
            return true;
        }
        // Treat a plain path as a directory/file prefix (e.g. `_static/js`
        // excludes every file under that directory).
        if !pat.contains(['*', '?']) {
            if rel == pat || rel.starts_with(&format!("{}/", pat)) {
                return true;
            }
            for (i, part) in parts.iter().enumerate() {
                if *part == pat {
                    let _ = i;
                    return true;
                }
            }
            if name == pat {
                return true;
            }
        }
        false
    })
}

fn collect_files(dist: &Path, target: &Target) -> Vec<(String, PathBuf)> {
    let mut files = Vec::new();
    walk_files(dist, &mut files);
    files
        .into_iter()
        .filter_map(|p| {
            let rel = p
                .strip_prefix(dist)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            if excluded(&rel, target) {
                None
            } else {
                Some((rel, p))
            }
        })
        .collect()
}

/// Number of files transferred concurrently. `WIKI_DEPLOY_JOBS` wins, then a
/// `-j/--jobs` argument, and finally the CPU count (matching the builder's
/// default).
fn transfer_jobs() -> usize {
    env::var("WIKI_DEPLOY_JOBS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .or_else(|| find_arg_val("--jobs").and_then(|v| v.trim().parse().ok()))
        .or_else(|| find_arg_val("-j").and_then(|v| v.trim().parse().ok()))
        .filter(|n| *n > 0)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
        })
}

/// Runs `f` over `items` on `jobs` scoped worker threads, returning every
/// result (in completion order). Workers pull from a shared iterator so a slow
/// transfer does not hold up the rest of the queue.
fn parallel_map<T, R, F>(items: &[T], jobs: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    if items.is_empty() {
        return Vec::new();
    }
    let jobs = jobs.max(1).min(items.len());
    let queue = Mutex::new(items.iter());
    let results = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            let queue = &queue;
            let results = &results;
            let f = &f;
            s.spawn(move || loop {
                let next = {
                    let mut q = queue.lock().unwrap();
                    q.next()
                };
                let Some(item) = next else { break };
                let value = f(item);
                results.lock().unwrap().push(value);
            });
        }
    });
    results.into_inner().unwrap()
}

fn content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "application/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn file_sum(path: &Path) -> String {
    let bytes = fs::read(path).unwrap_or_default();
    format!("{:016x}_{}", fnv1a_hash(&bytes), bytes.len())
}

fn write_atomic(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = path.with_extension(format!("{}.tmp", nanos));
    if fs::write(&tmp, content).is_ok() && fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

struct Manifest {
    path: PathBuf,
    entries: BTreeMap<String, String>,
}

impl Manifest {
    fn load(target: &Target) -> Manifest {
        let cache = PathBuf::from(
            env::var("WIKI_CACHE_DIR").unwrap_or_else(|_| ".cache".to_string()),
        );
        let id = sanitize(target.name.as_str());
        let path = cache
            .join("deploy")
            .join(format!("{}_{:016x}.manifest", id, fnv1a_hash(target.serialize().as_bytes())));
        let mut entries = BTreeMap::new();
        if let Ok(text) = fs::read_to_string(&path) {
            for line in text.lines() {
                let mut parts = line.splitn(2, ' ');
                let (Some(sum), Some(key)) = (parts.next(), parts.next()) else {
                    continue;
                };
                entries.insert(key.trim().to_string(), sum.trim().to_string());
            }
        }
        Manifest { path, entries }
    }

    fn unchanged(&self, rel: &str, sum: &str) -> bool {
        self.entries.get(rel).map(|v| v == sum).unwrap_or(false)
    }

    fn record(&mut self, rel: &str, sum: &str) {
        self.entries.insert(rel.to_string(), sum.to_string());
    }

    fn forget(&mut self, rel: &str) {
        self.entries.remove(rel);
    }

    fn stale(&self, current: &HashSet<String>) -> Vec<String> {
        self.entries
            .keys()
            .filter(|k| !current.contains(*k))
            .cloned()
            .collect()
    }

    fn save(&self) {
        let mut out = String::new();
        for (k, v) in &self.entries {
            out.push_str(&format!("{} {}\n", v, k));
        }
        write_atomic(&self.path, &out);
    }
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn has_command(cmd: &str) -> bool {
    env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .any(|dir| Path::new(dir).join(cmd).is_file())
}

fn curl_common() -> Command {
    let mut cmd = Command::new("curl");
    cmd.arg("-sS")
        .arg("--fail-with-body")
        .arg("-o")
        .arg("/dev/null")
        .arg("-w")
        .arg("%{http_code}");
    cmd.stdin(Stdio::null());
    cmd
}

fn run_curl(mut cmd: Command) -> Result<bool, String> {
    let output = cmd
        .output()
        .map_err(|e| format!("could not run curl: {}", e))?;
    let code: u16 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    Ok(matches!(code, 200 | 201 | 204))
}

const URL_SAFE: &[u8] = b"-_.~";

fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || URL_SAFE.contains(&b) || (keep_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// local
// ---------------------------------------------------------------------------

fn deploy_local(dist: &Path, target: &Target, jobs: usize) -> bool {
    let dest_root = PathBuf::from(target.get("path")).join(target.prefix());
    if let Err(err) = fs::create_dir_all(&dest_root) {
        eprintln!(
            "wiki:error: could not create '{}': {}",
            dest_root.display(),
            err
        );
        return false;
    }
    let mut manifest = Manifest::load(target);
    let files = collect_files(dist, target);
    let mut current = HashSet::new();
    let mut uploaded = 0;
    let mut skipped = 0;
    let mut failed = 0;

    // Decide what needs copying first, then copy the pending files in
    // parallel instead of one blocking fs::copy at a time.
    let mut pending: Vec<(String, PathBuf, String)> = Vec::new();
    for (rel, src) in &files {
        current.insert(rel.clone());
        let sum = file_sum(src);
        let dest = dest_root.join(rel);
        if manifest.unchanged(rel, &sum) && dest.is_file() {
            skipped += 1;
            continue;
        }
        pending.push((rel.clone(), src.clone(), sum));
    }

    let outcomes = parallel_map(&pending, jobs, |(rel, src, sum)| {
        let dest = dest_root.join(rel);
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match fs::copy(src, &dest) {
            Ok(_) => {
                println!("sending {}", rel);
                (rel.clone(), sum.clone(), true)
            }
            Err(err) => {
                eprintln!("wiki:error: failed to copy {}: {}", rel, err);
                (rel.clone(), sum.clone(), false)
            }
        }
    });
    for (rel, sum, ok) in outcomes {
        if ok {
            manifest.record(&rel, &sum);
            uploaded += 1;
        } else {
            failed += 1;
        }
    }

    let mut removed = 0;
    let stale = manifest.stale(&current);
    let outcomes = parallel_map(&stale, jobs, |rel| {
        println!("deleting {} from remote", rel);
        let path = dest_root.join(rel);
        let ok = if path.is_file() {
            match fs::remove_file(&path) {
                Ok(()) => true,
                Err(err) => {
                    eprintln!("wiki:error: failed to delete {}: {}", rel, err);
                    false
                }
            }
        } else {
            true
        };
        (rel.clone(), ok)
    });
    for (rel, ok) in outcomes {
        if ok {
            manifest.forget(&rel);
            removed += 1;
        } else {
            failed += 1;
        }
    }
    manifest.save();
    eprintln!(
        "wiki:success: Deployed to {}: {} uploaded, {} unchanged, {} removed, {} failed.",
        dest_root.display(),
        uploaded,
        skipped,
        removed,
        failed
    );
    failed == 0
}

// ---------------------------------------------------------------------------
// rsync
// ---------------------------------------------------------------------------

fn ssh_option(target: &Target) -> Option<String> {
    let mut parts = Vec::new();
    if !target.get("port").is_empty() {
        parts.push(format!("-p {}", target.get("port")));
    }
    if !target.get("key").is_empty() {
        parts.push(format!("-i {}", target.get("key")));
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!("ssh {}", parts.join(" ")))
    }
}

fn deploy_rsync(dist: &Path, target: &Target) -> bool {
    if !has_command("rsync") {
        eprintln!("wiki:error: rsync targets need the 'rsync' command.");
        return false;
    }
    let dest = target.get("path").to_string();
    let remote = if target.prefix().is_empty() {
        dest.clone()
    } else {
        format!("{}/{}", dest.trim_end_matches('/'), target.prefix())
    };
    let mut cmd = Command::new("rsync");
    cmd.args(["-rlt", "--checksum", "--delete", "--exclude", ".cache"]);
    for pat in csv(target.get("exclude")) {
        cmd.arg("--exclude").arg(pat);
    }
    cmd.arg(format!("{}/", dist.display()));
    cmd.arg(format!("{}/", remote.trim_end_matches('/')));
    if let Some(rsh) = ssh_option(target) {
        cmd.env("RSYNC_RSH", rsh);
    }
    println!("rsync {} -> {}", dist.display(), remote);
    match cmd.status() {
        Ok(s) if s.success() => {
            eprintln!("wiki:success: Deployed to rsync:{}", remote);
            true
        }
        Ok(s) => {
            eprintln!(
                "wiki:error: rsync exited with status {}.",
                s.code().unwrap_or(-1)
            );
            false
        }
        Err(err) => {
            eprintln!("wiki:error: could not run rsync: {}", err);
            false
        }
    }
}

// ---------------------------------------------------------------------------
// s3 (curl + AWS SigV4)
// ---------------------------------------------------------------------------

fn s3_endpoint(target: &Target) -> String {
    let raw = target.get("endpoint");
    let region = if target.get("region").is_empty() {
        "us-east-1"
    } else {
        target.get("region")
    };
    let mut endpoint = if raw.is_empty() {
        format!("https://s3.{}.amazonaws.com", region)
    } else {
        raw.trim_end_matches('/').to_string()
    };
    if !endpoint.starts_with("http://") && !endpoint.starts_with("https://") {
        endpoint = format!("https://{}", endpoint);
    }
    endpoint
}

fn s3_credentials(target: &Target) -> Option<(String, String)> {
    let access_var = if target.get("access_env").is_empty() {
        "WIKI_S3_ACCESS_ID"
    } else {
        target.get("access_env")
    };
    let secret_var = if target.get("secret_env").is_empty() {
        "WIKI_S3_ACCESS_SECRET"
    } else {
        target.get("secret_env")
    };
    let access = env::var(access_var)
        .ok()
        .or_else(|| env::var("AWS_ACCESS_KEY_ID").ok())
        // `lemma publish` (and Magalu Cloud object storage) use these names.
        .or_else(|| env::var("MGC_OS_ACCESS_ID").ok())
        .unwrap_or_default();
    let secret = env::var(secret_var)
        .ok()
        .or_else(|| env::var("AWS_SECRET_ACCESS_KEY").ok())
        .or_else(|| env::var("MGC_OS_ACCESS_SECRET").ok())
        .unwrap_or_default();
    if access.is_empty() || secret.is_empty() {
        eprintln!(
            "wiki:error: s3 targets need credentials in {} and {} (AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY / MGC_OS_ACCESS_ID / MGC_OS_ACCESS_SECRET also work).",
            access_var, secret_var
        );
        return None;
    }
    Some((access, secret))
}


/// Default caching policy for deployed files. Explicit target `cache_control`
/// always wins; otherwise immutable bundles and versioned shards can be cached
/// for a long time while HTML and manifests are revalidated.
fn cache_control_for(rel: &str, target: &Target) -> String {
    let explicit = target.get("cache_control");
    if !explicit.is_empty() {
        return explicit.to_string();
    }
    if rel.ends_with(".html") || rel == "index.json" || rel == "defs.json" || rel == "refs.json" {
        return "no-cache".to_string();
    }
    if rel.starts_with("_static/") && rel.contains(".bundle.min.") {
        return "public, max-age=31536000, immutable".to_string();
    }
    if rel.starts_with("search/") || rel.starts_with("defs/") || rel.starts_with("refs/") {
        return "public, max-age=86400".to_string();
    }
    if rel.starts_with("_assets/") {
        return "public, max-age=86400".to_string();
    }
    if rel == "sitemap.xml" {
        return "public, max-age=3600".to_string();
    }
    "public, max-age=3600".to_string()
}

fn s3_url(target: &Target, rel: &str) -> String {
    let mut key = String::new();
    if !target.prefix().is_empty() {
        key.push_str(&target.prefix());
        key.push('/');
    }
    key.push_str(rel);
    format!(
        "{}/{}/{}",
        s3_endpoint(target),
        uri_encode(target.get("bucket"), false),
        uri_encode(&key, true)
    )
}

fn deploy_s3(dist: &Path, target: &Target, jobs: usize) -> bool {
    let Some((access, secret)) = s3_credentials(target) else {
        return false;
    };
    let region = if target.get("region").is_empty() {
        "us-east-1".to_string()
    } else {
        target.get("region").to_string()
    };
    let mut manifest = Manifest::load(target);
    let files = collect_files(dist, target);
    let mut current = HashSet::new();
    let mut uploaded = 0;
    let mut skipped = 0;
    let mut removed = 0;
    let mut failed = 0;

    // Build the upload queue up front, then let several curl processes run at
    // once instead of waiting for one request per file.
    let mut pending: Vec<(String, PathBuf, String)> = Vec::new();
    for (rel, src) in &files {
        current.insert(rel.clone());
        let sum = file_sum(src);
        if manifest.unchanged(rel, &sum) {
            skipped += 1;
            continue;
        }
        pending.push((rel.clone(), src.clone(), sum));
    }

    let outcomes = parallel_map(&pending, jobs, |(rel, src, sum)| {
        let ctype = content_type(src);
        println!("sending {} (Content-Type: {})", rel, ctype);
        let mut cmd = curl_common();
        cmd.arg("--user")
            .arg(format!("{}:{}", access, secret))
            .arg("--aws-sigv4")
            .arg(format!("aws:amz:{}:s3", region));
        if !target.get("acl").is_empty() {
            cmd.arg("-H")
                .arg(format!("x-amz-acl: {}", target.get("acl")));
        }
        cmd.arg("-H").arg(format!("Content-Type: {}", ctype));
        let cache_control = cache_control_for(rel, target);
        cmd.arg("-H")
            .arg(format!("Cache-Control: {}", cache_control));
        cmd.arg("-T").arg(src).arg(s3_url(target, rel));
        let ok = match run_curl(cmd) {
            Ok(true) => true,
            Ok(false) => {
                eprintln!("wiki:error: failed to upload {}", rel);
                false
            }
            Err(err) => {
                eprintln!("wiki:error: failed to upload {}: {}", rel, err);
                false
            }
        };
        (rel.clone(), sum.clone(), ok)
    });
    for (rel, sum, ok) in outcomes {
        if ok {
            manifest.record(&rel, &sum);
            uploaded += 1;
        } else {
            failed += 1;
        }
    }

    let stale = manifest.stale(&current);
    let outcomes = parallel_map(&stale, jobs, |rel| {
        println!("deleting {} from remote", rel);
        let mut cmd = curl_common();
        cmd.arg("--user")
            .arg(format!("{}:{}", access, secret))
            .arg("--aws-sigv4")
            .arg(format!("aws:amz:{}:s3", region))
            .arg("-X")
            .arg("DELETE")
            .arg(s3_url(target, rel));
        let ok = match run_curl(cmd) {
            Ok(true) => true,
            Ok(false) => {
                eprintln!("wiki:error: failed to delete {}", rel);
                false
            }
            Err(err) => {
                eprintln!("wiki:error: failed to delete {}: {}", rel, err);
                false
            }
        };
        (rel.clone(), ok)
    });
    for (rel, ok) in outcomes {
        if ok {
            manifest.forget(&rel);
            removed += 1;
        } else {
            failed += 1;
        }
    }
    manifest.save();
    eprintln!(
        "wiki:success: Deployed to {}: {} uploaded, {} unchanged, {} removed, {} failed.",
        target.destination(),
        uploaded,
        skipped,
        removed,
        failed
    );
    failed == 0
}

// ---------------------------------------------------------------------------
// ftp / ftps (curl)
// ---------------------------------------------------------------------------

fn ftp_credentials(target: &Target) -> (String, String) {
    let user = env::var("WIKI_FTP_USER")
        .or_else(|_| env::var("FTP_USER"))
        .unwrap_or_else(|_| target.get("user").to_string());
    let pass = env::var("WIKI_FTP_PASSWORD")
        .or_else(|_| env::var("FTP_PASSWORD"))
        .unwrap_or_else(|_| target.get("password").to_string());
    (user, pass)
}

fn ftp_url(target: &Target, remote: &str) -> String {
    let port = if target.get("port").is_empty() {
        String::new()
    } else {
        format!(":{}", target.get("port"))
    };
    format!(
        "{}://{}{}/{}",
        target.kind,
        target.get("host"),
        port,
        uri_encode(remote.trim_matches('/'), true)
    )
}

fn ftp_remote_dir(target: &Target) -> String {
    [
        target.get("path").trim_matches('/'),
        target.prefix().as_str(),
    ]
    .iter()
    .filter(|s| !s.is_empty())
    .cloned()
    .collect::<Vec<_>>()
    .join("/")
}

fn deploy_ftp(dist: &Path, target: &Target, jobs: usize) -> bool {
    let (user, pass) = ftp_credentials(target);
    let remote_dir = ftp_remote_dir(target);
    let mut manifest = Manifest::load(target);
    let files = collect_files(dist, target);
    let mut current = HashSet::new();
    let mut uploaded = 0;
    let mut skipped = 0;
    let mut removed = 0;
    let mut failed = 0;

    let mut pending: Vec<(String, PathBuf, String)> = Vec::new();
    for (rel, src) in &files {
        current.insert(rel.clone());
        let sum = file_sum(src);
        if manifest.unchanged(rel, &sum) {
            skipped += 1;
            continue;
        }
        pending.push((rel.clone(), src.clone(), sum));
    }

    let outcomes = parallel_map(&pending, jobs, |(rel, src, sum)| {
        let remote = if remote_dir.is_empty() {
            rel.clone()
        } else {
            format!("{}/{}", remote_dir, rel)
        };
        println!("sending {}", rel);
        let mut cmd = curl_common();
        if !user.is_empty() || !pass.is_empty() {
            cmd.arg("--user").arg(format!("{}:{}", user, pass));
        }
        cmd.arg("--ftp-create-dirs")
            .arg("-T")
            .arg(src)
            .arg(ftp_url(target, &remote));
        let ok = match run_curl(cmd) {
            Ok(true) => true,
            Ok(false) => {
                eprintln!("wiki:error: failed to upload {}", rel);
                false
            }
            Err(err) => {
                eprintln!("wiki:error: failed to upload {}: {}", rel, err);
                false
            }
        };
        (rel.clone(), sum.clone(), ok)
    });
    for (rel, sum, ok) in outcomes {
        if ok {
            manifest.record(&rel, &sum);
            uploaded += 1;
        } else {
            failed += 1;
        }
    }

    let stale = manifest.stale(&current);
    let outcomes = parallel_map(&stale, jobs, |rel| {
        let remote = if remote_dir.is_empty() {
            rel.clone()
        } else {
            format!("{}/{}", remote_dir, rel)
        };
        println!("deleting {} from remote", rel);
        let mut cmd = curl_common();
        if !user.is_empty() || !pass.is_empty() {
            cmd.arg("--user").arg(format!("{}:{}", user, pass));
        }
        cmd.arg("-Q")
            .arg(format!("DELE {}", remote))
            .arg(format!(
                "{}://{}:{}/",
                target.kind,
                target.get("host"),
                if target.get("port").is_empty() {
                    "21".to_string()
                } else {
                    target.get("port").to_string()
                }
            ));
        let ok = match run_curl(cmd) {
            Ok(true) => true,
            Ok(false) => {
                eprintln!("wiki:error: failed to delete {}", rel);
                false
            }
            Err(err) => {
                eprintln!("wiki:error: failed to delete {}: {}", rel, err);
                false
            }
        };
        (rel.clone(), ok)
    });
    for (rel, ok) in outcomes {
        if ok {
            manifest.forget(&rel);
            removed += 1;
        } else {
            failed += 1;
        }
    }
    manifest.save();
    eprintln!(
        "wiki:success: Deployed to {}: {} uploaded, {} unchanged, {} removed, {} failed.",
        target.destination(),
        uploaded,
        skipped,
        removed,
        failed
    );
    failed == 0
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Handles `wiki target ...` / `wiki deploy ...`. Returns false when `cmd` is
/// neither of them.
pub fn run(cmd: &str, args: &[String], omni: &OmniEnv) -> bool {
    match cmd {
        "target" => {
            let _ = omni;
            cmd_target(args);
            true
        }
        "deploy" => {
            let (wiki, target, dist) = parse_deploy_args(args);
            deploy(&wiki, &target, &dist);
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_serializes_targets() {
        let t = Target::parse(
            "prod",
            "type:s3,bucket:bkt,endpoint:https://s3.us-east-1.amazonaws.com,prefix:site",
        );
        assert_eq!(t.kind, "s3");
        assert_eq!(t.get("bucket"), "bkt");
        assert_eq!(t.destination(), "s3://bkt/site");
        assert!(t.serialize().starts_with("type:s3,"));
        let again = Target::parse("prod", &t.serialize());
        assert_eq!(t, again);
    }

    #[test]
    fn local_destination_includes_prefix() {
        let t = Target::parse("dev", "type:local,path:/srv/www,prefix:draft");
        assert_eq!(t.destination(), "local:/srv/www/draft");
    }

    #[test]
    fn deploy_args_read_target_and_dist() {
        let args: Vec<String> = ["mywiki", "-t", "prod", "--out", "site"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        // parse_deploy_args also reads --wiki from the process args, which are
        // not set here, so only the target/dist are asserted.
        let (_, target, dist) = parse_deploy_args(&args);
        assert_eq!(target, "prod");
        assert_eq!(dist, "site");
    }

    #[test]
    fn excludes_cache_and_patterns() {
        let t = Target::parse("x", "type:local,path:/tmp/d,exclude:*.map");
        assert!(excluded(".cache/x.cache", &t));
        assert!(excluded("notes/a.css.map", &t));
        assert!(!excluded("notes/a.css", &t));
    }

    #[test]
    fn positionals_skip_flags_and_values() {
        let args: Vec<String> = ["prod", "-b", "bucket", "--prefix=site", "-t", "s3"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(positionals(&args), vec!["prod".to_string()]);
    }

    #[test]
    fn target_options_parse_long_and_short_forms() {
        let args: Vec<String> = ["-b", "bkt", "--prefix=site", "--region", "eu"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let opts = target_options(&args, "s3");
        assert_eq!(
            opts,
            vec![
                ("bucket".to_string(), "bkt".to_string()),
                ("prefix".to_string(), "site".to_string()),
                ("region".to_string(), "eu".to_string()),
            ]
        );
    }

    #[test]
    fn uri_encoding_keeps_slashes_for_keys() {
        assert_eq!(uri_encode("a b/c.css", true), "a%20b/c.css");
        assert_eq!(uri_encode("a b", false), "a%20b");
    }

    #[test]
    fn parallel_map_transfers_every_item() {
        let items: Vec<usize> = (0..50).collect();
        let mut out = parallel_map(&items, 4, |n| n * 2);
        out.sort();
        assert_eq!(out, (0..50).map(|n| n * 2).collect::<Vec<_>>());
        assert!(parallel_map::<usize, usize, _>(&[], 4, |n| *n).is_empty());
    }
}
