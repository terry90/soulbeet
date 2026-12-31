const root = document.getElementById(id);
const page = root?.closest("main");
if (!page) return;
const look = () => {
  const part = root.querySelector(":scope > [data-part]:not([hidden])");
  return {
    part: part?.dataset.part,
    open: Number(part?.dataset.page ?? 0),
    isBack: part?.hasAttribute("data-back"),
    row: part?.querySelector("[role=listitem], .grid > button"),
  };
};
const tops = {};
let now = look();
const key = () => `${now.part} ${now.open}`;
/** The page stays as long as this place needs, also once what stood below its rows is gone. */
const hold = (top) => {
  const above = root.getBoundingClientRect().top - page.getBoundingClientRect().top + page.scrollTop;
  root.style.minHeight = top === null ? "" : `${top + page.clientHeight - above}px`;
};
const isHeld = () => root.style.minHeight !== "";
const go = (top) => {
  page.scrollTop = top;
  tops[key()] = page.scrollTop;
};
const note = () => {
  if (!root.isConnected) return page.removeEventListener("scroll", note);
  const { part, open } = look();
  if (part !== now.part || open !== now.open) return;
  tops[key()] = page.scrollTop;
  if (isHeld()) hold(page.scrollTop);
};
page.addEventListener("scroll", note, { passive: true });
// Before the page is drawn, so that no other place is seen.
const watch = new MutationObserver(() => {
  const last = now;
  now = look();
  if (now.part !== last.part || now.open !== last.open) {
    hold(null);
    const isBack = now.open < last.open && (now.open > 0 || now.isBack);
    return go((now.part !== last.part || isBack) ? tops[key()] ?? 0 : 0);
  }
  const top = tops[key()] ?? 0;
  if (!last.row?.isConnected) {
    if (isHeld()) hold(null);
  } else if (page.scrollTop < top && page.scrollTop + page.clientHeight >= page.scrollHeight - 1) {
    hold(top);
    go(top);
  }
});
watch.observe(root, { childList: true, subtree: true, attributeFilter: ["hidden", "data-page"] });
