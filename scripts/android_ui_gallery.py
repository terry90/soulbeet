"""Package the Android Compose screenshots in a single offline review page."""

import base64
import html
from pathlib import Path
import re
import sys


GROUPS = {
    "remote": "Other players",
    "local": "On this phone",
    "layout": "Screen and text sizes",
    "touch": "Touch and swipe",
    "press": "Button presses",
    "hover": "Pointer",
    "focus": "Keyboard focus",
    "player": "Now Playing",
    "square": "Square and foldable",
    "landscape": "Landscape",
}


def label_for(key: str) -> str:
    words = re.sub(r"font(\d+)", r"\1% text", key.replace("-", " "))
    words = re.sub(r"(\d+)x(\d+)", r"\1 × \2", words)
    return html.escape(words.capitalize().replace("oled", "OLED").replace("Titan2", "Titan 2"))


def gallery(directory: Path) -> str:
    groups = {key: [] for key in GROUPS}
    order = {"playing": 0, "paused": 1, "idle": 2}

    def sort_key(path: Path):
        prefix, _, state = path.stem.rpartition("-")
        rank = order.get(state, 3) if prefix in ("mini-remote-desktop", "remote", "mini-local") else 3
        return rank, path.name

    for path in sorted(directory.glob("*.png"), key=sort_key):
        group, label = "player", path.stem
        if label.startswith("mini-"):
            label = label.removeprefix("mini-")
            section, _, detail = label.partition("-")
            if section in groups and detail:
                group, label = section, detail
            else:
                group = "layout"
        elif "landscape" in label:
            group = "landscape"
        elif label.startswith(("square-", "small-square-", "foldable-", "titan2-")):
            group = "square"
        name = label_for(label)
        data = base64.b64encode(path.read_bytes()).decode("ascii")
        groups[group].append(
            f'<button><span>{name}</span><img loading="lazy" alt="{name}" '
            f'src="data:image/png;base64,{data}"></button>'
        )
    if not any(groups.values()):
        raise ValueError(f"No screenshots in {directory}")
    links, sections = [], []
    for key, items in groups.items():
        if items:
            title = GROUPS[key]
            links.append(f'<a href="#{key}">{title}</a>')
            sections.append(f'<h2 id="{key}">{title} <small>{len(items)}</small></h2>'
                            f'<section>{"".join(items)}</section>')
    return PAGE.replace("{{links}}", "".join(links)).replace("{{sections}}", "".join(sections))


PAGE = """<!doctype html>
<html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Soulbeet · Android player states</title>
<style>
*{box-sizing:border-box}
body{margin:0 auto;padding:24px 4% 60px;max-width:1580px;background:#f7f7f4;color:#21182c;font:16px/1.5 system-ui,sans-serif}
h1,h2{letter-spacing:-.03em}h2{margin:36px 0 12px;scroll-margin-top:12px}
small{font-size:15px;color:#686174;font-weight:500;margin-left:6px}
nav{display:flex;flex-wrap:wrap;gap:8px 20px}a{color:#603791;text-underline-offset:4px}
section{display:grid;grid-template-columns:repeat(auto-fill,minmax(min(330px,100%),1fr));gap:22px;align-items:start}
#landscape+section{grid-template-columns:repeat(auto-fill,minmax(min(510px,100%),1fr))}
button{display:block;width:100%;max-width:500px;background:none;border:0;text-align:left;padding:0;cursor:zoom-in;color:inherit;font:inherit}
span{display:block;margin-bottom:8px;font-size:15px;font-weight:550}
img{display:block;width:100%;border-radius:8px}
#landscape+section button{max-width:none}
dialog{border:none;padding:0;background:transparent;cursor:zoom-out;max-width:96vw}
dialog img{max-height:85vh;width:auto;max-width:96vw;object-fit:contain}
dialog::backdrop{background:#0e071ae0}dialog button{color:white;cursor:pointer;text-align:center;padding:8px;max-width:none}
</style>
<h1>Soulbeet · Android player states</h1>
<nav>{{links}}</nav>
{{sections}}
<dialog><img alt=""><button>Close</button></dialog>
<script>
const dialog = document.querySelector("dialog")
for (const button of document.querySelectorAll("section button")) {
  button.onclick = () => {
    const image = button.querySelector("img")
    dialog.firstChild.src = image.src
    dialog.firstChild.alt = image.alt
    dialog.showModal()
  }
}
dialog.onclick = () => dialog.close()
</script></html>"""


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    output = folder / "android-player-states.html"
    output.write_text(gallery(folder), encoding="utf-8")
    print(output)
