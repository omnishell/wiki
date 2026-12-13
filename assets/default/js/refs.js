import { wiki, initOnReady } from './core.js';

/* BibTeX modal for reference blocks (`block.ref`). */

// FNV-1a 64-bit over UTF-8 bytes, matching the wiki builder's shard function.
function fnv1a64(str) {
    const bytes = new TextEncoder().encode(str);
    let h = 0xcbf29ce484222325n;
    const prime = 0x100000001b3n;
    const mask = (1n << 64n) - 1n;
    for (let i = 0; i < bytes.length; i++) {
        h ^= BigInt(bytes[i]);
        h = (h * prime) & mask;
    }
    return h;
}

class WikiRefs {
    constructor(indexUrl = '/refs.json') {
        this.indexUrl = indexUrl;
        this.records = new Map();
        this.manifest = null;
        this.manifestPromise = null;
        this.shardPromises = new Map();
        this.base = '/refs/';
        this.shardCount = 64;
        this.version = null;
        this.hasBuildHash = false;
        this._bind();
        this._checkUrl();
    }

    _injectStyle() {
        if (document.getElementById('ref-modal-style')) return;
        const style = document.createElement('style');
        style.id = 'ref-modal-style';
        style.textContent = `
            block.block-ref[data-ref-key] { cursor: pointer; }
            .ref-modal { position: fixed; inset: 0; z-index: 2000; display: none; align-items: center; justify-content: center; background: rgba(0, 0, 0, 0.5); padding: 24px; }
            .ref-modal.open { display: flex; }
            .ref-modal-content { display: flex; flex-direction: column; width: min(900px, 100%); max-height: 85vh; background: var(--bg); color: var(--fg); border: var(--border-solid); border-radius: 6px; box-shadow: 0 18px 48px rgba(0, 0, 0, 0.35); overflow: hidden; }
            .ref-modal-header { display: flex; align-items: center; gap: 12px; padding: 12px 16px; border-bottom: var(--border-solid); }
            .ref-modal-title { flex: 1; font-weight: bold; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
            .ref-modal-close { background: none; border: none; color: var(--fg); font-size: 22px; line-height: 1; cursor: pointer; padding: 0 4px; }
            .ref-modal-body { flex: 1; overflow: auto; padding: 16px; }
            .ref-bibtex { margin: 0; white-space: pre-wrap; word-break: break-word; font-family: var(--font-mono, monospace); font-size: 13px; line-height: 1.5; }
            .ref-modal-footer { display: flex; justify-content: flex-end; gap: 8px; padding: 12px 16px; border-top: var(--border-solid); }
            .ref-copy { background: var(--bg-code); color: var(--fg); border: var(--border-solid); border-radius: 4px; padding: 6px 14px; cursor: pointer; font-weight: bold; }
            .ref-copy:hover { background: var(--bg-focus); color: var(--fg-focus); }
            .ref-copy.copied { background: var(--blue); color: var(--bg); }
            .ref-error { color: var(--red, #d33); }
        `;
        document.head.appendChild(style);
    }

    async _getManifest() {
        if (!this.manifestPromise) {
            this.manifestPromise = fetch(this.indexUrl, { cache: 'no-cache' })
                .then(response => response.json())
                .then(manifest => {
                    this.manifest = manifest || {};
                    if (manifest && Array.isArray(manifest.shards)) {
                        this.shardCount = manifest.shardCount || 64;
                        this.version = manifest.build || manifest.version;
                        this.hasBuildHash = !!manifest.build;
                        this.base = this.indexUrl.replace(/refs\.json$/, 'refs/');
                    }
                    return this.manifest;
                })
                .catch(err => {
                    console.error('refs index failed to load', err);
                    return {};
                });
        }
        return this.manifestPromise;
    }

    _shardName(key) {
        const n = Number(fnv1a64(key) % BigInt(this.shardCount || 64));
        return 'shard-' + String(n).padStart(3, '0');
    }

    async _loadShard(shard) {
        if (!this.shardPromises.has(shard)) {
            const suffix = this.version ? `?v=${encodeURIComponent(this.version)}` : '';
            const load = fetch(`${this.base}${shard}.json${suffix}`, {
                cache: this.hasBuildHash ? 'force-cache' : 'default',
            })
                .then(r => r.json())
                .then(part => {
                    for (const [key, record] of Object.entries(part || {})) {
                        this.records.set(key, record);
                    }
                })
                .catch(() => {})
                .finally(() => this.shardPromises.delete(shard));
            this.shardPromises.set(shard, load);
        }
        return this.shardPromises.get(shard);
    }

