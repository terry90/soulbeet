// Opens Devices over the page, 8 px above the player where it is no sheet. Expects `id`.
const dialog = document.getElementById(id);
if (dialog && !dialog.open) {
  const held = new AbortController();
  const back = document.activeElement;
  window[id] = { back, home: back?.closest('[data-bottom-bar], [role="dialog"]'), held };
  const bar = document.querySelector("[data-player-row]");
  const place = () => {
    const box = bar.getBoundingClientRect();
    dialog.style.setProperty("--player-height", `${innerHeight - box.top}px`);
    dialog.style.setProperty("--player-end", `${innerWidth - box.right}px`);
  };
  if (bar) {
    place();
    addEventListener("resize", place, { signal: held.signal });
    const seen = new ResizeObserver(place);
    seen.observe(bar);
    held.signal.addEventListener("abort", () => seen.disconnect());
  }
  dialog.showModal();
  dialog.querySelector("[data-devices-close]")?.focus({ preventScroll: true });
}
