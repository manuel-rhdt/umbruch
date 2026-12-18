// Turns the comparison page into a book: one specimen at a time, with a pager (previous, a list
// of every specimen, next), the arrow keys and horizontal swipes to turn the pages. The fragment
// names the page that is open (`compare.html#math-roots`); a chapter (`#math`) opens its first.
// Without this script the page shows every specimen one after the other.
(() => {
  const book = document.querySelector(".book");
  const pager = book.querySelector(".pager");
  const list = pager.querySelector(".pager-list");
  const prev = pager.querySelector(".pager-prev");
  const next = pager.querySelector(".pager-next");
  const count = pager.querySelector(".pager-count");
  const bar = pager.querySelector(".pager-progress span");
  const status = pager.querySelector(".pager-status");
  const tabs = [...book.querySelectorAll(".chapters a")];
  const specimens = [...book.querySelectorAll(".specimen")];
  const ids = specimens.map((specimen) => specimen.id);
  let current = -1;

  // The page that a fragment names: a specimen, the first specimen of a chapter, or none (-1).
  function indexOf(hash) {
    const id = decodeURIComponent(hash.replace(/^#/, ""));
    const index = ids.indexOf(id);
    if (index >= 0) return index;
    const chapter = document.getElementById(id);
    if (chapter && chapter.classList.contains("chapter")) {
      return ids.indexOf(chapter.querySelector(".specimen").id);
    }
    return -1;
  }

  function show(index, { focus = false, scroll = true } = {}) {
    index = Math.max(0, Math.min(specimens.length - 1, index));
    if (index === current) return;
    current = index;
    const specimen = specimens[index];
    const chapter = specimen.closest(".chapter");
    for (const element of book.querySelectorAll(".chapter, .specimen")) {
      element.classList.toggle("current", element === specimen || element === chapter);
    }
    for (const tab of tabs) {
      if (tab.dataset.chapter === chapter.id) tab.setAttribute("aria-current", "true");
      else tab.removeAttribute("aria-current");
    }
    list.value = specimen.id;
    prev.disabled = index === 0;
    next.disabled = index === specimens.length - 1;
    count.textContent = `${index + 1} / ${specimens.length}`;
    bar.style.width = `${((index + 1) / specimens.length) * 100}%`;
    const title = specimen.querySelector("h3").lastChild.textContent.trim();
    const chapterTitle = chapter.querySelector("h2").textContent;
    status.textContent = `${chapterTitle}: ${title}, ${index + 1} of ${specimens.length}`;
    document.title = `${title} · Compare · Umbruch`;
    if (location.hash !== `#${specimen.id}`) history.replaceState(null, "", `#${specimen.id}`);
    // Fetch the proofs of the neighbouring pages now, so that turning to them shows them at once.
    for (const neighbour of [specimens[index - 1], specimens[index + 1]]) {
      neighbour?.querySelectorAll("img[loading=lazy]").forEach((img) => { img.loading = "eager"; });
    }
    if (scroll) {
      // Turn to the top of the page if the reader had scrolled past it.
      const top = book.getBoundingClientRect().top + window.scrollY;
      if (window.scrollY > top) window.scrollTo(0, top);
    }
    if (focus) specimen.querySelector("h3").focus({ preventScroll: true });
  }

  book.classList.add("paged");
  pager.hidden = false;
  show(Math.max(0, indexOf(location.hash)), { scroll: false });

  prev.addEventListener("click", () => show(current - 1));
  next.addEventListener("click", () => show(current + 1));
  list.addEventListener("change", () => show(ids.indexOf(list.value)));
  window.addEventListener("hashchange", () => {
    const index = indexOf(location.hash);
    if (index >= 0) show(index);
  });

  // Links to a specimen or a chapter (the chapter tabs, the previous and next links) turn the page.
  book.addEventListener("click", (event) => {
    const link = event.target.closest('a[href^="#"]');
    if (!link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const index = indexOf(link.getAttribute("href"));
    if (index < 0) return;
    event.preventDefault();
    show(index, { focus: Boolean(link.closest(".turn")) });
  });

  document.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.target.closest("input, select, textarea, [contenteditable]")) return;
    if (event.key === "ArrowLeft" && current > 0) show(current - 1);
    else if (event.key === "ArrowRight" && current < specimens.length - 1) show(current + 1);
    else return;
    event.preventDefault();
  });

  // A quick horizontal swipe with one finger turns the page; not while the page is zoomed in, when
  // a swipe pans, and not from the edges of the screen, where the browser has gestures of its own.
  let touch = null;
  book.addEventListener("touchstart", (event) => {
    const point = event.touches[0];
    const edge = 24;
    const zoomed = window.visualViewport && window.visualViewport.scale > 1.01;
    touch = event.touches.length === 1 && !zoomed && point.clientX > edge
      && point.clientX < window.innerWidth - edge
      ? { x: point.clientX, y: point.clientY, time: event.timeStamp } : null;
  }, { passive: true });
  book.addEventListener("touchend", (event) => {
    if (!touch || event.touches.length) return;
    const point = event.changedTouches[0];
    const dx = point.clientX - touch.x;
    const dy = point.clientY - touch.y;
    const quick = event.timeStamp - touch.time < 600;
    touch = null;
    if (!quick || Math.abs(dx) < 70 || Math.abs(dx) < 2 * Math.abs(dy)) return;
    if (event.target.closest("select")) return;
    show(current + (dx < 0 ? 1 : -1));
  }, { passive: true });
})();
