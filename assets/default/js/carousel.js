import { wiki, initOnReady } from './core.js';

/* Carousel block behaviour. */
class WikiCarousel {
    constructor() {
        this.carousels = document.querySelectorAll('.block-carousel');
        if (this.carousels.length === 0) return; 
        this._bindEvents();
    }

    _bindEvents() {
        this.carousels.forEach(carousel => {
            const wrapper = carousel.querySelector('.carousel-wrapper');
            const btnPrev = carousel.querySelector('.carousel-btn-prev');
            const btnNext = carousel.querySelector('.carousel-btn-next');
            const slidesContainer = carousel.querySelector('.block-carousel-slides');
            const slides = Array.from(carousel.querySelectorAll('.block-carousel-slide'));
            const dotsContainer = carousel.querySelector('.carousel-dots');
            let dots = Array.from(carousel.querySelectorAll('.carousel-dot'));

            if (!slides.length || !slidesContainer) return;

            if (wrapper) {
                wrapper.style.justifyContent = 'center';
            }
            slidesContainer.style.display = 'flex';
            slidesContainer.style.flexWrap = 'nowrap';
            slidesContainer.style.overflow = 'hidden';
            slidesContainer.style.flex = '0 1 auto'; 

            const attr = carousel.getAttribute('data-items') || "2";
            const isResponsive = attr.includes('<=');
            const maxItems = parseInt(attr.replace(/[^\d]/g, ''), 10) || 1; 

            const getItemsPerView = () => {
                if (!isResponsive) return maxItems;
                const width = window.innerWidth;
                if (width <= 769) return 1;
                if (width <= 1025) return Math.min(2, maxItems);
                return maxItems;
            };

            let itemsPerView = getItemsPerView();
            let currentStartIndex = 0;

            const checkPaginationVisibility = () => {
                const needsPagination = slides.length > itemsPerView;
                if (btnPrev) btnPrev.style.display = needsPagination ? '' : 'none';
                if (btnNext) btnNext.style.display = needsPagination ? '' : 'none';
                if (dotsContainer) dotsContainer.style.display = needsPagination ? 'flex' : 'none';
            };

            const rebuildDots = () => {
                if (!dotsContainer) return;
                dotsContainer.innerHTML = '';
                const dotsCount = Math.ceil(slides.length / itemsPerView);
                
                for (let j = 0; j < dotsCount; j++) {
                    const dot = document.createElement('button');
                    dot.className = 'carousel-dot';
                    dot.setAttribute('data-index', j);
                    
                    if (j === Math.floor(currentStartIndex / itemsPerView)) {
                        dot.classList.add('active');
                    }
                    
                    dot.addEventListener('click', (e) => {
                        e.preventDefault();
                        showSlide(j * itemsPerView);
                    });
                    dotsContainer.appendChild(dot);
                }
                dots = Array.from(dotsContainer.querySelectorAll('.carousel-dot'));
            };

            const updateDots = (index) => {
                if (!dots.length) return;
                let dotIndex = Math.floor(index / itemsPerView);
                if (dotIndex >= dots.length) dotIndex = Math.max(0, dots.length - 1);
                
                dots.forEach((dot, i) => {
                    if (i === dotIndex) dot.classList.add('active');
                    else dot.classList.remove('active');
                });
            };

            const showSlide = (startIndex) => {
                slides.forEach(slide => {
                    slide.style.display = 'none';
                    slide.style.order = '';
                    slide.style.flex = '';
                    slide.style.minWidth = '';
                    
                    const card = slide.querySelector('.block-card');
                    if (card) card.style.maxWidth = '';
                });
                
                const actualItems = Math.min(itemsPerView, slides.length);
                
                for (let i = 0; i < actualItems; i++) { 
                    let slideIndex = (startIndex + i) % slides.length;
                    if (slideIndex < 0) slideIndex += slides.length; 
                    
                    slides[slideIndex].style.order = i;
                    slides[slideIndex].style.display = ''; 
                    slides[slideIndex].style.flex = '0 1 auto'; 
                    
                    slides[slideIndex].style.minWidth = '0';
                    const card = slides[slideIndex].querySelector('.block-card');
                    if (card) card.style.maxWidth = '100%';
                }
                
                currentStartIndex = startIndex;
                updateDots(startIndex);
            };

            const shiftSlide = (direction) => {
                let nextIndex = (currentStartIndex + direction) % slides.length;
                if (nextIndex < 0) {
                    nextIndex += slides.length;
                }
                showSlide(nextIndex);
            };

            if (btnPrev) btnPrev.addEventListener('click', (e) => { e.preventDefault(); shiftSlide(-1); });
            if (btnNext) btnNext.addEventListener('click', (e) => { e.preventDefault(); shiftSlide(1); });

            checkPaginationVisibility();
            rebuildDots();
            showSlide(0);

            window.addEventListener('resize', () => {
                const newItemsPerView = getItemsPerView();
                if (newItemsPerView !== itemsPerView) {
                    itemsPerView = newItemsPerView;
                    checkPaginationVisibility();
                    rebuildDots();
                    showSlide(Math.floor(currentStartIndex / itemsPerView) * itemsPerView);
                }
            });
        });
    }
}

wiki.carousel = function(enabled = true) {
    if (enabled) initOnReady(() => new WikiCarousel());
};
