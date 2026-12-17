"""Release regression checks. No registry, signing keys or Android SDK needed."""

import hashlib
import json
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import patch

from publish_images import ARCHES, MASTER, TIERS, promotion_commands, published_code, read_digests
from release_version import check_workspace_version, next_code, version_code


class ReleaseVersionTest(unittest.TestCase):
    def test_direct_tag_must_match_every_workspace_crate(self):
        packages = [
            {"name": "api", "version": "1.0.0-beta-1"},
            {"name": "web", "version": "1.0.0-beta-0"},
        ]
        with patch("release_version.subprocess.check_output") as metadata:
            metadata.return_value = json.dumps({"packages": packages})
            with self.assertRaisesRegex(ValueError, "web 1.0.0-beta-0"):
                check_workspace_version("v1.0.0-beta-1")
            packages[1]["version"] = "1.0.0-beta-1"
            metadata.return_value = json.dumps({"packages": packages})
            check_workspace_version("v1.0.0-beta-1")

    def test_only_tag_creations_and_manual_bumps_start_a_release(self):
        workflows = Path(__file__).resolve().parents[1] / ".github/workflows"
        release = (workflows / "release.yml").read_text()
        bump, builds = release.split("  build-and-push:", 1)
        # A forced tag update is neither deleted nor created. Only a
        # creation can legitimately exclude the pushed tag from the floor.
        self.assertIn("if: github.event_name == 'workflow_dispatch' || github.event.created\n", bump)
        self.assertLess(bump.index('git tag "v${NEW_VERSION}"'), bump.index("id: revision"))
        self.assertIn("commit: ${{ needs.bump-version.outputs.commit }}", builds)
        for checkout in builds.split("uses: actions/checkout@")[1:]:
            self.assertIn("ref: ${{ needs.bump-version.outputs.commit }}", checkout.split("\n\n")[0])
        images = (workflows / "image-build-push.yml").read_text()
        self.assertIn("ref: ${{ inputs.commit || inputs.ref || github.sha }}", images)

    def test_existing_build_codes_and_channel_boundaries(self):
        expected = {
            "v1.0.0-alpha-0": 1000002,
            "v1.0.0-alpha-30": 1000032,
            "v1.0.0-beta-0": 1000033,
            "v1.0.0-beta-32": 1000065,
            "v1.0.0-rc-0": 1000066,
            "v1.0.0-rc-1": 1000067,
            "v1.0.0-rc-32": 1000098,
            "v1.0.0": 1000099,
            "v1.0.1-alpha-0": 1000102,
            "v1.0.99": 1009999,
            "v1.1.0": 1010099,
            "v2099.99.99": 2099999999,
        }
        published = []
        for tag, code in expected.items():
            with self.subTest(tag=tag):
                self.assertEqual(next_code(tag, published), code)
                published.append(tag)

    def test_invalid_or_colliding_tag_formats(self):
        for tag in (
            "v1.0.0-rc", "v1.0.0-rc.1", "v1.0.0-rc-01", "v1.0.0-BETA-0",
            "v1.0.0-alpha-31", "v1.0.0-beta-33", "v1.0.0-rc-33", "v1.0.0-test-1",
            "v1.0.100", "v1.100.0", "v2100.0.0", "v01.0.0", "v1.00.0", "v1.0.00",
            "v1.0.0+build", "1.0.0", "v1.0.0\n",
        ):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                version_code(tag)

    def test_compare_every_tag_including_historical_spellings(self):
        for tag, previous in (
            ("v1.0.0-beta-0", ["v1.0.0-beta-0"]),
            ("v1.0.0-alpha-30", ["v1.0.0-beta-0", "v0.9.0"]),
            ("v1.0.0-rc-1", ["v1.0.0-rc.1"]),
            ("v1.0.0-rc-32", ["v1.0.0"]),
        ):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                next_code(tag, previous)


