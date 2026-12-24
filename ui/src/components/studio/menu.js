// Places the open menu whose layer has the element id `id`, moves its focus, and closes it when
// its button goes away. Runs once for each opening, ends when the layer leaves the page.
const GAP = 4;
const layer = document.getElementById(id);
const box = layer?.querySelector("[data-menu-surface]");
const menu = layer?.querySelector('[role="menu"]');
if (!box || !menu) return;

const isDrawn = (el) => el.isConnected && el.getClientRects().length > 0;
const findTrigger = () => {
  for (let near = layer.parentElement; near; near = near.parentElement) {
    const open = near.querySelectorAll('[aria-haspopup="menu"][aria-expanded="true"]');
    const trigger = [...open].find((el) => !layer.contains(el) && isDrawn(el));
    if (trigger) return trigger;
  }
};
const page = location.href;
let trigger = findTrigger() ?? layer.parentElement;
// Where focus goes if the button is gone when the menu closes.
const around = [];
for (let el = trigger; el.parentElement; el = el.parentElement) {
  around.push([el.parentElement, [...el.parentElement.children].indexOf(el)]);
}

const entries = () =>
  [...menu.querySelectorAll('[role^="menuitem"]:not([disabled]):not([aria-disabled="true"])')].filter(isDrawn);
const targets = (root) =>
  [...root.querySelectorAll('button:not([disabled]), a[href], input:not([disabled]), [tabindex]')]
    .filter((el) => el.tabIndex >= 0 && isDrawn(el));
const focusOn = (el) => {
  el?.focus({ preventScroll: true });
  if (el && menu.contains(el)) el.scrollIntoView({ block: "nearest" });
};
const inView = (el) => {
  const [{ top, bottom }, shown] = [el, menu].map((each) => each.getBoundingClientRect());
  return top >= shown.top && bottom <= shown.bottom;
};
const px = (value) => parseFloat(value) || 0;

// What lies over the end of the page: the player and the tabs. Not what holds the button itself.
const lowestFree = (end) => {
  for (const bar of document.querySelectorAll("[data-bottom-bar]")) {
    const { left, width, top, height } = bar.getBoundingClientRect();
    if (!height || bar.contains(trigger)) continue;
    const seen = document.elementsFromPoint(left + width / 2, top + height / 2).find((el) => !layer.contains(el));
    if (bar.contains(seen)) end = Math.min(end, top);
  }
  return end;
};

const place = () => {
  if (!isDrawn(trigger)) {
    trigger = findTrigger();
    if (!trigger) return layer.click();
  }
  const { scrollTop } = menu;
  const focused = menu.contains(document.activeElement) && inView(document.activeElement);
  const { clientWidth: width, clientHeight: height } = layer;
  const safe = getComputedStyle(layer);
  const main = document.querySelector("main");
  const margin = (main && px(getComputedStyle(main).paddingLeft)) || (width < 768 ? 14 : 24);
  const start = margin + px(safe.paddingLeft);
  const end = width - margin - px(safe.paddingRight);
  const highest = margin + px(safe.paddingTop);
  const lowest = lowestFree(height - margin - px(safe.paddingBottom));

  const hasHints = menu.querySelector('[role="menuitem"] span > span + span');
  const asMenu = {
    top: "0", left: "0", right: "auto", bottom: "auto", margin: "0", width: "", maxHeight: "none",
    minWidth: `${Math.min(hasHints ? 288 : 208, end - start)}px`,
    maxWidth: `${Math.min(288, end - start)}px`,
  };
  layer.dataset.form = "menu";
  Object.assign(box.style, asMenu);
  const own = trigger.getBoundingClientRect();
  const icon = !("menuCircle" in trigger.dataset) && trigger.querySelector("svg")?.getBoundingClientRect();
  // The last dot ends 3 of 24 inside its icon.
  const edge = icon ? Math.round(icon.right - icon.width / 8) : own.right;
  const w = Math.ceil(box.getBoundingClientRect().width);
  box.style.width = `${w}px`;
  const h = box.getBoundingClientRect().height;
  const below = own.bottom + GAP;
  const above = own.top - GAP - h;
  const fits = below + h <= lowest ? below : above >= highest && own.top - GAP <= lowest ? above : null;
  if (fits !== null) {
    box.style.top = `${fits}px`;
    box.style.left = `${Math.max(start, Math.min(edge, end) - w)}px`;
  } else {
    layer.dataset.form = "sheet";
    const wide = width >= 768;
    const room = height - px(safe.paddingTop) - margin;
    Object.assign(box.style, { width: "auto", minWidth: "0", maxWidth: "none" }, wide
      ? { width: "360px", left: `${(width - 360) / 2}px`, maxHeight: `${room - px(safe.paddingBottom) - margin}px` }
      : { right: "0", top: "auto", bottom: "0", maxHeight: `${room}px` });
    if (wide) box.style.top = `${Math.round((height - box.getBoundingClientRect().height) / 2)}px`;
  }
  const isSheet = fits === null;
  for (const [name, value] of [["role", "dialog"], ["aria-modal", "true"], ["aria-labelledby", `${id}-title`]]) {
    if (isSheet) layer.setAttribute(name, value);
    else layer.removeAttribute(name);
  }
  menu.scrollTop = scrollTop;
  if (focused) focusOn(document.activeElement);
};

