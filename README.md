# Omni Wiki (`wiki`)

# About

**`wiki`** is a fast, full-featured static site and personal knowledge base generator built for the [Omni Shell Framework](../omni/README.md). It compiles `.md` and `.wiki` files into self-contained, interlinked HTML websites featuring incremental content-fingerprint caching, parallel multi-job builds, server-side LaTeX math rendering (`bin/latex`), SVG node-edge diagram generation, structured knowledge blocks, semantic cross-references, dynamic page/block listings and counters, sharded client-side search (`index.json` + `search/`) and definition graph (`defs.json` + `defs/`) data, optional `sitemap.xml` generation, a built-in HTTP preview server (`bin/server`) with watch mode, and Vim syntax/autocompletion support (`utils/vim/`).

## Key Features

- **Incremental & Parallel Builds (`wiki build`)**: Tracks page source fingerprints (mtime, size, and content hash), a content dependency graph (menus, listings, block listings, references), template tree fingerprints, and static/asset fingerprints in the cache directory (`.cache/` inside the output directory by default). Only changed pages and their dependents are re-rendered, across configurable parallel worker jobs (`-j|--jobs`). A single page can be compiled on the fly with `wiki build <wiki>.<page>`.
- **Publishing Targets & Deploy (`wiki target` & `wiki deploy`)**: Registers named upload destinations per wiki (S3/object storage, local directories, rsync/SSH, FTP/FTPS) and deploys the built site incrementally, deleting files removed from the output tree.
- **Markdown & LaTeX Export (`wiki export`)**: Converts single `.wiki`/`.md` pages or whole content directories to plain Markdown or standalone LaTeX documents (`-t|--to markdown|latex`), preserving frontmatter, headings, lists, math, semantic blocks, and cross-references, without needing a site build.
- **HTML Minification**: Generated HTML is minified by default while preserving whitespace-sensitive content such as `pre`, `code`, `script`, `style`, `textarea`, `svg`, and `math`. Use `--no-minify` to keep the generated HTML readable for debugging.
- **Rich Academic & Technical Markup**:
  - Inline (`$...$`) and display (`$$...$$`) LaTeX math compiled via `bin/latex`.
  - Structured blocks for definitions (`def`), ASCII tables (`table`), SVG diagrams (`diagram`), quotes (`quote`), code (`code`), TeX (`tex`), plain/preformatted text (`plain`, `pre`), collapsible content (`hide`), layout containers (`row`, `carousel`, `card`, `buttons`, `text`, `image`, `grid`), and custom CSS blocks.
  - Anchors (`{{#id}}`), anchor links (`{{=id}}`), external topic/reference citations (`{{<topic>:<ref>:<label>}}`), block references (for example `{{def:abstract-algebra.group}}`), internal page links (`{{page:<slug>:<label>}}`), and author links (`{{ author id=<id> }}`).
- **Dynamic Queries (`list.*` & `count.*`)**: Embed filtered, sorted lists or counts of pages and semantic blocks directly inside any page.
- **Customizable Layouts, Partials & Includes**: Full HTML layout templates with page/frontmatter variables, automatic navigation menus (`wiki.menu`), breadcrumbs (`wiki.breadcrumb`), page table of contents (`toc`), search (`wiki.search`), settings (`wiki.settings`), help (`wiki.help`), authors (`wiki.author`), tags (`wiki.tags`), thumbnails (`wiki.thumb`), related pages (`wiki.related`), simple conditionals, and recursive HTML includes with `{{ include path=<path> }}`.
- **Bundled & Minified CSS/JS**: Local stylesheets and scripts referenced through `{{ wiki.head }}` are recursively bundled (`@import` for CSS, static `import`/`export ... from` for JS), minified, written under `_static/`, and loaded automatically by the generated HTML. Projects without local CSS/JS fall back to the built-in default theme in `assets/default/`.
- **Search, Definitions, References & Sitemap Outputs**: Generates a sharded client-side search index (`index.json` + `search/`), a sharded definition graph (`defs.json` + `defs/`), a sharded bibliography index for `block.ref` (`refs.json` + `refs/`), and `sitemap.xml` when a domain is configured. Large listings are delivered as paginated, content-addressed chunks (`lists/`).
- **Vim Integration (`utils/vim/`)**: Syntax highlighting (`syntax/wiki.vim`), buffer-word autocompletion, and formatting shortcuts (`filetype/wiki.vim`) for `.wiki` files.

---

# Install

## Via the Official `omni` Provider

```bash
omni providers install omni
omni tools use wiki --provider omni
```

## From a Local Directory

```bash
omni tools use -p /path/to/omni/wiki
```

## Directly from GitHub

```bash
omni tools use -u https://github.com/omnishell/wiki.git
```

## Optional: Vim Syntax & Autocompletion Plugin

To enable `.wiki` filetype detection, syntax highlighting, buffer-word autocompletion, and formatting shortcuts in Vim/Neovim:

```bash
mkdir -p ~/.vim/syntax ~/.vim/ftplugin
ln -sf /path/to/omni/wiki/utils/vim/syntax/wiki.vim ~/.vim/syntax/wiki.vim
ln -sf /path/to/omni/wiki/utils/vim/filetype/wiki.vim ~/.vim/ftplugin/wiki.vim
```

