import { wiki, initOnReady } from './core.js';

/* Breadcrumb navigation. */
class WikiBreadcrumb {
    constructor() {
        this.nav = document.querySelector('breadcrumb');
        if (!this.nav || this.nav.dataset.breadcrumbReady) return;
        this.nav.dataset.breadcrumbReady = 'true';
        this._bindEvents();
    }

    _getItems() {
        return Array.from(this.nav.querySelectorAll('a'));
    }

    _bindEvents() {
        document.addEventListener('keydown', (e) => {
            if (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA') return;
            if (e.key.toLowerCase() === 'b' && !e.ctrlKey && !e.metaKey && !e.altKey) {
                e.preventDefault();
                const items = this._getItems();
                if (items.length > 0) {
                    items[items.length - 1].focus();
                }
            }
        });

        this.nav.addEventListener('keydown', (e) => {
            if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
                e.preventDefault();
                e.stopImmediatePropagation();
                
                const items = this._getItems();
                let currentIndex = items.indexOf(document.activeElement);
                
                if (e.key === 'ArrowLeft') {
                    currentIndex = Math.max(0, currentIndex - 1);
                } else if (e.key === 'ArrowRight') {
                    currentIndex = currentIndex === -1 ? 0 : Math.min(items.length - 1, currentIndex + 1);
                }
                
                if (items[currentIndex]) {
                    items[currentIndex].focus();
                }
            }
        });
    }
}

wiki.breadcrumb = function(enabled = true) {
    if (enabled) initOnReady(() => new WikiBreadcrumb());
};
