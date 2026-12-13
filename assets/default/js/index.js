import { wiki, initOnReady } from './core.js';
import './highlight-loader.js';
import './breadcrumb.js';
import './featured.js';
import './menu.js';
import './carousel.js';
import './search.js';
import './defs.js';
import './refs.js';
import './settings.js';
import './help.js';

wiki.full = function(enabled = true, search_path = '/etc/search.html') {
    if (!enabled) return;
    wiki.highlight(true, true);
    wiki.breadcrumb(true);
    wiki.featured(true);
    wiki.menu(true);
    wiki.carousel(true);
    wiki.search(true, search_path);
    wiki.defs(true);
    wiki.refs(true);
    wiki.settings(true);
    wiki.help(true);
};

initOnReady(() => {
    if (typeof wiki.full === 'function') {
        wiki.full(true);
    }
});