The filetype plugin provides insert/visual-mode shortcuts for inline code (`<C-l>`), bold (`<C-b>`), and underline (`<C-u>`), plus lightweight completion based on words already present in the current buffer.

---

# Usage

## 1. Managing Wikis (`wiki new|set|ls|rm`)

```bash
# List all registered wikis
wiki ls

# Create or register a wiki
wiki new|set <wiki_name> -p|--path <root_path> \
  [-c|--contents <contents_dir>] \
  [-d|--dist <dist_dir>] \
  [-t|--template|--templates <templates_dir>] \
  [-s|--static <static_dir>] \
  [-a|--assets <assets_dir>] \
  [-D|--domain|--url <https://example.com>]

# Unregister a wiki
wiki rm <wiki_name>
```

When a new wiki is registered, the default paths are `content/` (sources), `dist/` (output), `templates/`, `static/`, and `assets/` under `root_path`. Registering a wiki stores its configuration; it does not create the source or template directories for you. `wiki build` creates the output and cache directories as needed.

---

## 2. Building & Serving (`wiki build` & `wiki serve`)

```bash
# Incremental build of an entire wiki (defaults to parallel jobs = CPU core count)
wiki build <wiki_name> [-j|--jobs <N>]

# Re-render all pages, reusing caches and unchanged outputs where possible
wiki build <wiki_name> --rebuild

# Clear incremental caches, keep dist/, and restore compiled pages
wiki build <wiki_name> --hard

# Remove dist/ and incremental caches, restore the complete compiled site
wiki build <wiki_name> --cold

# Minify restored/generated HTML (publish/polish)
wiki build <wiki_name> --minify

# Print per-phase build timings
WIKI_TIMINGS=1 wiki build <wiki_name>

# Build a single page within a wiki (e.g., content/math/algebra.md -> mywiki.math.algebra)
wiki build <wiki_name>.<page_slug>

# Build using custom directory overrides
wiki build [<wiki_name>] \
  [-c|--contents <dir>] \
  [-d|--dist <dir>] \
  [-t|--templates <dir>] \
  [-s|--static <dir>] \
  [-a|--assets <dir>] \
  [-C|--cache <dir>] \
  [-j|--jobs <N>]

# Serve the built wiki locally (uses bin/server; default port: 8080)
wiki serve <wiki_name> [-p|--port <port>] [-o|--open]

# Rebuild on changes and serve live (uses .watch/ unless -d is given)
wiki serve <wiki_name> -w|--watch [-p|--port <port>] [-o|--open] \
  [-C|--cache <dir>] [-j|--jobs <N>]
```

Without `--watch`, `wiki serve` requires an existing output directory. With `--watch`, the server rebuilds changed content/templates and reloads the browser automatically. `--open` opens the site in the default browser.

The bundled `bin/builder` is compiled with `-C opt-level=3 -C strip=debuginfo`. Use the same flags when recompiling it manually; an unoptimized debug build can make full rebuilds several times slower.

Build outputs include the compiled HTML tree, `index.json` (search shard manifest), `search/` (search shards), `defs.json` (definition shard manifest), `defs/` (definition shards), `lists/` (paginated listing chunks), `_static/` (copied static files plus generated bundles), `_assets/` (copied/converted assets), and `sitemap.xml` when a domain is configured. PNG/JPEG assets are converted to WebP when `cwebp` is available.

### CSS/JS Bundling & Minification

During each build, the files referenced by the `css` and `js` arguments of `{{ wiki.head }}` are bundled and minified automatically:

- Each unique CSS/JS entry list produces one bundle file next to its first entry under `_static/`, named like `<name>.<hash>.bundle.min.css` or `<name>.<hash>.bundle.min.js`. The hash covers the rendered bundle content, so changing an imported file produces a new URL that can be cached immutably.
- CSS `@import` rules that resolve to local static files are inlined recursively. Remote imports and `layer()`/`supports()` imports are preserved and kept at the top of the bundle.
- JS static `import`/`export ... from` dependencies are resolved recursively and bundled with a small module runtime; dynamic `import()` calls are left untouched.
- The generated HTML links to the bundle instead of the original entry files. If an entry cannot be resolved or uses unsupported module syntax, the original links are kept as a fallback.
- Bundles are regenerated when their source files change. Original static files remain available under `_static/` for dynamic imports or direct links.

### Default Static Assets

The builder ships with a default theme under `assets/default/` (`css/`, `js/`, and `js/langs/`). During the build, default files are copied into `_static/` first and the project's `static/` directory is overlaid on top. Resolution also follows this precedence: project files always win over defaults, including files pulled in through CSS `@import` or JS `import` (for example, a project can override only `static/css/blocks.css` while the rest of the theme comes from `assets/default/`).

### HTML Minification

Each rendered page is minified before it is written to the output directory:

- Whitespace runs outside whitespace-sensitive elements are collapsed.
- HTML comments are removed, except conditional and SSI comments.
- `pre`, `code`, `script`, `style`, `textarea`, `svg`, and `math` content is preserved verbatim.
- Minification is enabled by default. Pass `--no-minify` to `wiki build` or the builder to disable it.

### Content Dependency Graph

The incremental build records how each page depends on other content:

