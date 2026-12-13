import { wiki, initOnReady } from './core.js';

/* Search UI and search result rendering. */
const sharedIndexStates = new Map();

function searchIndexState(url) {
    if (!sharedIndexStates.has(url)) {
        sharedIndexStates.set(url, {
            index: {},
            loaded: 0,
            total: 0,
            ready: false,
            started: false,
            promise: null,
            listeners: new Set(),
        });
    }
    return sharedIndexStates.get(url);
}

function notifyIndex(state) {
    state.listeners.forEach((listener) => listener(state));
}
class WikiSearch {
    constructor(indexUrl, inputId, resultsId, config, isPopup = false, searchPath = '/etc/search.html') {
        this.indexUrl = indexUrl;
        this.inputEl = document.getElementById(inputId);
        this.resultsEl = document.getElementById(resultsId);
        this.isPopup = isPopup;
        this.searchPath = searchPath;
        this.index = null;
        this.configMap = {};
        this.searchPool = [];
        this.selectedIndex = -1;
        this.currentResults = [];
        if (config) {
            config.forEach(c => {
                this.configMap[c.id] = c;
                if (c.others) c.others.forEach(alias => this.configMap[alias] = c);
                if (c.id !== 'tag') this.searchPool.push(c.id);
            });
        }
    }

    _loadIndex() {
        const state = searchIndexState(this.indexUrl);
        this.indexState = state;
        if (!this.index) this.index = state.index;
        if (!state.started) {
            state.started = true;
            state.promise = fetch(this.indexUrl, { cache: 'no-cache' })
                .then(response => response.json())
                .then(async (manifest) => {
                    if (manifest && Array.isArray(manifest.shards)) {
                        state.total = manifest.shards.length;
                        const version = manifest.build || manifest.version;
                        const suffix = version ? `?v=${encodeURIComponent(version)}` : '';
                        // Only treat shards as immutable when the manifest has a
                        // content hash; older builders only expose a constant
                        // version, which must be revalidated after a rebuild.
                        const cacheMode = manifest.build ? 'force-cache' : 'default';
                        // Page and tag results are the most useful; fetch those
                        // first so the popup becomes usable as soon as possible.
                        const priority = { page: 0, tag: 1, def: 2, ref: 3 };
                        const shards = manifest.shards.slice().sort((a, b) =>
                            (priority[a.type] ?? 9) - (priority[b.type] ?? 9));
                        // Page/tag results are cheap and useful; definition and
                        // reference shards are larger, so they load afterwards
                        // during idle time while partial results are already
                        // searchable.
                        const hotTypes = new Set(['page', 'tag', 'member', 'research']);
                        const hot = shards.filter((shard) => hotTypes.has(shard.type));
                        const cold = shards.filter((shard) => !hotTypes.has(shard.type));

                        const loadShard = async (shard) => {
                            try {
                                // Shard URLs are build-versioned, so they can be
                                // served from the HTTP cache on later navigations.
                                const part = await fetch(`${shard.url}${suffix}`, { cache: cacheMode }).then(r => r.json());
                                if (part && part.type) {
                                    const bucket = state.index[part.type] || (state.index[part.type] = []);
                                    (part.items || []).forEach((item) => {
                                        if (item && typeof item === 'object' && !Object.prototype.hasOwnProperty.call(item, '_searchText')) {
                                            let text = '';
                                            for (const value of Object.values(item)) {
                                                if (value !== null && value !== undefined) text += String(value).toLowerCase() + ' ';
                                            }
                                            Object.defineProperty(item, '_searchText', { value: text, enumerable: false });
                                        }
                                        bucket.push(item);
                                    });
                                }
                            } catch (e) {
                                // A missing shard must not block the remaining results.
                            } finally {
                                state.loaded += 1;
                                notifyIndex(state);
                            }
                        };

                        await Promise.all(hot.map(loadShard));

                        const finishCold = () => Promise.all(cold.map(loadShard)).then(() => {
                            state.ready = true;
                            notifyIndex(state);
                        });
                        if (cold.length === 0) {
                            state.ready = true;
                            notifyIndex(state);
                        } else if ('requestIdleCallback' in window) {
                            requestIdleCallback(finishCold, { timeout: 1200 });
                        } else {
                            setTimeout(finishCold, 350);
                        }
                        return state.index;
                    }
                    state.index = manifest || {};
                    state.ready = true;
                    notifyIndex(state);
                    return state.index;
                })
                .catch(err => {
                    console.error('search index failed to load', err);
                    state.ready = true;
                    notifyIndex(state);
                    return null;
                });
        }
        this.indexReady = state.promise.then((index) => {
            if (index) this.index = index;
            return index;
        });
        return this.indexReady;
    }

