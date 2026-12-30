const root = document.getElementById(id);
const page = root?.closest("main");
if (!page) return;
const shown = () => root.querySelector(":scope > [data-part]:not([hidden])")?.dataset.part;
const tops = {};
let now = shown();
const note = () => {
  if (!root.isConnected) return page.removeEventListener("scroll", note);
  if (shown() === now) tops[now] = page.scrollTop;
};
page.addEventListener("scroll", note, { passive: true });
// Before the page is drawn, so that no other place is seen.
const watch = new MutationObserver(() => {
  const next = shown();
  if (next === now) return;
  now = next;
  page.scrollTop = tops[now] ?? 0;
});
watch.observe(root, { childList: true });
for (const part of root.querySelectorAll(":scope > [data-part]")) {
  watch.observe(part, { attributeFilter: ["hidden"] });
}