- `{{ wiki.menu }}`, `{{ wiki.breadcrumb }}`, and `{{ wiki.featured }}` invalidate pages when page hierarchy, titles, or weights change.
- `{{ list.pages }}`, `{{ count.pages }}`, and `{{ wiki.related }}` invalidate pages when page metadata changes.
- Scoped block listings and counts such as `{{ list.block.def root=... }}` invalidation is limited to changes inside their scope.
- Cross-references such as `{{def:...}}`, `{{page:...}}`, and `{{topic:ref:label}}` invalidate pages when the reference map changes.

The graph is stored in `rust_deps.cache` inside the cache directory. Deleting that file forces dependency metadata to be rebuilt on the next build.

Builds reuse page sources across metadata scanning, LaTeX prewarming, and rendering, and layout includes are expanded once per template instead of once per page. Full-build metadata caching groups references by page in a single pass. Rendered page bodies and final HTML are cached per page and reused when the source content, layout version, and dependency signatures are unchanged. A lightweight source-tree fingerprint lets unchanged builds return before scanning or parsing anything. Output files are not rewritten when their cached HTML signature still matches, which makes warm `--rebuild` runs near-instant. Set `WIKI_TIMINGS=1` to print the time spent in each build phase.

### Exporting to Markdown & LaTeX (`wiki export`)

`.wiki` pages can be exported to plain Markdown or to standalone LaTeX without building the site:

```bash
# Single page (paths are resolved relative to the wiki's content directory)
wiki export notes/intro.wiki -t markdown
wiki export notes/intro.wiki -t latex -o intro.tex

# A whole directory, recursively (the hierarchy is preserved)
wiki export notes -t markdown -o notes-md
wiki export notes -t latex -o notes-tex

# Registered pages can be addressed with wiki[.<page>] notation
wiki export mywiki.notes.intro --to markdown

# Pick a registered wiki explicitly and choose the output location
wiki export /abs/path/to/content/notes -t latex -o out -w mywiki
```

| Flag | Description |
| :--- | :--- |
| `-t, --to <markdown\|latex>` | Target format (aliases: `md`, `tex`). Defaults to `markdown`. |
| `-o, --out <dir\|file>` | Output directory, or a single output file for a one-page export. Defaults to `export/`. |
| `-w, --wiki <wiki_name>` | Registered wiki used for authors, external refs, custom blocks, and the content directory. |

The exporter reads the page source directly, so it works without a prior build. Frontmatter is preserved in Markdown output and becomes `\title`/`\author` in LaTeX; `{{ block.globals }}` metadata is merged with it. Headings, emphasis, underline, inline code, lists, links, math (`$...$`, `$$...$$`), and the `def`, `table`, `code`, `quote`, `tex`, `plain`/`pre`, `image`, `hide`, `diagram`, `ref` blocks are converted. Cross-references (`{{page:...}}`, `{{def:...}}`, `{{<topic>:<ref>}}`, `{{#anchor}}`, `{{=anchor}}`, `{{ author ... }}`) become links or labels in the target format, `{{ toc }}` becomes a Markdown list or `\tableofcontents`, and `.md`/`.html` link targets are rewritten to the exported extension. Layout containers (`row`, `grid`, `carousel`, `card`, `text`, `buttons`) are flattened to their textual content, `globals`/`comment` blocks are dropped, and the default `export/` directory receives the converted tree.

### Publishing Targets & Deployment (`wiki target` & `wiki deploy`)

A **publishing target** describes where a built site is uploaded. Targets are
registered per wiki and stored with the wiki configuration (inside the wiki
`WIKI_VARS` entry as `target:<name>=...`, so they travel with the project).

```bash
# Register a target (new fails if it already exists; set updates it)
wiki target new prod -w mywiki -t s3 -b my-bucket -p site \
  -e https://s3.br-se1.amazonaws.com -r br-se1 -a public-read

# A local directory target, useful for testing
wiki target new local -w mywiki -t local -B /srv/www/mysite

# An rsync/SSH target
wiki target new server -w mywiki -t rsync -B user@host:/srv/www/mysite --port 22 --key ~/.ssh/id_ed25519

# List / remove
wiki target ls [<wiki>]
wiki target rm local -w mywiki
```

| Option | Description |
| :--- | :--- |
| `-w, --wiki <wiki>` | Wiki the target belongs to (inferred when only one wiki is registered). |
| `-t, --type <kind>` | `s3` (default), `local`, `rsync`, `ftp`, or `ftps`. |
| `-b, --bucket <bucket>` | S3 bucket (required for `s3`). |
| `-p, --prefix <prefix>` | Key/path prefix under the bucket or remote path. |
| `-e, --endpoint <url>` | S3-compatible endpoint (defaults to `https://s3.<region>.amazonaws.com`). |
| `-r, --region <region>` | S3 region used for SigV4 signing. |
| `-a, --acl <acl>` | S3 canned ACL (for example `public-read`). |
| `-B, --path <path>` | Local directory or rsync destination (`local`/`rsync`). |
| `--host <host>` | FTP/FTPS host. |
| `--port <port>` | SSH/FTP port. |
| `--key <file>` | SSH identity file for rsync. |
| `--url <url>` | Public URL shown in deploy summaries. |
| `--cache-control <value>` | `Cache-Control` header sent for S3 uploads. |
| `-E, --exclude <globs>` | Comma-separated paths/globs to skip (e.g. `*.map,_static/js`). |

