import { wiki, initOnReady } from './core.js';

/* Definition graph modal and rendering. */

// FNV-1a 64-bit over UTF-8 bytes. Kept in sync with the wiki builder's
// `fnv1a_hash` so clients can locate a definition shard without downloading a
// `key -> shard` map (which was hundreds of kilobytes on large wikis).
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

class WikiDefs {
    constructor(indexUrl = '/defs.json') {
        this.indexUrl = indexUrl;
        this.index = null;
        this.manifestPromise = null;
        this.shards = null;
        this.keys = null;
        this.shardCount = 256;
        this.base = '/defs/';
        this.loadedShards = new Set();
        this.shardPromises = new Map();
        this.scale = 1;
        this.panX = 0;
        this.panY = 0;
        this.isDragging = false;
        this.startX = 0;
        this.startY = 0;
        this._bindEvents();
        this._checkUrl();
    }

    async _getManifest() {
        if (!this.manifestPromise) {
            this.manifestPromise = fetch(this.indexUrl, { cache: 'no-cache' })
                .then(response => response.json())
                .then(manifest => {
                    if (manifest && Array.isArray(manifest.shards)) {
                        this.shards = manifest.shards;
                        this.keys = manifest.keys || null;
                        this.shardCount = manifest.shardCount || 256;
                        this.version = manifest.build || manifest.version;
                        this.hasBuildHash = !!manifest.build;
                        this.base = this.indexUrl.replace(/defs\.json$/, 'defs/');
                    } else {
                        this.index = manifest;
                    }
                    return manifest;
                })
                .catch(err => {
                    console.error('defs index failed to load', err);
                    return {};
                });
        }
        return this.manifestPromise;
    }

    _shardName(key) {
        const n = Number(fnv1a64(key) % BigInt(this.shardCount || 256));
        return 'shard-' + String(n).padStart(3, '0');
    }

    async _ensureKeys(keys) {
        if (!this.index) this.index = {};
        await this._getManifest();
        if (!this.shards) return this.index;
        const wanted = new Set();
        keys.forEach(key => {
            if (this.index[key]) return;
            const shard = this.keys ? this.keys[key] : this._shardName(key);
            if (shard && !this.loadedShards.has(shard)) wanted.add(shard);
        });
        if (wanted.size === 0) return this.index;
        await Promise.all([...wanted].map((shard) => {
            if (!this.shardPromises.has(shard)) {
                const suffix = this.version ? `?v=${encodeURIComponent(this.version)}` : '';
                // Shards are content-addressed by build version; let the HTTP
                // cache reuse them across page navigations.
                const load = fetch(`${this.base}${shard}.json${suffix}`, { cache: this.hasBuildHash ? 'force-cache' : 'default' })
                    .then(r => r.json())
                    .then(part => {
                        Object.assign(this.index, part);
                        this.loadedShards.add(shard);
                    })
                    .catch(() => {})
                    .finally(() => this.shardPromises.delete(shard));
                this.shardPromises.set(shard, load);
            }
            return this.shardPromises.get(shard);
        }));
        return this.index;
    }

    _hasKey(key) {
        return Object.prototype.hasOwnProperty.call(this.index || {}, key)
            || (this.keys ? Object.prototype.hasOwnProperty.call(this.keys, key) : false);
    }

    _allKeys() {
        return Object.keys(this.keys || this.index || {});
    }