    _scheduleRerender() {
        if (this._rerenderTimer) return;
        this._rerenderTimer = setTimeout(() => {
            this._rerenderTimer = null;
            const q = this.inputEl ? this.inputEl.value.trim() : '';
            if (!q) return;
            this.currentResults = this._search(q);
            this._render(this.currentResults);
        }, 40);
    }

    async init() {
        if (!this.inputEl || !this.resultsEl) return;
        
        this.triggerEl = document.getElementById('search-toggle');
        this.modalEl = document.getElementById('search-modal');
        
        this.indexReady = null;
        const params = new URLSearchParams(window.location.search);
        const query = params.get('q');
        const searchParam = params.get('search');
        this.openModal = () => {
            this._loadIndex();
            if (this.modalEl) {
                this.modalEl.style.display = 'flex';
                this.inputEl.focus();
            } else {
                this.inputEl.focus();
            }
        };
        this.closeModal = () => {
            if (this.modalEl) {
                this.modalEl.style.display = 'none';
                this.inputEl.value = '';
                this.resultsEl.innerHTML = '';
                this.resultsEl.style.display = 'none';
                this.currentResults = [];
                this.selectedIndex = -1;
            }
        };
        if (query && !this.isPopup) {
            this.inputEl.value = query;
            this._loadIndex().then(() => {
                this.currentResults = this._search(query);
                this._render(this.currentResults);
            });
        }
        if (searchParam && this.isPopup) {
            this.openModal();
            this.inputEl.value = searchParam;
            this._loadIndex().then(() => {
                this.currentResults = this._search(searchParam);
                this._render(this.currentResults);
            });
        }
        if (this.triggerEl) {
            this.triggerEl.addEventListener('click', (e) => {
                e.preventDefault();
                this.openModal();
            });
        }
        if (this.modalEl) {
            this.modalEl.addEventListener('click', (e) => {
                if (e.target === this.modalEl) this.closeModal();
            });
        }
        this.inputEl.addEventListener("input", (e) => {
            const q = e.target.value.trim();
            this.selectedIndex = -1;
            if (!q) {
                this.resultsEl.innerHTML = "";
                if (this.isPopup) this.resultsEl.style.display = "none";
                this.currentResults = [];
                return;
            }
            this._loadIndex().then(() => {
                if (this.inputEl.value.trim() !== q) return;
                this.currentResults = this._search(q);
                this._render(this.currentResults);
            });
        });
        if (this.isPopup) {
            this.resultsEl.addEventListener("mouseover", (e) => {
                const resultItem = e.target.closest('.search-result');
                if (resultItem) {
                    this.selectedIndex = parseInt(resultItem.getAttribute('data-index'), 10);
                    this._updateSelection();
                }
            });
        }
        this._bindEvents();
        // Warm the index after the page is interactive; results render per shard as it arrives.
        // Skip the background download on metered/slow connections: the first shard still
        // renders results as soon as the user opens the search box.
        const conn = navigator.connection;
        const metered = conn && (conn.saveData || /(^|-)2g$/.test(conn.effectiveType || ''));
        const warm = () => this._loadIndex();
        if (!metered) {
            if ('requestIdleCallback' in window) requestIdleCallback(warm, { timeout: 1500 });
            else setTimeout(warm, 600);
        }
        const state = searchIndexState(this.indexUrl);
        this.indexState = state;
        if (!this.index) this.index = state.index;
        state.listeners.add(() => this._scheduleRerender());
    }

