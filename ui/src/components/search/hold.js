const panel = document.querySelector("[role=tabpanel][id^=search-]");
const held = [...(panel?.querySelectorAll("[role=listitem], .grid > button") ?? [])]
  .map((row) => [row, row.getBoundingClientRect().top])
  .filter(([, top]) => top >= 64 && top < innerHeight);
if (held.length) {
  const list = held[0][0].parentElement;
  // The listener is at this one.
  const chosen = held.findIndex(([row]) => row.matches(":focus-within, :has(.beet-clip-ring)"));
  if (chosen > 0) held.unshift(...held.splice(chosen, 1));
  held.push([list, list.getBoundingClientRect().top]);
  const box = list.closest("main");
  const moves = ["scroll", "touchstart"];
  const end = () => {
    watch.disconnect();
    moves.forEach((move) => box.removeEventListener(move, end));
  };
  const watch = new MutationObserver(() => {
    const still = held.find(([row]) => row.isConnected);
    const by = still ? still[0].getBoundingClientRect().top - still[1] : 0;
    if (by) {
      end();
      const top = box.scrollTop + by;
      // A short page gets the room to scroll that far. places.js takes it away again.
      if (top + box.clientHeight > box.scrollHeight) {
        const root = panel.closest("[data-part]").parentElement;
        const above = root.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop;
        root.style.minHeight = `${top + box.clientHeight - above}px`;
      }
      box.scrollTop = top;
    }
  });
  watch.observe(panel, { childList: true, subtree: true });
  moves.forEach((move) => box.addEventListener(move, end, { passive: true }));
  setTimeout(end, 1000);
}
return true;