// Back of the phone closes the menu alone, in browsers that tell the page about it.
const back = "CloseWatcher" in window ? new CloseWatcher() : null;
if (back) back.onclose = () => layer.click();

const over = new AbortController();
const on = (target, name, run, capture = false) =>
  target.addEventListener(name, run, { signal: over.signal, capture });
const again = () => {
  if (layer.isConnected) place();
};
const sizes = new ResizeObserver(() => requestAnimationFrame(again));
const changes = new MutationObserver(() => {
  if (layer.isConnected) {
    if (location.href !== page) layer.click();
    else if (!trigger?.isConnected) place();
    return;
  }
  over.abort();
  back?.destroy();
  sizes.disconnect();
  changes.disconnect();
  setTimeout(focusNear, trigger?.isConnected ? 0 : 50);
});
const focusNear = () => {
  const { activeElement } = document;
  if ((activeElement && activeElement !== document.body) || location.href !== page) return;
  if (trigger?.isConnected) return focusOn(trigger);
  // What stood around the button can stay without anything that takes focus.
  for (const [parent, at] of around.filter(([el]) => el.isConnected)) {
    const next = parent.children[Math.min(at, parent.children.length - 1)];
    const near = (next && targets(next)[0]) ?? targets(parent)[0];
    if (near) return focusOn(near);
  }
};

on(window, "resize", again);
on(document, "scroll", (event) => {
  if (!layer.contains(event.target)) again();
}, true);
// Before the entry acts, so that a dialog it opens gives focus back to the button.
on(layer, "click", (event) => {
  if (event.target.closest?.("[data-menu-close]")) {
    event.stopPropagation();
    layer.click();
  } else if (event.target.closest?.('[role^="menuitem"]:not([aria-disabled="true"])')) {
    trigger?.focus({ preventScroll: true });
  }
}, true);
on(layer, "keydown", (event) => {
  // The key that opened the menu is still down.
  if (event.repeat && (event.key === "Enter" || event.key === " ")) event.preventDefault();
  // The command palette would open under the menu.
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
    event.preventDefault();
    event.stopPropagation();
  }
  // The page plays, skips and deletes with single keys.
  if ([...event.key].length === 1 && event.key !== " " && !menu.contains(event.target)) event.stopPropagation();
  if (event.key !== "Tab") return;
  event.preventDefault();
  event.stopPropagation();
  const all = targets(layer);
  const at = all.indexOf(document.activeElement);
  const step = event.shiftKey ? -1 : 1;
  focusOn(all[at < 0 ? 0 : (at + step + all.length) % all.length]);
}, true);

on(box, "focus", (event) => {
  if (event.target === box) focusOn(menu);
}, true);

let typed = "";
let typedAt = 0;
on(menu, "keydown", (event) => {
  const { key } = event;
  if (key === "Escape" || event.ctrlKey || event.metaKey || event.altKey) return;
  event.stopPropagation();
  const all = entries();
  const at = all.indexOf(document.activeElement);
  const go = (to) => {
    event.preventDefault();
    focusOn(all[to]);
  };
  if (key === "ArrowDown") go((at + 1) % all.length);
  else if (key === "ArrowUp") go(at < 0 ? all.length - 1 : (at - 1 + all.length) % all.length);
  else if (key === "Home") go(0);
  else if (key === "End") go(all.length - 1);
  else if ([...key].length === 1 && key !== " ") {
    const letter = key.toLocaleLowerCase();
    typed = event.timeStamp - typedAt < 500 && typed !== letter ? typed + letter : letter;
    typedAt = event.timeStamp;
    const from = typed === letter ? at + 1 : Math.max(at, 0);
    const found = all
      .map((_, i) => (from + i) % all.length)
      .find((i) => all[i].textContent.trim().toLocaleLowerCase().startsWith(typed));
    if (found !== undefined) go(found);
  }
});

layer.showPopover?.();
place();
focusOn(entries()[0] ?? menu);
sizes.observe(box);
sizes.observe(trigger ?? box);
changes.observe(document.body, { childList: true, subtree: true });
