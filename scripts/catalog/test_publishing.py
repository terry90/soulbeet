"""The scripts of the catalog workflow, against a loopback download server and a stand-in for gh."""

import hashlib
import http.server
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import textwrap
import threading
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
NAME = "20261230-002619"
MEMBERS = ["TIMESTAMP", "SCHEMA_SEQUENCE", "mbdump/artist"]


def archive(timestamp="2026-12-30 00:26:20.345146+00", mode="w:bz2"):
    packed = io.BytesIO()
    with tarfile.open(fileobj=packed, mode=mode) as tar:
        for name, content in [
            ("TIMESTAMP", timestamp.encode()),
            ("SCHEMA_SEQUENCE", b"31\n"),
            ("mbdump/artist", os.urandom(200_000)),
            ("mbdump/editor", b"not asked for"),
        ]:
            info = tarfile.TarInfo(name)
            info.size = len(content)
            tar.addfile(info, io.BytesIO(content))
    return packed.getvalue()


class Exports(http.server.BaseHTTPRequestHandler):
    files = {}
    cuts = 0
    busy = 0
    asked = []

    def log_message(self, *args):
        pass

    def do_GET(self):
        body = self.files.get(self.path)
        if body is None:
            self.send_error(404)
            return
        if type(self).busy:
            type(self).busy -= 1
            self.send_error(429)
            return
        asked = self.headers.get("Range")
        start = int(asked.removeprefix("bytes=").rstrip("-")) if asked else 0
        type(self).asked.append((self.path, start))
        self.send_response(206 if asked else 200)
        self.send_header("Content-Length", str(len(body) - start))
        self.end_headers()
        sent = body[start:]
        if self.path.endswith(".bz2") and type(self).cuts:
            type(self).cuts -= 1
            sent = sent[: len(sent) // 2]
        self.wfile.write(sent)
        self.close_connection = True


class FetchExport(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.keys = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.keys.cleanup)
        cls.signer = cls.new_key("signer")
        cls.stranger = cls.new_key("stranger")
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Exports)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.addClassCleanup(cls.server.server_close)
        cls.addClassCleanup(cls.server.shutdown)

    @classmethod
    def new_key(cls, name):
        home = Path(cls.keys.name, name)
        home.mkdir(mode=0o700)
        gpg = ["gpg", "--homedir", str(home), "--batch", "--quiet"]
        subprocess.run(
            gpg + ["--passphrase", "", "--quick-generate-key", name, "ed25519", "sign"],
            check=True,
            capture_output=True,
        )
        public = home / "public.asc"
        public.write_bytes(
            subprocess.run(gpg + ["--armor", "--export"], check=True, capture_output=True).stdout
        )
        cls.addClassCleanup(
            subprocess.run, ["gpgconf", "--homedir", str(home), "--kill", "all"], check=False
        )
        return gpg, public

    def publish(self, content, signer=None, listed=None):
        sums = f"{listed or hashlib.sha256(content).hexdigest()} *mbdump.tar.bz2\n".encode()
        gpg, _ = signer or self.signer
        signature = subprocess.run(
            gpg + ["--armor", "--detach-sign"], input=sums, check=True, capture_output=True
        ).stdout
        Exports.files = {
            f"/{NAME}/SHA256SUMS": sums,
            f"/{NAME}/SHA256SUMS.asc": signature,
            f"/{NAME}/mbdump.tar.bz2": content,
        }
        Exports.cuts = 0
        Exports.busy = 0
        Exports.asked = []

    def fetch(self, name=NAME, members=MEMBERS):
        out = tempfile.TemporaryDirectory()
        self.addCleanup(out.cleanup)
        ran = subprocess.run(
            [
                sys.executable,
                str(HERE / "fetch_export.py"),
                "--base",
                f"http://127.0.0.1:{self.server.server_port}",
                "--key",
                str(self.signer[1]),
                "--pause",
                "0",
                name,
                out.name,
                *members,
            ],
            capture_output=True,
            text=True,
            timeout=60,
        )
        return ran, Path(out.name)

    def test_only_the_asked_tables_are_unpacked_across_cut_connections(self):
        self.publish(archive())
        Exports.cuts = 3
        ran, out = self.fetch()
        self.assertEqual(ran.returncode, 0, ran.stderr)
        found = sorted(str(path.relative_to(out)) for path in out.rglob("*") if path.is_file())
        self.assertEqual(found, sorted(MEMBERS))
        self.assertEqual((out / "mbdump/artist").stat().st_size, 200_000)
        starts = [start for path, start in Exports.asked if path.endswith(".bz2")]
        self.assertEqual(len(starts), 4)
        self.assertEqual(starts, sorted(set(starts)))

    def test_a_busy_server_is_asked_again(self):
        self.publish(archive())
        Exports.busy = 2
        ran, _ = self.fetch()
        self.assertEqual(ran.returncode, 0, ran.stderr)

    def test_a_table_that_the_export_lacks_fails(self):
        self.publish(archive())
        ran, _ = self.fetch(members=MEMBERS + ["mbdump/label"])
        self.assertNotEqual(ran.returncode, 0)
        self.assertIn("could not be unpacked", ran.stderr)

    def test_an_archive_that_was_not_signed_is_refused(self):
        self.publish(archive(), listed="0" * 64)
        ran, _ = self.fetch()
        self.assertNotEqual(ran.returncode, 0)
        self.assertIn("not the one that was signed", ran.stderr)

    def test_checksums_signed_by_another_key_are_refused_before_the_download(self):
        self.publish(archive(), signer=self.stranger)
        ran, _ = self.fetch()
        self.assertNotEqual(ran.returncode, 0)
        self.assertFalse([path for path, _ in Exports.asked if path.endswith(".bz2")])

    def test_an_older_export_under_a_newer_name_is_refused(self):
        self.publish(archive(timestamp="2026-11-01 00:26:20+00"))
        ran, _ = self.fetch()
        self.assertNotEqual(ran.returncode, 0)
        self.assertIn("2026-11-01", ran.stderr)

    def test_a_name_that_is_no_export_is_not_asked_for(self):
        self.publish(archive())
        ran, _ = self.fetch(name="../../etc")
        self.assertNotEqual(ran.returncode, 0)
        self.assertEqual(Exports.asked, [])