    async _resolveTerm(term, context = '') {
        const clean = (s) => s.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/ /g, '-').replace(/[^a-z0-9_./-]/g, '');
        const searchSlug = clean(term).replace(/^def\./, '');
        const candidates = [];
        if (context) candidates.push(`${clean(context)}.${searchSlug}`);
        candidates.push(searchSlug);
        // Fetch only the shards that can contain the candidate keys.
        await this._ensureKeys(candidates);
        for (const candidate of candidates) {
            if (this._hasKey(candidate)) return candidate;
        }
        // Older manifests still carry the complete key map; use it as a suffix
        // fallback. New manifests resolve candidates directly from their shard.
        if (this.keys) {
            const found = this._allKeys().find(k => k === searchSlug || k.endsWith('.' + searchSlug));
            if (found) return found;
        }
        return searchSlug;
    }

    _closeModal() {
        const modal = document.getElementById('term-modal');
        if (modal) modal.style.display = 'none';
        const url = new URL(window.location);
        url.searchParams.delete('term');
        window.history.replaceState({}, '', url);
    }

    _updateTransform() {
        const group = document.getElementById('term-zoom-group');
        if (group) group.setAttribute('transform', `matrix(${this.scale} 0 0 ${this.scale} ${this.panX} ${this.panY})`);
    }

    _bindEvents() {
        const style = document.createElement('style');
        style.textContent = '.block-def u { cursor: pointer; text-decoration: underline; } .term-modal-content { width: 90vw !important; max-width: 1400px !important; height: 90vh !important; display: flex; flex-direction: column; } #term-graph-container { flex: 1; display: flex; flex-direction: column; overflow: hidden; min-height: 0; } .term-svg-wrapper { flex: 1; overflow: hidden; cursor: grab; position: relative; display: flex; flex-direction: column; min-height: 0; } .term-svg-wrapper:active { cursor: grabbing; } .term-svg { width: 100%; height: 100%; flex: 1; } .term-zoom-controls { position: absolute; bottom: 10px; right: 10px; z-index: 10; display: flex; gap: 5px; } .term-zoom-btn { background: var(--bg-code); color: var(--fg); border: var(--border-solid); padding: 5px 12px; cursor: pointer; border-radius: 4px; font-weight: bold; } .term-zoom-btn:hover { background: var(--bg-focus); color: var(--fg-focus); }';
        document.head.appendChild(style);

        document.addEventListener('click', async (e) => {
            const termEl = e.target.closest('.block-def u');
            if (termEl) {
                e.preventDefault();
                await this._getManifest();
                const blockEl = termEl.closest('.block-def');
                const ctxEl = blockEl ? blockEl.querySelector('.block-context, .def-context') : null;
                const ctxText = ctxEl ? ctxEl.textContent.replace(/[()]/g, '').trim() : '';
                const rootKey = await this._resolveTerm(termEl.textContent.trim(), ctxText);
                await this._ensureKeys([rootKey]);
                const url = new URL(window.location);
                url.searchParams.set('term', rootKey);
                window.history.pushState({}, '', url);
                this._renderTree(rootKey);
            }
        });

        window.addEventListener('popstate', () => this._checkUrl());

        window.addEventListener('keydown', (e) => {
            const modal = document.getElementById('term-modal');
            if (!modal || modal.style.display === 'none') return;

            const step = 50;
            switch (e.key) {
                case 'Escape':
                    this._closeModal();
                    e.preventDefault();
                    break;
                case 'ArrowUp':
                    this.panY += step;
                    this._updateTransform();
                    e.preventDefault();
                    break;
                case 'ArrowDown':
                    this.panY -= step;
                    this._updateTransform();
                    e.preventDefault();
                    break;
                case 'ArrowLeft':
                    this.panX += step;
                    this._updateTransform();
                    e.preventDefault();
                    break;
                case 'ArrowRight':
                    this.panX -= step;
                    this._updateTransform();
                    e.preventDefault();
                    break;
                case '=':
                case '+':
                    this.scale = Math.min(this.scale * 1.2, 4);
                    this._updateTransform();
                    this._updateGraph();
                    e.preventDefault();
                    break;
                case '-':
                case '_':
                    this.scale = Math.max(this.scale / 1.2, 0.2);
                    this._updateTransform();
                    this._updateGraph();
                    e.preventDefault();
                    break;
            }
        });

        window.addEventListener('mousemove', (e) => {
            if (!this.isDragging) return;
            this.panX = e.clientX - this.startX;
            this.panY = e.clientY - this.startY;
            this._updateTransform();
        });

        window.addEventListener('mouseup', () => this.isDragging = false);
    }

    async _checkUrl() {
        const term = new URLSearchParams(window.location.search).get('term');
        if (term) {
            await this._getManifest();
            const rootKey = await this._resolveTerm(term);
            await this._ensureKeys([rootKey]);
            this._renderTree(rootKey);
        } else {
            this._closeModal();
        }
    }

    _createNode(nodeId, ancestors) {
        const isCirc = ancestors.has(nodeId);
        const displayName = nodeId.replace(/^def\./, '');
        const nodeData = this.index[nodeId] || this.index[displayName];
        const rawDeps = (!nodeData || isCirc) ? [] : (nodeData.deps || []).filter(d => d !== nodeId && d !== displayName);
        const tNode = {
            id: this.nextTreeId++,
            name: nodeId,
            displayName: displayName,
            data: nodeData,
            isCirc: isCirc,
            ancestors: ancestors,
            rawDeps: rawDeps,
            _children: null,
            width: 320,
            x: 0,
            y: 0,
            expanded: false
        };
        this.nodeRefs.set(tNode.id, tNode);
        return tNode;
    }

    async _renderTree(rootKey) {
        let modal = document.getElementById('term-modal');
        if (!modal) {
            modal = document.createElement('div');
            modal.id = 'term-modal';
            modal.className = 'term-modal';

            const content = document.createElement('div');
            content.className = 'term-modal-content';

            const graphContainer = document.createElement('div');
            graphContainer.id = 'term-graph-container';

            content.appendChild(graphContainer);
            modal.appendChild(content);
            document.body.appendChild(modal);

            modal.addEventListener('click', (e) => {
                if (e.target === modal) this._closeModal();
            });
        }

        modal.style.display = 'flex';

        this.nextTreeId = 0;
        this.nodeRefs = new Map();
        this.currentTree = this._createNode(rootKey, new Set());

        const containerEl = document.getElementById('term-graph-container');
        containerEl.innerHTML = `
            <div class="term-svg-wrapper" id="term-svg-wrapper">
                <svg class="term-svg" xmlns="http://www.w3.org/2000/svg">
                    <defs>
                        <marker id="arrow" class="term-marker" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
                            <path d="M 0 0 L 10 5 L 0 10 z" class="term-arrow-fill" />
                        </marker>
                        <marker id="arrow-circ" class="term-marker-circ" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
                            <path d="M 0 0 L 10 5 L 0 10 z" class="term-arrow-fill-circ" />
                        </marker>
                    </defs>
                    <g id="term-zoom-group" transform="matrix(1 0 0 1 0 0)"></g>
                </svg>
                <div class="term-zoom-controls">
                    <button id="term-zoom-in" class="term-zoom-btn">+</button>
                    <button id="term-zoom-out" class="term-zoom-btn">-</button>
                </div>
            </div>
        `;

        this._setupZoom();
        const wrapperEl = document.getElementById('term-svg-wrapper');
        this.scale = 1;
        this.panX = wrapperEl.clientWidth / 2;
        this.panY = 60;
        this._updateGraph();

        wrapperEl.addEventListener('click', async (e) => {
            const btn = e.target.closest('.term-toggle-btn');
            if (btn) {
                e.preventDefault();
                e.stopPropagation();
                const id = parseInt(btn.getAttribute('data-id'), 10);
                const node = this.nodeRefs.get(id);
                if (node) {
                    if (!node.expanded && node._children === null) {
                        await this._ensureKeys(node.rawDeps);
                        const nextAncestors = new Set(node.ancestors).add(node.name);
                        node._children = node.rawDeps.map(dep => this._createNode(dep, nextAncestors));
                    }
                    node.expanded = !node.expanded;
                    this._updateGraph();
                }
            }
        });
    }

    _updateGraph() {
        const rectW = 260, rectH = 90, gapX = 300, gapY = 140;
        const calcWidth = (node) => {
            if (!node.expanded || !node._children || node._children.length === 0) {
                node.width = gapX;
                return gapX;
            }
            let w = 0;
            node._children.forEach(c => { w += calcWidth(c); });
            node.width = Math.max(gapX, w);
            return node.width;
        };
        calcWidth(this.currentTree);

        const edges = [], nodes = [];
        const assignCoords = (node, cx, cy) => {
            node.x = cx; node.y = cy;
            nodes.push(node);
            if (node.expanded && node._children && node._children.length > 0) {
                let startX = cx - (node.width / 2);
                node._children.forEach(child => {
                    const childCx = startX + (child.width / 2);
                    edges.push({ source: node, target: child, isCirc: child.isCirc });
                    assignCoords(child, childCx, cy + gapY);
                    startX += child.width;
                });
            }
        };
        assignCoords(this.currentTree, 0, 0);

        let svg = '';
        edges.forEach(e => {
            const x1 = e.source.x, y1 = e.source.y + rectH / 2;
            const x2 = e.target.x, y2 = e.target.y - rectH / 2;
            const cy = y1 + (y2 - y1) / 2;

            if (e.isCirc) {
                svg += `<path d="M ${x1} ${y1} L ${x1} ${y1 + 20} L ${x1 + 140} ${y1 + 20} L ${x2 + 140} ${y2 - 20} L ${x2} ${y2 - 20} L ${x2} ${y2}" class="term-path-circ" fill="none" marker-end="url(#arrow-circ)" />`;
            } else {
                svg += `<path d="M ${x1} ${y1} L ${x1} ${cy} L ${x2} ${cy} L ${x2} ${y2}" class="term-path" fill="none" marker-end="url(#arrow)" />`;
            }
        });

        nodes.forEach(n => {
            const x = n.x, y = n.y;
            const url = n.data?.url ? n.data.url : `?term=${encodeURIComponent(n.name)}`;

            const dotIdx = n.displayName.indexOf('.');
            const contextStr = dotIdx !== -1 ? n.displayName.slice(0, dotIdx) : '';
            const termStr = dotIdx !== -1 ? n.displayName.slice(dotIdx + 1) : n.displayName;
            const contextHtml = contextStr ? `<div style="font-size: 11px; color: var(--gray4); margin-bottom: 4px;">${contextStr}</div>` : '';

            svg += `<g transform="translate(${x}, ${y})">
                <a href="${url}" target="_self" class="term-link">
                    <rect x="${-rectW/2}" y="${-rectH/2}" width="${rectW}" height="${rectH}" rx="6" class="term-rect" />
                    <foreignObject x="${-rectW/2}" y="${-rectH/2}" width="${rectW}" height="${rectH}">
                        <div xmlns="http://www.w3.org/1999/xhtml" style="display: flex; flex-direction: column; align-items: center; justify-content: center; width: 100%; height: 100%; padding: 8px; box-sizing: border-box; text-align: center;">
                            ${contextHtml}
                            <span class="term-text" style="color: var(--blue); white-space: normal; word-wrap: break-word; word-break: break-word; line-height: 1.2; display: inline-block;">${termStr}</span>
                        </div>
                    </foreignObject>
                </a>`;

            if (n.rawDeps && n.rawDeps.length > 0) {
                const icon = n.expanded ? '-' : '+';
                svg += `
                <g class="term-toggle-btn" data-id="${n.id}" style="cursor:pointer;" transform="translate(0, ${rectH/2})">
                    <circle cx="0" cy="0" r="10" fill="var(--bg-code)" stroke="var(--gray4)" stroke-width="1.5"/>
                    <text x="0" y="1" dominant-baseline="middle" text-anchor="middle" fill="var(--fg)" font-size="14" font-weight="bold">${icon}</text>
                </g>`;
            }
            svg += `</g>`;
        });

        const group = document.getElementById('term-zoom-group');
        if (group) group.innerHTML = svg;

        this._updateTransform();
    }

    _setupZoom() {
        const wrapper = document.getElementById('term-svg-wrapper');
        const btnIn = document.getElementById('term-zoom-in');
        const btnOut = document.getElementById('term-zoom-out');

        btnIn.addEventListener('click', () => { this.scale = Math.min(this.scale * 1.2, 4); this._updateTransform(); this._updateGraph(); });
        btnOut.addEventListener('click', () => { this.scale = Math.max(this.scale / 1.2, 0.2); this._updateTransform(); this._updateGraph(); });
        wrapper.addEventListener('wheel', (e) => {
            e.preventDefault();
            const delta = e.deltaY > 0 ? 0.9 : 1.1;
            this.scale = Math.min(Math.max(0.2, this.scale * delta), 4);
            this._updateTransform();
            this._updateGraph();
        });
        wrapper.addEventListener('mousedown', (e) => {
            this.isDragging = true;
            this.startX = e.clientX - this.panX;
            this.startY = e.clientY - this.panY;
        });
        wrapper.addEventListener('mouseleave', () => { this.isDragging = false; });
    }
}

wiki.defs = function(enabled = true, indexUrl = '/defs.json') {
    if (enabled) initOnReady(() => {
        wiki._defs = new WikiDefs(indexUrl);
        // Warm the manifest in the background so opening a term is instant.
        wiki._defs._getManifest();
    });
}
