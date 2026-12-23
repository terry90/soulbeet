// Tab and Shift+Tab go round in the open list, not to the page behind it.
const panel = document.getElementById(id);
if (panel && !panel.dataset.holds) {
  panel.dataset.holds = "true";
  panel.addEventListener("keydown", (event) => {
    if (event.key !== "Tab" || event.target.closest("[popover]")) return;
    const all = [...panel.querySelectorAll("button:not([disabled]), a[href]")].filter((target) =>
      target.checkVisibility({ visibilityProperty: true }),
    );
    if (!all.length) return;
    const [first, last] = [all[0], all.at(-1)];
    const outside = !all.includes(document.activeElement);
    if (event.shiftKey ? document.activeElement === first || outside : document.activeElement === last) {
      event.preventDefault();
      (event.shiftKey ? last : first).focus();
    }
  });
}