# A release as a folder. After every change it checks what a server could download at that moment:
# a signed manifest always lists parts that are there.
GH = textwrap.dedent(
    """\
    #!/usr/bin/env python3
    import fnmatch, json, os, shutil, sys
    from pathlib import Path

    release = Path(os.environ["RELEASE"])
    log = Path(os.environ["GH_LOG"])
    args = sys.argv[1:]
    with log.open("a") as out:
        out.write(" ".join(Path(a).name if "/" in a else a for a in args) + "\\n")
    command, tag, rest = args[1], args[2], args[3:]
    assert args[0] == "release" and tag == "catalog", args

    def check():
        manifest, signature = release / "manifest.json", release / "manifest.json.sig"
        if manifest.exists() and signature.exists():
            listed = json.loads(manifest.read_text())
            assert signature.read_text() == "signature of " + listed["generation"], "mismatched"
            for part in listed["parts"]:
                assert (release / part["name"]).read_text() == part["name"], "part missing"

    if command == "view":
        if not release.exists():
            sys.exit("release not found")
        if "--json" in rest:
            print("\\n".join(sorted(p.name for p in release.iterdir())))
    elif command == "create":
        release.mkdir()
    elif command == "download":
        sys.stdout.write((release / rest[rest.index("--pattern") + 1]).read_text())
    elif command == "upload":
        for name in (a for a in rest if not a.startswith("--")):
            if name.endswith(os.environ.get("GH_FAILS_AT", "\\0")):
                sys.exit("upload failed")
            to = release / Path(name).name
            assert "--clobber" in rest or not to.exists(), to
            to.unlink(missing_ok=True)
            check()
            shutil.copy(name, to)
            check()
    elif command == "delete-asset":
        (release / rest[0]).unlink()
        check()
    else:
        sys.exit("unexpected " + command)
    """
)


class Upload(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.release = self.folder / "release"
        bin = self.folder / "bin"
        bin.mkdir()
        (bin / "gh").write_text(GH)
        (bin / "gh").chmod(0o755)
        self.env = dict(
            os.environ,
            PATH=f"{bin}{os.pathsep}{os.environ['PATH']}",
            RELEASE=str(self.release),
            GH_LOG=str(self.folder / "log"),
        )

    def upload(self, generation, built_from=NAME, **env):
        built = self.folder / generation
        built.mkdir(exist_ok=True)
        parts = [f"catalog-{generation}-{n:04}.zst" for n in range(2)]
        for part in parts:
            (built / part).write_text(part)
        manifest = {
            "generation": generation,
            "built_from": built_from,
            "parts": [{"name": part} for part in parts],
        }
        (built / "manifest.json").write_text(json.dumps(manifest))
        (built / "manifest.json.sig").write_text("signature of " + generation)
        return subprocess.run(
            ["bash", str(HERE / "upload.sh"), str(built)],
            env=dict(self.env, **env),
            capture_output=True,
            text=True,
            timeout=60,
        )

    def published(self):
        return sorted(path.name for path in self.release.iterdir())

    def files(self, *generations):
        parts = [f"catalog-{g}-{n:04}.zst" for g in generations for n in range(2)]
        return sorted(parts + ["manifest.json", "manifest.json.sig"])

    def test_the_release_keeps_the_new_catalog_and_the_one_before(self):
        for generation in ["20261030-002619-9", "20261030-002619-10", "20261230-002619-1"]:
            ran = self.upload(generation)
            self.assertEqual(ran.returncode, 0, ran.stderr)
        self.assertEqual(self.published(), self.files("20261030-002619-10", "20261230-002619-1"))

    def test_an_older_catalog_does_not_replace_a_newer_one(self):
        self.upload("20261230-002619-10")
        ran = self.upload("20261230-002619-9")
        self.assertNotEqual(ran.returncode, 0)
        self.assertEqual(self.published(), self.files("20261230-002619-10"))

    def test_a_run_that_failed_midway_can_be_run_again(self):
        self.upload("20261030-002619-1")
        stops = ["-0001.zst", "manifest.json", "manifest.json.sig"]
        for n, stops_at in enumerate(stops):
            generation = f"20261230-002619-{n + 1}"
            failed = self.upload(generation, GH_FAILS_AT=stops_at)
            self.assertNotEqual(failed.returncode, 0, stops_at)
            again = self.upload(generation)
            self.assertEqual(again.returncode, 0, again.stderr)
            self.assertLessEqual(set(self.files(generation)), set(self.published()))

    def test_a_published_catalog_is_left_alone(self):
        self.upload("20261230-002619-1")
        uploads = len((self.folder / "log").read_text().splitlines())
        again = self.upload("20261230-002619-1")
        self.assertEqual(again.returncode, 0, again.stderr)
        after = (self.folder / "log").read_text().splitlines()[uploads:]
        self.assertFalse([line for line in after if "upload" in line or "delete" in line])

    def test_another_catalog_under_a_published_name_is_refused(self):
        self.upload("20261230-002619-1")
        ran = self.upload("20261230-002619-1", built_from="another run")
        self.assertNotEqual(ran.returncode, 0)
        manifest = json.loads((self.release / "manifest.json").read_text())
        self.assertEqual(manifest["built_from"], NAME)


if __name__ == "__main__":
    unittest.main()
