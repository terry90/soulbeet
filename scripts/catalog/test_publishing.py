"""The scripts of the catalog workflow, against a loopback download server and a stand-in for gh."""

import base64
import hashlib
import http.server
import io
import json
import os
import shutil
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
    import json, os, shutil, subprocess, sys
    from pathlib import Path

    release = Path(os.environ["RELEASE"])
    log = Path(os.environ["GH_LOG"])
    args = sys.argv[1:]
    with log.open("a") as out:
        out.write(" ".join(Path(a).name if "/" in a else a for a in args) + "\\n")
    command, tag, rest = args[1], args[2], args[3:]
    assert args[0] == "release" and tag == "catalog-1", args

    def check():
        manifest, signature = release / "manifest.json", release / "manifest.json.sig"
        if manifest.exists() and signature.exists():
            verify = ["bash", os.environ["VERIFY"], str(manifest), os.environ["KEYS"]]
            subprocess.run(verify, check=True)
            for part in json.loads(manifest.read_text())["parts"]:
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
            VERIFY=str(HERE / "verify.sh"),
            KEYS=str(self.folder / "public-keys"),
        )
        self.env["CATALOG_SIGNING_KEY"], used = self.new_key()
        _, spare = self.new_key()
        (self.folder / "public-keys").write_text(f"# keys\n{used}\n{spare}\n")
        self.withdrawn = self.folder / "withdrawn"
        self.withdrawn.write_text("# none\n")

    def new_key(self):
        seed = os.urandom(32)
        der = bytes.fromhex("302e020100300506032b657004220420") + seed
        openssl = ["openssl", "pkey", "-inform", "DER", "-pubout", "-outform", "DER"]
        public = subprocess.run(openssl, input=der, check=True, capture_output=True).stdout[-32:]
        return base64.b64encode(seed).decode(), base64.b64encode(public).decode()

    def run_steps(self, folder, **env):
        """What the jobs of the workflow run, up to the first that fails."""
        manifest = folder / "manifest.json"
        for step in [
            ["stamp.sh", folder, self.withdrawn, self.env["KEYS"]],
            ["sign.sh", manifest, self.env["KEYS"]],
            ["upload.sh", folder],
        ]:
            ran = subprocess.run(
                ["bash", str(HERE / step[0]), *map(str, step[1:])],
                env=dict(self.env, **env),
                capture_output=True,
                text=True,
                timeout=60,
            )
            if ran.returncode:
                break
        return ran

    def withdraw(self, *generations, **env):
        self.withdrawn.write_text("# reasons\n\n" + "".join(f"{g}\n" for g in generations))
        folder = Path(tempfile.mkdtemp(dir=self.folder))
        return self.run_steps(folder, **env)

    def manifest(self):
        return json.loads((self.release / "manifest.json").read_text())

    def upload(self, generation, built_from=NAME, **env):
        built = self.folder / generation
        shutil.rmtree(built, ignore_errors=True)
        built.mkdir()
        parts = [f"catalog-{generation}-{n:04}.zst" for n in range(2)]
        for part in parts:
            (built / part).write_text(part)
        manifest = {
            "schema": 1,
            "issue": 1,
            "file_bytes": 8721670144,
            "withdrawn": [],
            "generation": generation,
            "built_from": built_from,
            "parts": [{"name": part} for part in parts],
        }
        (built / "manifest.json").write_text(json.dumps(manifest))
        return self.run_steps(built, **env)

    def published(self):
        names = sorted(path.name for path in self.release.iterdir())
        return [name for name in names if not name.startswith("manifest-before")]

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
        self.assertEqual(self.manifest()["built_from"], NAME)

    def test_a_catalog_can_be_withdrawn_without_building_another(self):
        self.upload("20261030-002619-1")
        self.upload("20261230-002619-1")
        before, files = self.manifest(), self.published()
        ran = self.withdraw("20261230-002619-1")
        self.assertEqual(ran.returncode, 0, ran.stderr)
        after = self.manifest()
        self.assertEqual(after["withdrawn"], ["20261230-002619-1"])
        self.assertGreater(after["issue"], before["issue"])
        self.assertEqual(self.published(), files)
        same = set(before) - {"withdrawn", "issue"}
        self.assertEqual({k: after[k] for k in same}, {k: before[k] for k in same})

        # The same catalog is not published again, and a new one goes on listing it.
        self.assertNotEqual(self.upload("20261230-002619-1").returncode, 0)
        ran = self.upload("20270330-002619-1")
        self.assertEqual(ran.returncode, 0, ran.stderr)
        self.assertEqual(self.manifest()["withdrawn"], ["20261230-002619-1"])
        self.assertGreater(self.manifest()["issue"], after["issue"])

    def test_a_withdrawal_that_failed_midway_can_be_run_again(self):
        self.upload("20261230-002619-1")
        for stops_at in [
            "manifest-before.json",
            "manifest-before.json.sig",
            "manifest.json",
            "manifest.json.sig",
        ]:
            self.upload(f"2027{len(self.manifest()['withdrawn']) + 1:02}30-002619-1")
            generation = self.manifest()["generation"]
            listed = self.manifest()["withdrawn"] + [generation]
            failed = self.withdraw(*listed, GH_FAILS_AT=stops_at)
            self.assertNotEqual(failed.returncode, 0, stops_at)
            again = self.withdraw(*listed)
            self.assertEqual(again.returncode, 0, again.stderr)
            self.assertEqual(self.manifest()["withdrawn"], listed)
            self.assertTrue((self.release / "manifest.json.sig").exists())

    def test_a_catalog_can_be_withdrawn_after_the_next_one_was_cut_off_without_a_signature(self):
        bad = "20261030-002619-1"
        self.upload(bad)
        cut = self.upload("20261230-002619-1", GH_FAILS_AT="manifest.json.sig")
        self.assertNotEqual(cut.returncode, 0)
        ran = self.withdraw(bad)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        self.assertEqual(self.manifest()["generation"], bad)
        self.assertEqual(self.manifest()["withdrawn"], [bad])
        ran = self.upload("20261230-002619-1")
        self.assertEqual(ran.returncode, 0, ran.stderr)
        self.assertEqual(self.published(), self.files(bad, "20261230-002619-1"))

    def test_only_a_manifest_with_a_listed_signature_is_signed_again(self):
        self.upload("20261230-002619-1")
        manifest = self.release / "manifest.json"
        manifest.write_text(manifest.read_text().replace(NAME, "tampered"))
        ran = self.withdraw("20261230-002619-1")
        self.assertNotEqual(ran.returncode, 0)
        self.assertIn("no signed manifest", ran.stderr)

    def test_a_list_with_something_else_in_it_is_refused(self):
        self.upload("20261230-002619-1")
        ran = self.withdraw("the last one")
        self.assertNotEqual(ran.returncode, 0)
        self.assertEqual(self.manifest()["withdrawn"], [])

    def test_a_manifest_published_meanwhile_is_not_undone(self):
        self.upload("20261230-002619-1")
        waiting = Path(tempfile.mkdtemp(dir=self.folder))
        shutil.copy(self.release / "manifest.json", waiting)
        self.withdraw("20261230-002619-1")
        ran = subprocess.run(
            ["bash", str(HERE / "upload.sh"), str(waiting)],
            env=self.env,
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertNotEqual(ran.returncode, 0)
        self.assertEqual(self.manifest()["withdrawn"], ["20261230-002619-1"])

    def test_the_release_is_the_one_of_the_layout_in_this_tree(self):
        ran = subprocess.run(
            ["bash", str(HERE / "release.sh")], capture_output=True, text=True, timeout=60
        )
        self.assertRegex(ran.stdout, r"^catalog-[0-9]+\n$")


if __name__ == "__main__":
    unittest.main()
