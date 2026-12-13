import { wiki, initOnReady } from './core.js';

/* Theme, layout, typography and settings panel. */
export const lemmaSettings = window.lemmaSettings = {
    "content-align": ["left", "center", "right"],
    "content-width": ["default", "narrow", "wide", "full"],
    "title-font-size": ["default", "small", "large", "xlarge"],
    "title-font-family": ["sans", "mono"],
    "text-font-size": ["default", "small", "large", "xlarge"],
    "text-font-family": ["mono", "sans"],
};
for (const [name, values] of Object.entries(lemmaSettings)) {
    let value = null;
    try { value = localStorage.getItem("lemma." + name); } catch (e) {}
    document.documentElement.setAttribute("data-" + name, values.includes(value) ? value : values[0]);
}

(function(){
    const scriptTag = document.getElementById('lemma-themes-data');
    if (!scriptTag) return;
    try {
        const data = JSON.parse(scriptTag.textContent);
        let saved = localStorage.getItem('lemma.theme') || Object.keys(data.themes)[0];
        if (data.themes[saved]) {
            data.args.forEach(arg => {
                if (data.themes[saved][arg]) document.documentElement.style.setProperty(arg, data.themes[saved][arg]);
            });
        }
    } catch(e) {}
})();

class WikiSettings {
    constructor() {
        this.toggle = document.getElementById('settings-toggle');
        if (!this.toggle || this.toggle.dataset.ready) return;
        this.popover = document.getElementById('settings-modal');
        
        if (!this.popover) return;
        
        this.toggle.dataset.ready = 'true';
        this.rows = Array.from(this.popover.querySelectorAll('.settings-row'));
        
        this.rows.forEach((row) => {
            if (row.dataset.setting === 'theme') {
                this._initTheme(row);
            } else if (row.querySelector('select')) {
                this._initSelect(row);
            } else {
                this._syncRow(row, document.documentElement.getAttribute('data-' + row.dataset.setting));
            }
        });
        
        this._bindEvents();
    }
    
    get isOpen() {
        return this.popover.style.display !== 'none';
    }
    
    _radios(row) {
        return Array.from(row.querySelectorAll('[role="radio"]'));
    }
    
    _values(row) {
        const select = row.querySelector('select');
        if (select && select.options.length) {
            return Array.from(select.options).map((option) => option.value);
        }
        return (lemmaSettings || {})[row.dataset.setting] || [];
    }
    
    _syncRow(row, value) {
        const values = this._values(row);
        const target = values.includes(value) ? value : values[0];
        const select = row.querySelector('select');
        if (select) {
            select.value = target;
            return;
        }
        const radios = this._radios(row);
        if (!radios.length) return;
        const current = radios.find((radio) => radio.dataset.value === target) || radios[0];
        radios.forEach((radio) => {
            const checked = radio === current;
            radio.setAttribute('aria-checked', String(checked));
            radio.tabIndex = checked ? 0 : -1;
        });
    }

    _initSelect(row) {
        const select = row.querySelector('select');
        this._syncRow(row, document.documentElement.getAttribute('data-' + row.dataset.setting));
        select.addEventListener('change', () => this._apply(row, select.value));
        select.addEventListener('blur', (e) => {
            e.target.dataset.open = 'false';
        });
        select.addEventListener('mousedown', (e) => {
            e.target.dataset.open = 'true';
        });
    }

    _apply(row, value) {
        const name = row.dataset.setting;
        if (!this._values(row).includes(value)) return;
        document.documentElement.setAttribute('data-' + name, value);
        try { localStorage.setItem('lemma.' + name, value); } catch (e) {}
        this._syncRow(row, value);
    }

    _initTheme(row) {
        const themeScript = document.getElementById('lemma-themes-data');
        const themeSelect = document.getElementById('lemma-theme-select');
        if (!themeSelect) return;
        
        const populate = (data) => {
            this.themeData = data;
            const themeNames = Object.keys(data.themes);
            let savedTheme = localStorage.getItem('lemma.theme');
            if (!themeNames.includes(savedTheme)) savedTheme = themeNames[0];
            themeNames.forEach(t => {
                const opt = document.createElement('option');
                opt.value = t;
                opt.textContent = t;
                if (t === savedTheme) opt.selected = true;
                themeSelect.appendChild(opt);
            });
            themeSelect.addEventListener('change', (e) => {
                const val = e.target.value;
                try { localStorage.setItem('lemma.theme', val); } catch (err) {}
                const theme = data.themes[val];
                const args = data.args || [];
                args.forEach(arg => {
                    if (theme[arg]) document.documentElement.style.setProperty(arg, theme[arg]);
                });
            });
            themeSelect.addEventListener('blur', (e) => {
                e.target.dataset.open = 'false';
            });
            themeSelect.addEventListener('mousedown', (e) => {
                e.target.dataset.open = 'true';
            });
        };

        if (themeScript) {
            try { populate(JSON.parse(themeScript.textContent)); } catch(e) {}
        } else if (themeSelect.dataset.path) {
            fetch(themeSelect.dataset.path)
                .then(r => r.json())
                .then(data => populate(data))
                .catch(() => {});
        }
    }
    
