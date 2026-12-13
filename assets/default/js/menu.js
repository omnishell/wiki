import { wiki, initOnReady } from './core.js';

/* Sidebar menu and collapsible navigation tree. */
class WikiMenu {
    constructor() {
        this.nav = document.querySelector('.sidebar, .menu');
        if (!this.nav || this.nav.dataset.menuReady) return;
        this.nav.dataset.menuReady = 'true';
        
        this.details = this.nav.querySelector('details.menu-global-details');
        if (this.details) {
            const state = localStorage.getItem('wikiMenuState');
            if (state === 'open') this.details.open = true;
            if (state === 'closed') this.details.open = false;
            
            this.details.addEventListener('toggle', () => {
                localStorage.setItem('wikiMenuState', this.details.open ? 'open' : 'closed');
            });
        }

        this._bindEvents();
    }

    _getVisibleItems() {
        return Array.from(this.nav.querySelectorAll('a, summary')).filter(el => {
            let ancestor = el.tagName === 'SUMMARY' ? el.parentElement.parentElement : el.parentElement;
            while (ancestor && ancestor !== document.body) {
                if (ancestor.tagName === 'DETAILS' && !ancestor.hasAttribute('open')) {
                    return false;
                }
                ancestor = ancestor.parentElement;
            }
            return true;
        });
    }
    
    _bindEvents() {
        document.addEventListener('keydown', (e) => {
            if (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA') return;
            if (e.ctrlKey || e.metaKey || e.altKey) return;
            if (e.key.toLowerCase() === 'm') {
                e.preventDefault();
                const visibleItems = this._getVisibleItems();
                if (visibleItems.length > 0) {
                    visibleItems[0].focus();
                }
            } else if (e.key === '<' && this.details) {
                e.preventDefault();
                this.details.open = false;
                localStorage.setItem('wikiMenuState', 'closed');
            } else if (e.key === '>' && this.details) {
                e.preventDefault();
                this.details.open = true;
                localStorage.setItem('wikiMenuState', 'open');
            }
        });
        
        this.nav.addEventListener('keydown', (e) => {
            if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
                e.preventDefault();
                e.stopImmediatePropagation();
                
                const visibleItems = this._getVisibleItems();
                let currentIndex = visibleItems.indexOf(document.activeElement);
                
                if (e.key === 'ArrowUp') {
                    currentIndex = Math.max(0, currentIndex - 1);
                } else if (e.key === 'ArrowDown') {
                    currentIndex = currentIndex === -1 ? 0 : Math.min(visibleItems.length - 1, currentIndex + 1);
                }
                
                if (visibleItems[currentIndex]) {
                    visibleItems[currentIndex].focus();
                }
            }
        });
    }
}

wiki.menu = function(enabled = true) {
    if (enabled) initOnReady(() => new WikiMenu());
};
