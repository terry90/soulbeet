// Back of the phone closes the sheet with the element id `id` and stays on the page, in browsers
// that tell the page about it. To the sheet it is the same as Escape.
const sheet = document.getElementById(id);
if (!sheet || !("CloseWatcher" in window)) return;
const back = new CloseWatcher();
back.onclose = () => sheet.dispatchEvent(
  new KeyboardEvent("keydown", { key: "Escape", code: "Escape", bubbles: true, cancelable: true }),
);
const gone = new MutationObserver(() => {
  if (sheet.isConnected) return;
  gone.disconnect();
  back.destroy();
});
gone.observe(document.body, { childList: true, subtree: true });