    _open() {
        this.popover.style.display = 'flex';
        this.toggle.setAttribute('aria-expanded', 'true');
        const checked = this.popover.querySelector('[role="radio"][aria-checked="true"], select');
        if (checked) checked.focus();
    }
    
    _close(refocus) {
        this.popover.style.display = 'none';
        this.toggle.setAttribute('aria-expanded', 'false');
        if (refocus) this.toggle.focus();
    }
    
    _select(row, radio) {
        this._apply(row, radio.dataset.value);
        radio.focus();
    }
    
    _bindEvents() {
        this.toggle.addEventListener('click', (e) => {
            e.preventDefault();
            if (!this.isOpen) this._open();
            else this._close(false);
        });
        
        document.addEventListener('keydown', (e) => {
            if (e.key === 'Escape' && this.isOpen) {
                if (document.activeElement.tagName === 'SELECT' && document.activeElement.dataset.open === 'true') {
                    e.preventDefault();
                    document.activeElement.dataset.open = 'false';
                    return;
                }
                e.preventDefault();
                this._close(true);
                return;
            }
            if (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA') return;
            if (e.key.toLowerCase() === 'c' && !e.ctrlKey && !e.metaKey && !e.altKey) {
                e.preventDefault();
                if (!this.isOpen) this._open();
                else this._close(true);
            }
        });
        
        this.popover.addEventListener('click', (e) => {
            if (e.target === this.popover) this._close(false);
        });

        this.popover.addEventListener('keydown', (e) => {
            const isSelect = e.target.tagName === 'SELECT';

            if (isSelect) {
                if (e.key === 'Enter' || e.key === ' ') {
                    if (e.target.dataset.open !== 'true') {
                        e.preventDefault();
                        e.target.dataset.open = 'true';
                        try { e.target.showPicker(); } catch (err) {}
                        return;
                    } else {
                        e.target.dataset.open = 'false';
                        return;
                    }
                }
                if (e.target.dataset.open === 'true') {
                    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') return; 
                }
            }

            if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
                const currentRow = e.target.closest('.settings-row');
                if (!currentRow) return;
                
                const rowIndex = this.rows.indexOf(currentRow);
                if (rowIndex === -1) return;

                let nextIndex = rowIndex;
                if (e.key === 'ArrowUp') nextIndex = Math.max(0, rowIndex - 1);
                else if (e.key === 'ArrowDown') nextIndex = Math.min(this.rows.length - 1, rowIndex + 1);

                if (nextIndex !== rowIndex) {
                    e.preventDefault();
                    const nextRow = this.rows[nextIndex];
                    const focusTarget = nextRow.querySelector('[role="radio"][aria-checked="true"], select');
                    if (focusTarget) focusTarget.focus();
                } else if (isSelect) {
                    e.preventDefault();
                }
            }
        });
        
        const handleFocusOut = (e) => {
            if (this.isOpen && e.relatedTarget && !this.toggle.contains(e.relatedTarget) && !this.popover.contains(e.relatedTarget)) {
                this._close(false);
            }
        };
        this.toggle.addEventListener('focusout', handleFocusOut);
        this.popover.addEventListener('focusout', handleFocusOut);
        
        this.rows.forEach((row) => {
            const radios = this._radios(row);
            if (!radios.length) return; 
            radios.forEach((radio, idx) => {
                radio.addEventListener('click', () => this._select(row, radio));
                radio.addEventListener('keydown', (e) => {
                    let target = null;
                    if (e.key === 'ArrowLeft') target = radios[Math.max(0, idx - 1)];
                    else if (e.key === 'ArrowRight') target = radios[Math.min(radios.length - 1, idx + 1)];
                    else if (e.key === 'Home') target = radios[0];
                    else if (e.key === 'End') target = radios[radios.length - 1];
                    if (!target) return;
                    e.preventDefault();
                    this._select(row, target);
                });
            });
        });
    }
}

wiki.settings = function(enabled = true) {
    if (enabled) initOnReady(() => new WikiSettings());
};
