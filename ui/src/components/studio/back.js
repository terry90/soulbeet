// Back of the phone closes the sheet with the element id `id` and stays on the page, in browsers
// that tell the page about it. To the sheet it is the same as Escape. With `phone`, a sheet that is
// only shown on phones, it closes too when the window is as wide as a tablet.
const sheet = document.getElementById(id);
if (!sheet) return;
const close = () => sheet.dispatchEvent(
  new KeyboardEvent("keydown", { key: "Escape", code: "Escape", bubbles: true, cancelable: true }),
);
const back = "CloseWatcher" in window ? new CloseWatcher() : null;
if (back) back.onclose = close;
const wide = matchMedia("(min-width: 640px)");
const widened = () => { if (phone && wide.matches) close(); };
wide.addEventListener("change", widened);
const gone = new MutationObserver(() => {
  if (sheet.isConnected) return;
  gone.disconnect();
  wide.removeEventListener("change", widened);
  back?.destroy();
});
gone.observe(document.body, { childList: true, subtree: true });
