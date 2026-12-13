import { wiki, initOnReady } from './core.js';

/* Lazy highlight.js and language loader. */
wiki.highlight = function(enabled = true, numbered = true) {
    if (!enabled) return;
    
    wiki.highlight._requestedLangs = wiki.highlight._requestedLangs || new Set();
    const url = new URL('./highlight.js', import.meta.url).href;
    
    import(url).then((module) => {
        if (!window.hljs && module) {
            window.hljs = module.default || module.hljs || module;
        }
        if (typeof window.hljs !== 'undefined' && typeof window.hljs.highlightElement === 'function') {
            initOnReady(() => {
                document.querySelectorAll('pre code').forEach((block) => {
                    if (block.classList.contains('nohighlight') || block.classList.contains('no-highlight')) return;
                    const match = block.className.match(/\blang(?:uage)?-([\w-]+)\b/i);
                    const lang = match ? match[1] : block.className.split(/\s+/).find(c => c && c !== 'hljs' && c !== 'line-numbers');
                    if (lang && !window.hljs.getLanguage(lang)) {
                        if (!wiki.highlight._requestedLangs.has(lang)) {
                            wiki.highlight._requestedLangs.add(lang);
                            wiki.highlight.add(lang);
                        }
                        return;
                    }
                    if (block.dataset.highlighted === 'yes') return;
                    window.hljs.highlightElement(block);
                    
                    if (numbered && typeof window.hljs.lineNumbersBlock === 'function' && block.classList.contains('line-numbers')) {
                        window.hljs.lineNumbersBlock(block);
                    }
                });
            });
        } else {
            console.warn("wiki.highlight: hljs library is not available even after importing highlight.js.");
        }
    }).catch((err) => {
        console.error(`wiki.highlight: Failed to load highlight.js from ${url}`, err);
    });
};


wiki.highlight.add = function(lang) {
    wiki.highlight._requestedLangs = wiki.highlight._requestedLangs || new Set();
    wiki.highlight._requestedLangs.add(lang);

    const url = new URL(`./langs/${lang}.js`, import.meta.url).href;

    import(url).then(() => {
        if (typeof window.hljs !== 'undefined' && typeof window.hljs.highlightElement === 'function') {
            const blocks = document.querySelectorAll(`code.language-${lang}:not([data-highlighted="yes"]), code.${lang}:not([data-highlighted="yes"])`);
            blocks.forEach((block) => {
                window.hljs.highlightElement(block);
                if (typeof window.hljs.lineNumbersBlock === 'function' && block.classList.contains('line-numbers')) {
                    window.hljs.lineNumbersBlock(block);
                }
            });
        }
    }).catch((err) => {
        console.error(`wiki.highlight.add: Failed to load language parser for '${lang}' at ${url}`, err);
    });
};
