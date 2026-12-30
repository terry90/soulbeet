const panel = document.querySelector("[role=tabpanel][id^=search-]");
const held = [...(panel?.querySelectorAll("[role=listitem]") ?? [])]
  .map((row) => [row, row.getBoundingClientRect().top])
  .filter(([, top]) => top >= 64 && top < innerHeight);
if (held.length) {
  const list = held[0][0].parentElement;
  held.push([list, list.getBoundingClientRect().top]);
  const scrolls = (box) =>
    /auto|scroll/.test(getComputedStyle(box).overflowY) && box.scrollHeight > box.clientHeight;
  let box = list;
  while (box && !scrolls(box)) box = box.parentElement;
  box ??= document.scrollingElement;
  const heard = box === document.scrollingElement ? document : box;
  const moves = ["scroll", "touchstart"];
  const end = () => {
    watch.disconnect();
    moves.forEach((move) => heard.removeEventListener(move, end));
  };
  const watch = new MutationObserver(() => {
    const still = held.find(([row]) => row.isConnected);
    const by = still ? still[0].getBoundingClientRect().top - still[1] : 0;
    if (by) {
      end();
      box.scrollTop += by;
    }
  });
  watch.observe(panel, { childList: true, subtree: true });
  moves.forEach((move) => heard.addEventListener(move, end, { passive: true }));
  setTimeout(end, 1000);
}
return true;