    _bindEvents() {
        document.addEventListener('keydown', (e) => {
            if (e.key === 'Escape') {
                this.closeModal();
                return;
            }
            if (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA') return;
            if (e.ctrlKey || e.metaKey || e.altKey) return;
            if (e.key === '/') {
                e.preventDefault();
                this.openModal();
            }
        });

        this.inputEl.addEventListener('keydown', (e) => {
            if (e.key === 'ArrowDown' && this.currentResults.length > 0) {
                e.preventDefault();
                const last = Math.max(0, (this.resultLimit || this.currentResults.length) - 1);
                this.selectedIndex = Math.min(this.selectedIndex + 1, last);
                this._updateSelection();
            } else if (e.key === 'ArrowUp' && this.currentResults.length > 0) {
                e.preventDefault();
                this.selectedIndex = Math.max(this.selectedIndex - 1, -1);
                this._updateSelection();
            } else if (e.key === 'Enter') {
                e.preventDefault();
                if (this.selectedIndex >= 0) {
                    const links = this.resultsEl.querySelectorAll('a');
                    if (links[this.selectedIndex]) links[this.selectedIndex].click();
                }
            }
        });
    }
    
    _updateSelection() {
        const selector = this.isPopup ? '.search-result' : 'li';
        const items = this.resultsEl.querySelectorAll(selector);
        items.forEach((item, idx) => {
            if (idx === this.selectedIndex) {
                item.classList.add('selected');
                item.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
            } else {
                item.classList.remove('selected');
            }
        });
    }

    _parseQuery(query) {
        const parts = query.split(':').map(s => s.trim());
        const prefix = parts[0].toLowerCase();
        if (prefix === 'tag' && parts.length >= 2) return { isTagSearch: true, searchStr: parts.slice(1).join(':').toLowerCase() };
        const conf = this.configMap[prefix];
        if (parts.length >= 3 && conf) return { conf, attr: parts[1].toLowerCase(), searchStr: parts.slice(2).join(':').toLowerCase() };
        if (parts.length >= 2 && conf) return { conf, attr: null, searchStr: parts.slice(1).join(':').toLowerCase() };
        return { conf: null, attr: null, searchStr: query.toLowerCase() };
    }

    _search(query) {
        if (!this.index) return [];
        const parsed = this._parseQuery(query);
        const results = [];
        if (parsed.isTagSearch) {
            const pageConf = this.configMap['page'];
            if (!pageConf || !this.index['page']) return results;
            this.index['page'].forEach(item => {
                if (item['globals.tags']) {
                    const tags = item['globals.tags'].split(',').map(t => t.trim().toLowerCase());
                    if (tags.some(t => t.includes(parsed.searchStr) || parsed.searchStr.includes(t))) results.push({ conf: pageConf, item });
                }
            });
            return results;
        }
        const { conf, attr, searchStr } = parsed;
        const kindsToSearch = conf ? [conf.id] : this.searchPool;
        kindsToSearch.forEach(k => {
            if (!this.index[k]) return;
            const currentConf = this.configMap[k];
            this.index[k].forEach(item => {
                if (attr) {
                    if (item[attr] && String(item[attr]).toLowerCase().includes(searchStr)) results.push({ conf: currentConf, item });
                } else if (item._searchText && item._searchText.includes(searchStr)) {
                    results.push({ conf: currentConf, item });
                }
            });
        });
        return results;
    }

    _render(results) {
        if (results.length === 0) {
            if (this.indexState && !this.indexState.ready) {
                if (this.isPopup) this.resultsEl.style.display = 'none';
                else this.resultsEl.innerHTML = '';
                return;
            }
            if (this.isPopup) {
                this.resultsEl.innerHTML = "<div class=\"search-result\"><p>No results found.</p></div>";
                this.resultsEl.style.display = "block";
            } else {
                this.resultsEl.innerHTML = "<p>No results found.</p>";
            }
            return;
        }                 
        
        const limit = this.isPopup ? 80 : 300;
        this.resultLimit = Math.min(results.length, limit);
        const shown = results.length > limit ? results.slice(0, limit) : results;
        if (this.isPopup) {
            this.resultsEl.innerHTML = shown.map((r, idx) => {
                let title = r.item[r.conf.titleKey] || r.item.term || r.conf.fallback;
                if (r.item.__context__) title = `${r.item.__context__}.${title}`;
                else if (r.item.context) title = `${r.item.context}.${title}`;
                const link = r.item.url || '#';
                return `<div class="search-result" data-index="${idx}"><span class="search-result-kind">[${r.conf.id}]</span> <a href="${link}">${title}</a></div>`;
            }).join('');
            this.resultsEl.style.display = "block";
        } else {
            this.resultsEl.innerHTML = '<ul class="search-results-list">' + shown.map((r, idx) => {
                let title = r.item[r.conf.titleKey] || r.item.term || r.conf.fallback;
                if (r.item.__context__) title = `${r.item.__context__}.${title}`;
                else if (r.item.context) title = `${r.item.context}.${title}`;
                const link = r.item.url || '#';
                return `<li><span class="search-result-kind">[${r.conf.id}]</span> <a href="${link}">${title}</a></li>`;
            }).join('') + '</ul>' +
                (results.length > limit ? `<p class="search-more">Showing ${limit} of ${results.length} results.</p>` : '');
        }
    }
}

wiki.search = function(enabled = true, path = '/etc/search.html') {
    if (enabled) initOnReady(() => {
        const config = typeof SEARCH_CONFIG !== 'undefined' ? SEARCH_CONFIG : [];
        const popupSearch = new WikiSearch('/index.json', 'search-input', 'search-results', config, true, path);
        popupSearch.init();
        const pageSearch = new WikiSearch('/index.json', 'search-page-input', 'search-page-results', config, false, path);
        pageSearch.init();
    });
};