class ImagePromotionTest(unittest.TestCase):
    def setUp(self):
        # Even a failed expectation must never contact the registry.
        inspect = patch("publish_images.subprocess.check_output")
        self.inspect = inspect.start()
        self.addCleanup(inspect.stop)
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)

    def record(self, revision, tier, arch):
        directory = self.root / revision
        directory.mkdir(exist_ok=True)
        digest = hashlib.sha256(f"{revision}:{tier}:{arch}".encode()).hexdigest()
        (directory / f"{tier}-{arch}").write_text(f"{revision} sha256:{digest}\n")

    def test_interleaved_builds_and_failed_arm64(self):
        for tier in TIERS:
            self.record("a", tier, "amd64")
            self.record("b", tier, "amd64")
            self.record("a", tier, "arm64")
            if tier != "full":
                self.record("b", tier, "arm64")
        with self.assertRaises(FileNotFoundError):
            read_digests(self.root / "b", "b")
        digests = read_digests(self.root / "a", "a")
        stale = promotion_commands("app", digests, ["master"], True, MASTER, "a", {MASTER: "b"})
        self.assertEqual(stale, [])

        # Even if the other run wrote its own amd64 digest last, this run's
        # multi-platform image must include only the two tested digests.
        commands = promotion_commands("app", digests, ["master"], True, MASTER, "a", {MASTER: "a"})
        for tier in TIERS:
            index, = [cmd for cmd in commands if f"app:{tier}" in cmd]
            self.assertEqual(index[-2:], [f"app@{digests[tier, arch]}" for arch in ARCHES])
            for arch in ARCHES:
                single, = [cmd for cmd in commands if f"app:{tier}-{arch}" in cmd]
                self.assertEqual(single[-1], f"app@{digests[tier, arch]}")

    def test_reject_foreign_or_invalid_digest(self):
        for tier in TIERS:
            for arch in ARCHES:
                self.record("a", tier, arch)
        for receipt in ("b sha256:" + "a" * 64, "a latest", "a sha256:abc"):
            (self.root / "a" / "medium-arm64").write_text(receipt)
            with self.subTest(receipt=receipt), self.assertRaises(ValueError):
                read_digests(self.root / "a", "a")

    def test_release_aliases_follow_the_tested_light_manifest(self):
        ref = "refs/tags/v1.0.0"
        remote = {ref: "annotated", ref + "^{}": "a", MASTER: "a"}
        for tier in TIERS:
            for arch in ARCHES:
                self.record("a", tier, arch)
        digests = read_digests(self.root / "a", "a")
        names = ["v1.0.0", "1.0.0", "latest"]
        self.inspect.return_value = json.dumps({
            "config": {"Labels": {"org.opencontainers.image.version": "0.10.0"}}
        })
        commands = promotion_commands("app", digests, names, True, ref, "a", remote)
        light, = [cmd for cmd in commands if "app:light" in cmd]
        for tag in names:
            self.assertIn(f"app:{tag}", light)
            self.assertIn(f"app:{tag}-light", light)
        remote[MASTER] = "b"
        older = promotion_commands("app", digests, names, True, ref, "a", remote)
        self.assertFalse(any("app:light" in cmd for cmd in older))
        self.assertTrue(any("app:1.0.0" in cmd for cmd in older))
        with self.assertRaises(ValueError):
            promotion_commands("app", digests, names, True, ref, "b", remote)

    def test_rerunning_an_old_release_does_not_replace_latest(self):
        ref = "refs/tags/v1.0.0"
        remote = {ref: "a", "refs/tags/v1.1.0": "b", MASTER: "a"}
        for tier in TIERS:
            for arch in ARCHES:
                self.record("a", tier, arch)
        digests = read_digests(self.root / "a", "a")
        self.inspect.return_value = json.dumps({
            "config": {"Labels": {"org.opencontainers.image.version": "1.1.0"}}
        })
        for refs in (remote, {ref: "a", MASTER: "a"}):
            with self.subTest(refs=refs):
                commands = promotion_commands("app", digests, ["1.0.0", "latest"], True, ref, "a", refs)
                aliases = [arg for cmd in commands for arg in cmd if arg.startswith("app:")]
                self.assertIn("app:1.0.0", aliases)
                self.assertTrue(all(arg.startswith("app:1.0.0") for arg in aliases))

    def test_queued_prerelease_does_not_block_stable_but_promoted_one_does(self):
        ref = "refs/tags/v1.0.0"
        remote = {ref: "a", "refs/tags/v1.1.0-beta-0": "b", MASTER: "a"}
        for tier in TIERS:
            for arch in ARCHES:
                self.record("a", tier, arch)
        digests = read_digests(self.root / "a", "a")
        for current, promote in (("v0.10.0", True), ("1.0.0", True), ("v1.1.0-beta-0", False)):
            with self.subTest(current=current):
                self.inspect.return_value = json.dumps({
                    f"linux/{arch}": {"config": {"Labels": {"org.opencontainers.image.version": current}}}
                    for arch in ARCHES
                })
                commands = promotion_commands(
                    "app", digests, ["v1.0.0", "latest"], True, ref, "a", remote
                )
                self.assertIn("app:latest", self.inspect.call_args.args[0])
                aliases = {arg for cmd in commands for arg in cmd if arg.startswith("app:")}
                self.assertIn("app:v1.0.0", aliases)
                self.assertEqual("app:latest" in aliases, promote)
                self.assertEqual("app:latest-full-arm64" in aliases, promote)
                self.assertEqual("app:light" in aliases, promote)

        # An explicit promotion of the newest prerelease includes :latest,
        # but prerelease tags never move the master-following tiers.
        commands = promotion_commands(
            "app", digests, ["v1.1.0-beta-0", "latest"], False, "refs/tags/v1.1.0-beta-0",
            "b", {**remote, MASTER: "b"},
        )
        self.assertTrue(any("app:latest" in cmd for cmd in commands))
        self.assertFalse(any("app:light" in cmd for cmd in commands))

    def test_inconsistent_or_unrecognized_latest_cannot_be_overwritten(self):
        for versions in (("1.0.0", "1.1.0"), ("unknown", "unknown")):
            self.inspect.return_value = json.dumps({
                f"linux/{arch}": {"config": {"Labels": {"org.opencontainers.image.version": version}}}
                for arch, version in zip(ARCHES, versions)
            })
            with self.subTest(versions=versions), self.assertRaises(ValueError):
                published_code("app")


class BuildContextTest(unittest.TestCase):
    def test_default_compose_bind_mounts_are_excluded(self):
        root = Path(__file__).resolve().parents[1]
        ignored = (root / ".dockerignore").read_text().splitlines()
        for filename in ("compose.yaml", "docker-compose.dev.yml"):
            mounts = re.findall(
                r"^\s*(?:#\s*)?-\s+(?:\$\{[A-Z_]+:-)?\./([\w-]+)\}?:/",
                (root / filename).read_text(), re.MULTILINE,
            )
            self.assertIn("music", mounts)
            self.assertIn("downloads", mounts)
            for path in mounts:
                self.assertIn(f"{path}/", ignored)


if __name__ == "__main__":
    unittest.main()
