/* Shared wiki namespace and DOM-ready helper. */

export const wiki = window.wiki = window.wiki || {};

export function initOnReady(initFn) {
    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', initFn);
    } else {
        initFn();
    }
}
