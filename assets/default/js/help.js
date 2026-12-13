import { wiki, initOnReady } from './core.js';

/* Help panel. */
class WikiHelp {
    constructor() {
        this.toggle = document.getElementById('help-toggle');
        if (!this.toggle || this.toggle.dataset.ready) return;

        this.popover = document.getElementById('help-modal');
        
        if (!this.popover) return;
        
        this.toggle.dataset.ready = 'true';

        this._bindEvents();
    }

    get isOpen() {
        return this.popover.style.display !== 'none';
    }

    _open() {
        this.popover.style.display = 'flex';
        this.toggle.setAttribute('aria-expanded', 'true');
    }

    _close(refocus) {
        this.popover.style.display = 'none';
        this.toggle.setAttribute('aria-expanded', 'false');
        if (refocus) this.toggle.focus();
    }

    _bindEvents() {
        this.toggle.addEventListener('click', (e) => {
            e.preventDefault();
            if (!this.isOpen) this._open();
            else this._close(false);
        });
        
        document.addEventListener('keydown', (e) => {
            if (e.key === 'Escape' && this.isOpen) {
                e.preventDefault();
                this._close(true);
                return;
            }
            if (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA') return;
            if (e.ctrlKey || e.metaKey || e.altKey) return;
            if (e.key === '?') {
                e.preventDefault();
                if (!this.isOpen) this._open();
                else this._close(true);
            }
        });
        
        this.popover.addEventListener('click', (e) => {
            if (e.target === this.popover) this._close(false);
        });
        
        const handleFocusOut = (e) => {
            if (this.isOpen && e.relatedTarget && !this.toggle.contains(e.relatedTarget) && !this.popover.contains(e.relatedTarget)) {
                this._close(false);
            }
        };
        this.toggle.addEventListener('focusout', handleFocusOut);
        this.popover.addEventListener('focusout', handleFocusOut);
    }
}

wiki.help = function(enabled = true) {
    if (enabled) initOnReady(() => new WikiHelp());
};
