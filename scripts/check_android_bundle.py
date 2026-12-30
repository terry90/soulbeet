"""Check the R8 mapping shipped inside the Android App Bundle sent to Play."""

from pathlib import Path
import sys
from zipfile import ZipFile

MAPPING = "BUNDLE-METADATA/com.android.tools.build.obfuscation/proguard.map"


def check_bundle(path: str) -> None:
    with ZipFile(path) as bundle:
        if MAPPING not in bundle.namelist():
            raise SystemExit("Release bundle is missing the R8 mapping")
        moods = Path(__file__).resolve().parents[1] / "lib/shared/resources/quick_moods.json"
        resource = "base/root/quick_moods.json"
        if resource not in bundle.namelist() or bundle.read(resource) != moods.read_bytes():
            raise SystemExit("Release bundle does not contain the shared quick moods")
        with bundle.open(MAPPING) as mapping:
            classes = {}
            for line in mapping:
                if line.startswith(b"org.soulbeet.") and line.rstrip().endswith(b":"):
                    original, renamed = line.decode().strip().removesuffix(":").split(" -> ")
                    classes[original] = renamed

    # Generated bindings and framework callbacks are looked up by their original names.
    for name in (
        "org.soulbeet.core.RustBuffer",
        "org.soulbeet.core.UniffiLib",
        "org.soulbeet.media.SoulbeetMediaLibraryService",
        "org.soulbeet.media.SoulbeetCastOptions",
        "org.soulbeet.app.widget.WidgetPlayPauseAction",
        "org.soulbeet.app.data.ShareNotificationCheckWorker",
        "org.soulbeet.media.DiscoveryPlayWorker",
        "org.soulbeet.media.OfflineSyncWorker",
    ):
        if classes.get(name) != name:
            raise SystemExit(f"Missing or renamed Android entry point {name}")

    for package in ("org.soulbeet.app.", "org.soulbeet.media."):
        names = [name for name in classes if name.startswith(package) and "$" not in name]
        changed = sum(classes[name] != name for name in names)
        if not changed:
            raise SystemExit(f"No top-level classes renamed in {package}")
        print(f"R8 renamed {changed} of {len(names)} top-level classes in {package.rstrip('.')}")


if __name__ == "__main__":
    check_bundle(sys.argv[1])
