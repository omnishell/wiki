(function () {
    'use strict';

    if (!window || !document) return;

    class PagedList {
        constructor(el) {
            this.el = el;
            this.manifestUrl = el.dataset.listSrc;
            this.pageSize = parseInt(el.dataset.pageSize || '200', 10) || 200;
            this.ul = el.querySelector('ul');
            this.page = 1;
            this.chunks = new Map();
            this.token = 0;
            this.manifest = null;
            this.load();
        }

        async _json(url) {
            const response = await fetch(url);
            if (!response.ok) throw new Error('failed to load ' + url);
            return response.json();
        }

        async _loadChunk(index) {
            if (this.chunks.has(index)) return this.chunks.get(index);
            const promise = this._json(this.manifest.chunks[index].url)
                .then(function (data) { return data.items || []; });
            this.chunks.set(index, promise);
            try {
                return await promise;
            } catch (err) {
                this.chunks.delete(index);
                throw err;
            }
        }

        async load() {
            try {
                this.manifest = await this._json(this.manifestUrl);
                const total = this.manifest.count || 0;
                const pages = Math.max(1, Math.ceil(total / this.pageSize));
                this.page = Math.min(this.page, pages);
                this.renderPager(pages);
                await this.renderPage();
            } catch (err) {
                this.ul.innerHTML = '<li class="list-error">Unable to load listing.</li>';
                console.error(err);
            }
        }

        _offsets() {
            const offsets = [];
            let acc = 0;
            for (const chunk of this.manifest.chunks) {
                offsets.push(acc);
                acc += chunk.count;
            }
            return offsets;
        }

        async renderPage() {
            const token = ++this.token;
            const total = this.manifest.count || 0;
            const start = (this.page - 1) * this.pageSize;
            const end = Math.min(total, start + this.pageSize);
            const offsets = this._offsets();
            const needed = [];
            for (let i = 0; i < this.manifest.chunks.length; i++) {
                const chunkStart = offsets[i];
                const chunkEnd = chunkStart + this.manifest.chunks[i].count;
                if (chunkEnd > start && chunkStart < end) needed.push(i);
            }

            const loaded = await Promise.all(needed.map((i) => this._loadChunk(i)));
            if (token !== this.token) return;

            const items = [];
            needed.forEach((index, pos) => {
                const chunkStart = offsets[index];
                const chunkItems = loaded[pos];
                const from = Math.max(0, start - chunkStart);
                const to = Math.min(chunkItems.length, end - chunkStart);
                for (let i = from; i < to; i++) items.push(chunkItems[i]);
            });

            this.ul.innerHTML = items.join('');
            this.updatePager();
        }

        goTo(page) {
            const total = this.manifest ? this.manifest.count || 0 : 0;
            const pages = Math.max(1, Math.ceil(total / this.pageSize));
            this.page = Math.min(Math.max(1, page), pages);
            this.renderPage().catch((err) => {
                this.ul.innerHTML = '<li class="list-error">Unable to load listing page.</li>';
                console.error(err);
            });
        }

        renderPager(pages) {
            let nav = this.el.querySelector('.list-pagination');
            if (!nav) {
                nav = document.createElement('nav');
                nav.className = 'list-pagination';
                nav.innerHTML =
                    '<button type="button" class="list-page-prev" aria-label="Previous page">&larr;</button>' +
                    '<span class="list-page-status" aria-live="polite"></span>' +
                    '<button type="button" class="list-page-next" aria-label="Next page">&rarr;</button>';
                this.el.appendChild(nav);
                nav.querySelector('.list-page-prev').addEventListener('click', () => this.goTo(this.page - 1));
                nav.querySelector('.list-page-next').addEventListener('click', () => this.goTo(this.page + 1));
            }
            nav.style.display = pages > 1 ? '' : 'none';
            this.pager = nav;
            this.updatePager();
        }

        updatePager() {
            if (!this.pager) return;
            const total = this.manifest ? this.manifest.count || 0 : 0;
            const pages = Math.max(1, Math.ceil(total / this.pageSize));
            this.pager.querySelector('.list-page-status').textContent = 'Page ' + this.page + ' of ' + pages;
            this.pager.querySelector('.list-page-prev').disabled = this.page <= 1;
            this.pager.querySelector('.list-page-next').disabled = this.page >= pages;
        }
    }

    function init() {
        document.querySelectorAll('list[data-list-src]').forEach(function (el) {
            if (!el.__pagedList) el.__pagedList = new PagedList(el);
        });
    }

    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', init, { once: true });
    } else {
        init();
    }
})();