Deploy a built site (the command builds first and then syncs the output):

```bash
wiki deploy mywiki -t prod
wiki deploy mywiki --target local -d dist
```

`wiki deploy` uploads only new or changed files (a content manifest in the
cache directory tracks checksums) and deletes files that no longer exist in the
output tree. Sends and deletes run concurrently (`-j/--jobs` sets the worker
count, defaulting to the CPU count; `WIKI_DEPLOY_JOBS` overrides it), which
keeps large sites from waiting on one file at a time. Credentials are read from
the environment:

- **S3**: `WIKI_S3_ACCESS_ID` / `WIKI_S3_ACCESS_SECRET`, falling back to
  `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY`, then `MGC_OS_ACCESS_ID` /
  `MGC_OS_ACCESS_SECRET`.
- **FTP/FTPS**: `WIKI_FTP_USER` / `WIKI_FTP_PASSWORD` (or `FTP_USER` /
  `FTP_PASSWORD`, or the target's `user`/`password` fields).

Supported target kinds are `local` (`-B/--path`), `rsync` (`-B/--path`, uses
`rsync -rlt --checksum --delete`), `s3` (`curl` with AWS SigV4), and
`ftp`/`ftps` (`curl`). S3 uploads set sensible `Cache-Control` headers by
default: hash-named bundles are immutable for a year, search/definition/
reference shards and assets are cached for a day, while HTML and the JSON
manifests are revalidated. Set `--cache-control` on a target to override the
policy.

---

## 3. Managing Pages, Templates, Topics, References, Blocks & Authors

### Pages (`wiki pages`)

```bash
# List all registered pages in a wiki
wiki pages ls <wiki_name>

# Register a new page path (optionally with a template association)
wiki pages new|set <wiki_name> -p|--page <relative/path.md> [-t|--template <template_name>]

# Delete a page from a wiki (supports dot-slug notation like `notes.intro`)
wiki pages rm <wiki_name> -p|--page <page_slug>
```

### Page Templates (`wiki template`)

```bash
wiki template ls
wiki template new|set <template_name> -p|--path <path/to/template.html>
wiki template rm <template_name>
```

A page can select a registered template with `template: <template_name>` in its frontmatter. Unregistered template names are resolved relative to the wiki's templates directory. A directory's `index` page can provide the default template for pages in that directory.

### Topics & External References (`wiki topic` & `wiki ref`)

Topics group external reference URLs (e.g., `wiki`, `arxiv`, `doi`, `rfc`) that can be cited in pages using `{{<topic>:<ref>:<label>}}`:

```bash
# Manage topics
wiki topic ls
wiki topic new|set <topic> -w|--wiki <wiki_name> [-e|--env <env>]
wiki topic rm <topic>

# Manage reference keys and target URLs under a topic
wiki ref ls
wiki ref new|set <ref_key> -w|--wiki <wiki_name> [-e|--env <env>] -t|--topic <topic> -v|--value <url>
wiki ref rm <ref_key>
```

### Custom CSS Blocks (`wiki block`)

Register custom block names mapped to HTML/CSS classes:

```bash
wiki block ls
wiki block new|set <block_name> -c|--class <css_class>
wiki block rm <block_name>
```

### Authors (`wiki author`)

Register author metadata (`name` and `url`) referenced by `author: <id>` in page frontmatter or by `{{ author id=<id> }}` inside page content:

```bash
wiki author ls
wiki author new|set <author_id> -w|--wiki <wiki_name> -n|--name "<Full Name>" -u|--url "<https://...>"
wiki author rm <author_id>
```

Inside a `.wiki` or `.md` page, `{{ author id=<id> }}` renders `<a href="<url>"><name></a>` using the registered author's metadata. The `name` and `url` attributes override the registered values and can also define an author inline when the ID is not registered:

```wiki
{{ author id=alice }}
{{ author id=alice name="Alice Smith" url="https://example.com/alice" }}
```

If only an unregistered `id` is given, a `wiki-author-err` span is emitted instead. In layout templates, `{{ author ... }}` and `{{ wiki.author }}` continue to render the current page's frontmatter author.

---

## 4. Markup & Syntax Reference

### Page Frontmatter (`---` or `{{ block.globals }}`)

Define page metadata at the top of a `.md` or `.wiki` file:

```yaml
---
title: Linear Algebra Notes
weight: 10
template: default
tags: math, linear-algebra, matrices
thumb: ./matrix.png
author: alice
related: root=math globals.tags=linear-algebra
partials: menu, breadcrumb, featured
---
```

Common keys:

| Key | Description |
| :--- | :--- |
| `title` | Display name used in menus, breadcrumbs, and `{{ page.title }}`. |
| `weight` | Numeric sort weight; smaller values come first. Numeric filename prefixes such as `01.intro.md` also provide implicit weights. |
| `template` | Registered template name or path to a layout template. |
| `tags` | Comma-separated tags used by search, tag listings, and `globals.tags` filters. |
| `thumb` | Thumbnail image; relative paths such as `./image.png` resolve under `_assets/`. |
| `author` | Registered author ID, a display name, or inline `name=... url=...` metadata. |
| `related` | Arguments passed to the pages listing used by the `related` partial (for example `root=math globals.tags=linear-algebra`). |
| `partials` | Comma-separated layout parts to enable/disable: `menu`, `breadcrumb`, `featured` (use `false` or `0` to disable one). |

Any other key is available to templates as `{{ page.<key> }}` or `{{ wiki.frontmatter.<key> }}`. Metadata can also be written inside the page body with a `globals` block:

```wiki
{{ block.globals }}
:: title: Linear Algebra Notes
:: weight: 10
{{ block.end }}
```

### Headings, Sections, Text & Math

| Syntax | Output |
| :--- | :--- |
| `__bold__` or `**bold**` | **Bold** (`<strong>`) |
| `_italic_` | *Italic* (`<em>`) |
| `++underline++` | <ins>Underline</ins> (`<ins>`) |
| `` `inline code` `` | `<code>inline code</code>` |
| `$E = mc^2$` | Inline LaTeX math |
| `$$ \int_{-\infty}^{\infty} e^{-x^2} dx = \sqrt{\pi} $$` | Display LaTeX math (or use a `tex` block for multi-line formulas) |
| `[Link Text](other-page.md)` | Link (`.md` / `.markdown` extensions are automatically converted to `.html`) |
| `{{page:notes.intro:Introduction}}` | Cross-link to wiki page slug `notes.intro` with label `Introduction` |
| `{{ author id=<id> }}` | Link to a registered author, rendered as `<a href="<url>"><name></a>`; optional `name=`/`url=` override the registered values |
| `{{<topic>:<ref>:<label>}}` | External reference link configured via `wiki ref` |
| `{{#thm-1}}` | Create named anchor `#thm-1` |
| `{{=thm-1}}` | Link to `#thm-1`, displaying the anchor name as the link text |

Headings use `#` through `######` (and `#!` for an `<h0>` headline) and automatically populate the table of contents. Optional `{align=center, ...}` attributes after a heading apply inline CSS. Lines beginning with `@`, `@@`, etc. create nested `<section>` containers. Unordered lists use `-`, `*`, or `+`; ordered lists use `1.`, `2.`, etc.

### Semantic Blocks (`{{ block.<type> }} ... {{ block.end }}`)

Blocks use `{{ block.<type> }}` to open and `{{ block.end }}` to close. Fields are written as `:: key: value`; multiline values continue until the next field, and blocks can be nested.

1. **Definition Block (`def`)**:
   ```wiki
   {{ block.def }}
   :: term: Group
   :: context: Abstract Algebra
   :: idea: A set equipped with an associative binary operation, an identity element, and inverses.
   :: details:
   Formally, $(G, \cdot)$ satisfies closure, associativity, identity $e$, and inverse $g^{-1}$.
   :: related: math.ring, math.field
   {{ block.end }}
   ```
   The anchor is derived from `context` and `term`, so this definition can be referenced as `{{def:abstract-algebra.group}}`. `related` accepts comma-separated block references or `def.`-prefixed reference keys.
2. **ASCII Table Block (`table`)**:
   ```wiki
   {{ block.table }}
   Name    Value
   ------  ------
   Alpha   100
   Beta    200
   ------------
   Sample caption
   {{ block.end }}
   ```
   Columns are separated by two or more spaces. Separator lines made of `-`, `=`, or `_` mark the header rule and, when a second one is present, the end of the table body; text after the final separator becomes the caption.
3. **SVG Diagram Block (`diagram`)**:
   ```wiki
   {{ block.diagram }}
   :: node: A, x=0, y=0, border=rounded, text=Source
   :: node: B, x=1, y=0, border=rounded, text=Transform
   :: node: C, x=0, y=1, border=rounded, text=Sink
   :: arrow: A, B, label=parse
   :: arrow: B, C, label=sync
   {{ block.end }}
   ```
   Node and arrow properties are comma-separated. Nodes support `x`, `y`, `border` (`rounded`, `squared`, `none`), `bg`, `class`, and `text`. Arrows support positional `source, target` or `source=`, `target=`, plus `label`, `style`, `format`, `color`, `class`, and `size`.
4. **Quote Block (`quote`)**:
   ```wiki
   {{ block.quote }}
   :: cite: Donald Knuth
   :: text: Premature optimization is the root of all evil.
   {{ block.end }}
   ```
5. **Code Block (`code`)**:
   ```wiki
   {{ block.code lang=python }}
   def fib(n):
       return n if n < 2 else fib(n - 1) + fib(n - 2)
   {{ block.end }}
   ```
   Use `numbered=true` for line numbers. A missing language (or `lang=plaintext` / `lang=none`) renders without syntax highlighting. Fenced code (```` ```lang ```` ... ```` ``` ````) is also supported and is mapped to `code` blocks by `wiki export`.
6. **TeX, Plain & Preformatted Blocks**:
   - `{{ block.tex }} ... {{ block.end }}` renders LaTeX to SVG.
   - `{{ block.plain }} ... {{ block.end }}` emits raw content with preserved whitespace.
   - `{{ block.pre }} ... {{ block.end }}` emits escaped preformatted content.
7. **Form Block (`form`)**:
   ```wiki
   {{ block.form }}
   :: id: contato
   :: class: contact
   :: form_class: contact-form
   :: field_class: contact-field
   :: actions_class: contact-actions
   :: status_class: contact-status
   :: note_class: contact-note
   :: honeypot_class: contact-honeypot
   :: action: https://example.com/contato
   :: method: post
   :: handler: contact
   :: field: nome
   :: field: email
   :: honeypot: site
   :: note: Os campos são obrigatórios.
   :: note_id: contato-privacidade

      {{ block.field }}
      :: __id__: nome
      :: type: text
      :: label: nome
      :: autocomplete: name
      :: maxlength: 80
      :: required: true
      {{ block.end }}

      {{ block.field }}
      :: __id__: email
      :: type: email
      :: label: e-mail
      :: autocomplete: email
      :: inputmode: email
      :: maxlength: 160
      :: required: true
      {{ block.end }}

      {{ block.field }}
      :: __id__: assunto
      :: type: select
      :: label: assunto
      :: placeholder: selecione
      :: option: sugestão
      :: option: feedback
      :: option: crítica
      :: option: outro
      :: required: true
      {{ block.end }}

      {{ block.submit }}
      :: __id__: contato-submit
      :: label: enviar
      {{ block.end }}
   {{ block.end }}
   ```
   `:: field:` lines list the nested `block.field` IDs in render order. Each `block.field` defines one control; its `__id__` is the ID referenced by the form. A `block.submit` block customizes the submit button. `handler: contact` adds the `data-contact-form`, `data-contact-submit`, and `data-contact-status` hooks.

   Form fields:

   | Field | Required | Description | Rules |
   | :--- | :--- | :--- | :--- |
   | `id` | no | Wrapper element ID. | Also used as the default prefix for field IDs; defaults to `form`. |
   | `class` / `wrapper_class` | no | Wrapper element class. | Defaults to `block-form`. |
   | `form_class` | no | `<form>` class. | Defaults to `block-form-form`. |
   | `field_class` | no | Default class for every field wrapper. | Defaults to `block-form-field`; a field may override it. |
   | `actions_class` | no | Class for the submit/status area. | Defaults to `block-form-actions`. |
   | `status_class` | no | Class for the status paragraph. | Defaults to `block-form-status`. |
   | `note_class` | no | Class for the note paragraph. | Defaults to `block-form-note`. |
   | `honeypot_class` | no | Class for the honeypot wrapper. | Defaults to `block-form-honeypot`. |
   | `action` | no | Form submission URL. | When omitted, the `action` attribute is not emitted. |
   | `method` | no | HTTP method. | Defaults to `post`. |
   | `note` | no | Text rendered below the form. | Escaped as HTML; may continue on following lines. |
   | `note_id` | no | ID for the note paragraph. | Omitted when empty. |
   | `handler` | no | Enables a built-in JavaScript integration. | `contact` adds `data-contact-form`, `data-contact-submit`, and `data-contact-status` hooks. |
   | `field` | yes | ID of a nested `block.field` to render. | Repeat in the desired order; the matching field must have the same `__id__`. |
   | `honeypot` | no | Hidden anti-spam field name. | Repeat one line per field; rendered with `tabindex="-1"` and `autocomplete="off"`. |
   | `submit` | no | Fallback submit button label. | Used when no `block.submit` supplies a label; defaults to `enviar`. |

   Field block properties (`{{ block.field }}`):

   | Property | Required | Description | Rules |
   | :--- | :--- | :--- | :--- |
   | `__id__` | yes | Field identifier referenced by `:: field:`. | Also the default control `name`. |
   | `name` | no | Control name sent with the form. | Defaults to `__id__`; an empty name skips the field. |
   | `type` | no | Input type, `textarea` for a multi-line control, or `select` for a choice list. | Defaults to `text`; `hidden` fields are emitted without a label or wrapper. |
   | `label` | no | Visible label. | Defaults to `name`; an empty label omits the `<label>`. Required fields get an asterisk marker. |
   | `id` | no | Control ID. | Defaults to `<form-id>-<name>`. |
   | `field_class` / `class` | no | Field wrapper class. | Overrides the form's `field_class`. |
   | `required` | no | Marks the control as required. | `true` or a bare field enables it; `false`/`0` disables it. |
   | `value` | no | Initial value. | Rendered as the `value` attribute, the textarea content, or the selected `option`. |
   | `option` | no | A `<select>` choice. | Repeat one line per choice; `option: <value>|<label>` sets a distinct label. Only used by `select` fields. |
   | `autocomplete`, `inputmode`, `placeholder`, `pattern` | no | Standard HTML attributes. | Emitted only when provided; on `select`, `placeholder` becomes the first (empty) option. |
   | `min`, `max`, `step`, `minlength`, `maxlength`, `rows`, `cols` | no | Numeric, length, and size limits. | Emitted only when provided. |

   Submit block properties (`{{ block.submit }}`):

   | Property | Required | Description | Rules |
   | :--- | :--- | :--- | :--- |
   | `__id__` | no | Block identifier. | Used for block identification and indexing. |
   | `label` / `text` | no | Submit button label. | Defaults to the form's `submit` value, then `enviar`. |
   | `id` | no | Submit button ID. | Omitted when empty. |
   | `class` | no | Submit button class. | Omitted when empty. |
8. **Other Built-in Blocks**:
   - `hide` — collapsible `<details>` content with `:: title:` and `:: hide:` fields.
   - `row`, `carousel`, `card`, `buttons`, `text`, `image`, `grid` — layout/content containers that can hold nested blocks.
   - `blockquote` — wraps raw lines in `<blockquote>`.
   - `comment` — discarded content; `globals` — page metadata (see above).
9. **Custom Blocks**: Register a block name with `wiki block new|set <name> -c <css_class>`; `{{ block.<name> }} ... {{ block.end }}` wraps its contents in `<div class="<css_class>">`.

### Dynamic Listings & Counters (`list.*` & `count.*`)

Query pages or blocks across the wiki:

```wiki
# Pages under the current directory
{{ list.pages }}

# Pages under notes/, one directory deep, tagged math
{{ list.pages root=notes depth=1 globals.tags=math }}

# Definitions on the current page
{{ list.block.def }}

# Definitions from notes/, with their context prefixes
{{ list.block.def root=notes context=true }}

# Definitions from one specific page
{{ list.block.def page=notes.intro }}

# Output total counts
{{ count.pages root=notes globals.tags=math }}
{{ count.block.def root=notes }}
```

`list.pages` and `count.pages` accept `root`, `pattern` (filename glob), `depth`, `exclude`, and arbitrary `globals.<key>=<glob>` filters. `list.pages` additionally accepts `page_label=title|name|weight|globals.<key>`.

`list.block.<type>` and `count.block.<type>` accept `root`, `depth`, `page` (a page slug), and `exclude`; `list.block.<type>` also accepts `context=true` to prefix entries with their definition context. `list.pages` and `list.block.<type>` accept `split_at="<text>"` and `max_chars="<n>"` to shorten entry labels, stopping at the first occurrence of `split_at` or after `max_chars` characters (appending `...` when truncated by `max_chars`). The page-scoped forms `{{ list.<type>:<page_slug> }}` and `{{ count.<type>:<page_slug> }}` are also supported.

### Layout Templates, Partials & Includes

A layout is a normal HTML file; the page content is inserted where it contains `{{ page.body }}`. The default layout path is `templates/layout.html`, but pages can select another registered template or template path through frontmatter.

```html
<!DOCTYPE html>
<html>
<head>{{ wiki.head title="My Wiki" css="/_static/style.css" }}</head>
<body>
{{ include path=partials/header.html }}
<main>{{ page.body }}</main>
{{ include path=partials/footer.html }}
</body>
</html>
```

`wiki.head` arguments can also be bracketed lists, which is useful for per-page fallbacks:

```html
<head>
{{ wiki.head
   title=[page.name, "My Wiki"],
   desc=[page.desc, "Default site description"],
   thumb=[page.thumb, "default-thumb.webp"],
   css=[page.css, "/_static/style.css"],
   js=[page.js, "/_static/app.js"]
}}
</head>
```

For `title`, `desc`, and `thumb`, the first non-empty item is used. For `css` and `js`, all items whose local files exist (or that are external URLs) are included.

`wiki.head` also emits social-sharing metadata (`og:*` and `twitter:*`). The `title` and `desc` values feed the page title and descriptions, while `thumb` becomes the preview image. When a wiki has a configured domain, the canonical URL and preview image URL are emitted as absolute URLs, which social networks require. `wiki.head` must be placed inside a `<head>` element; it does not close the element itself.

#### HTML Includes

Use `{{ include path=<path> }}` inside a layout (or inside another included HTML file) to insert the contents of an HTML file:

```html
{{ include path=partials/header.html }}
{{ include path="partials/nav.html" }}
{{ include path=/absolute/path/to/banner.html }}
```

- The included file is inserted before the rest of the template is rendered, so placeholders and other directives inside it are processed normally.
- Includes may be nested and are expanded recursively. Recursive cycles and missing files emit a warning; the original tag is left in place.
- A relative `path` is resolved against, in order: the directory of the including template, the configured templates directory, and the wiki root. Absolute paths are used as-is.
- Quote paths containing spaces (for example `path="partials/my header.html"`).
- Keep included files under `templates/` when possible: that tree is fingerprinted, so edits automatically trigger a rebuild.

#### Template Placeholders

| Placeholder | Description |
| :--- | :--- |
| `{{ page.body }}` | Parsed page content. |
| `{{ page.title }}` | Page title (falls back to the page slug). |
| `{{ page.name }}` | Page slug, e.g. `notes.intro`. |
| `{{ page.<key> }}` | Any frontmatter/globals key. |
| `{{ wiki.frontmatter.<key> }}` | Alternative form for frontmatter/globals keys. |
| `{{ toc }}` | Table of contents; place on its own line in page content. |
| `{{ wiki.head ... }}` / `{{ head ... }}` | `<head>` boilerplate. Args: `title`, `desc`, `css`, `js`, `thumb`. Each argument accepts a single value or a bracketed list. `title`, `desc`, and `thumb` use the first non-empty item; `css` and `js` include every existing path. Local `css`/`js` files are bundled and minified automatically. |
| `{{ wiki.menu ... }}` / `{{ menu ... }}` | Navigation tree. Args: `root`, `depth`, `type`, `root_label`, `page_label`, `exclude`, `closed`, `open_current`, `collapsible`. |
| `{{ wiki.breadcrumb ... }}` / `{{ breadcrumb ... }}` | Breadcrumb trail. Args: `root_label`, `page_label`/`label`, `sep`. |
| `{{ wiki.featured }}` | Featured/top-level pages menu. |
| `{{ wiki.search ... }}` / `{{ search ... }}` | Search UI. Args: `modal`, `page`, `placeholder`. |
| `{{ wiki.settings ... }}` / `{{ settings ... }}` | Settings UI. Args: `label`, `icon`, `button`, `content_align`/`content_align_desc`, `content_width`/`content_width_desc`, `title_font_size`/`title_font_size_desc`, `title_font_family`/`title_font_family_desc`, `text_font_size`/`text_font_size_desc`, `text_font_family`/`text_font_family_desc`, `themes_selector`, `themes_path`, `themes_desc`. |
| `{{ wiki.help ... }}` / `{{ help ... }}` | Help UI. Args: `button`, `label`, `icon`, plus `key=description` rows. |
| `{{ wiki.author ... }}` / `{{ author ... }}` | Page author metadata in layout templates. Arg: `prefix`. |
| `{{ wiki.tags ... }}` / `{{ tags ... }}` | Tag list. Arg: `prefix`. |
| `{{ wiki.thumb }}` | Page thumbnail figure. |
| `{{ wiki.related ... }}` / `{{ related ... }}` | Related-pages listing. Arg: `title`, plus pages-listing filters. |
| `{{ datetime.year }}` | Current build year. |
| `{{ datetime.now }}` | Current build timestamp. |

Simple conditionals are supported on their own lines:

```html
{% if 'notes' in page.name %}
  <p>This page belongs to the notes section.</p>
{% else %}
  <p>This is another section.</p>
{% endif %}
```

The form `{% if 'notes' in page.name and not page.name == "notes.index" %}` is also supported.

---

## 5. Build Outputs & Cache

- HTML files are written under the output directory using the page slug path (for example `notes.intro` -> `notes/intro.html`).
- `--rebuild` forces all pages through the build pipeline but reuses cached page bodies and final HTML when their signatures are unchanged, and skips rewriting unchanged output files. If sources, templates, the builder, static files, and assets are all unchanged, it returns immediately as up to date. Use `--clean` to remove the output directory first while still reusing caches. `--full`/`--fresh`/`--no-cache` clear the wiki caches, remove the output directory, and rebuild every page from source before repopulating fresh caches.
- `index.json` is a small manifest for sharded search data under `search/`. Shards store a compact, whitespace-normalized text blob (wiki references collapse to their labels and long pages are capped), are generated incrementally, and are loaded lazily by the client. Page/tag shards are prioritized so the search box becomes usable before the rest of the index arrives; shard URLs are build-versioned for safe HTTP caching.
- `defs.json` is a small manifest for sharded definition data under `defs/`. Definition shards contain URLs and dependency edges, and clients locate the shard for a key deterministically with FNV-1a (`shardCount`) instead of downloading a full key map. Shards and their signatures are cached, so only changed shards are rewritten.
- `refs.json` is the analogous manifest for bibliography data under `refs/`. Each shard stores reference records (title, authors, date, links, and precomputed BibTeX). Browsers locate a `block.ref` shard deterministically with FNV-1a, so manifests stay tiny even with thousands of references; the client fetches only the shard for the clicked reference.
- Page listings (`list.pages`) and block listings (`list.block.*`, plus legacy `list.<type>` aliases) with more than 200 items are emitted as a small placeholder plus a manifest and content-addressed chunks under `lists/`. The client fetches only the chunks needed for the visible page and renders pagination controls; the first 200 items are also server-rendered for no-JS use. Unchanged source files and chunk contents are reused instead of rewritten. Paginated page listings keep a directory prefix on each entry so hierarchy is still visible.
- Definition blocks are cached individually under the cache directory (`block_html/`). When one definition in a large page changes, unchanged definition blocks are restored from this cache instead of being re-rendered.
- `sitemap.xml` is generated when the wiki has a `domain` configured.
- `_static/` mirrors the built-in default assets plus the project's static directory (project files override defaults by relative path); `_assets/` mirrors the assets directory and may contain generated WebP files.
- The cache directory (by default `<dist>/.cache/`) stores per-page metadata, search-index fragments, rendered page bodies (`*_body.cache`), final HTML (`*_html.cache` plus `*_html.sig`), per-definition block HTML (`block_html/`), listing chunks (`lists/`), source tree fingerprints (`rust_content.hash`), bundle fingerprints (`rust_bundle.hash`), sharded definition/search caches (`defs_shards/`, `search_shards/`), and the content dependency graph (`rust_deps.cache`). `--hard` clears incremental caches while keeping compiled pages and restores them; `--cold` also removes `dist/` before restoring the complete compiled site. Use `--full`/`--fresh`/`--no-cache` for a true from-source rebuild, or `-C|--cache <dir>` to place the cache elsewhere.

---

## 6. Vim Integration (`utils/vim/`)

- `syntax/wiki.vim` highlights wiki markup, blocks, inline/display LaTeX, and embedded code fences/`block.code` languages.
- `filetype/wiki.vim` adds buffer-word autocompletion and insert/visual-mode formatting shortcuts for inline code, bold, and underline.