    async _getRecord(key) {
        if (this.records.has(key)) return this.records.get(key);
        await this._getManifest();
        // Older manifests still carry a `key -> shard` map; newer ones can be
        // resolved deterministically, which keeps refs.json tiny.
        let shard = this.manifest && this.manifest.keys ? this.manifest.keys[key] : null;
        if (!shard) shard = this._shardName(key);
        await this._loadShard(shard);
        return this.records.get(key) || null;
    }

    _ensureModal() {
        if (this.modal) return this.modal;
        this._injectStyle();
        const modal = document.createElement('div');
        modal.className = 'ref-modal';
        modal.id = 'ref-modal';

        const content = document.createElement('div');
        content.className = 'ref-modal-content';

        const header = document.createElement('div');
        header.className = 'ref-modal-header';
        const title = document.createElement('div');
        title.className = 'ref-modal-title';
        title.textContent = 'bibtex';
        const close = document.createElement('button');
        close.className = 'ref-modal-close';
        close.type = 'button';
        close.setAttribute('aria-label', 'close');
        close.textContent = '×';
        header.append(title, close);

        const body = document.createElement('div');
        body.className = 'ref-modal-body';
        const pre = document.createElement('pre');
        pre.className = 'ref-bibtex';
        body.appendChild(pre);

        const footer = document.createElement('div');
        footer.className = 'ref-modal-footer';
        const copy = document.createElement('button');
        copy.className = 'ref-copy';
        copy.type = 'button';
        copy.textContent = 'copy';
        footer.appendChild(copy);

        content.append(header, body, footer);
        modal.appendChild(content);
        document.body.appendChild(modal);

        modal.addEventListener('click', (e) => {
            if (e.target === modal) this._close();
        });
        close.addEventListener('click', () => this._close());
        copy.addEventListener('click', () => this._copy(pre.textContent || '', copy));
        document.addEventListener('keydown', (e) => {
            if (e.key === 'Escape' && modal.classList.contains('open')) this._close();
        });

        this.modal = modal;
        this.modalTitle = title;
        this.modalPre = pre;
        this.modalCopy = copy;
        return modal;
    }

    async _copy(text, button) {
        const done = () => {
            button.textContent = 'copied';
            button.classList.add('copied');
            setTimeout(() => {
                button.textContent = 'copy';
                button.classList.remove('copied');
            }, 1200);
        };
        try {
            if (navigator.clipboard && navigator.clipboard.writeText) {
                await navigator.clipboard.writeText(text);
                done();
                return;
            }
        } catch (e) {
            // Fall through to the textarea fallback.
        }
        const area = document.createElement('textarea');
        area.value = text;
        area.style.position = 'fixed';
        area.style.opacity = '0';
        document.body.appendChild(area);
        area.select();
        try {
            document.execCommand('copy');
            done();
        } catch (e) {
            // Nothing else we can do.
        }
        area.remove();
    }

    _close() {
        if (!this.modal) return;
        this.modal.classList.remove('open');
        const url = new URL(window.location);
        if (url.searchParams.has('ref')) {
            url.searchParams.delete('ref');
            window.history.replaceState({}, '', url);
        }
    }

    async _open(key) {
        if (!key) return;
        const modal = this._ensureModal();
        this.modalTitle.textContent = 'loading...';
        this.modalPre.textContent = '';
        this.modalPre.classList.remove('ref-error');
        this.modal.classList.add('open');
        const record = await this._getRecord(key);
        if (!record) {
            this.modalTitle.textContent = key;
            this.modalPre.textContent = 'Reference not found.';
            this.modalPre.classList.add('ref-error');
            return;
        }
        this.modalTitle.textContent = record.title || key;
        this.modalPre.textContent = record.bibtex || '';
        const url = new URL(window.location);
        url.searchParams.set('ref', key);
        window.history.pushState({}, '', url);
    }

    _checkUrl() {
        const key = new URLSearchParams(window.location.search).get('ref');
        if (key) initOnReady(() => this._open(key));
    }

    _bind() {
        document.addEventListener('click', (e) => {
            // Let links inside the reference block behave normally.
            if (e.target.closest('a, button, input, textarea, select, summary')) return;
            const block = e.target.closest('block.block-ref[data-ref-key]');
            if (!block) return;
            e.preventDefault();
            this._open(block.getAttribute('data-ref-key'));
        });
        // Warm the shard as soon as the pointer reaches a reference block, so
        // the modal usually opens with no network wait.
        document.addEventListener('pointerover', (e) => {
            const block = e.target.closest('block.block-ref[data-ref-key]');
            if (block) this._getRecord(block.getAttribute('data-ref-key'));
        });
        window.addEventListener('popstate', () => this._checkUrl());
    }
}

wiki.refs = function (enabled = true, indexUrl = '/refs.json') {
    if (enabled) initOnReady(() => {
        wiki._refs = new WikiRefs(indexUrl);
        // Warm the tiny manifest so the first click only downloads one shard.
        wiki._refs._getManifest();
    });
};
