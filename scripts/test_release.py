"""Release regression checks. No registry, signing keys or Android SDK needed."""

import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from android_ui_gallery import gallery
from prepare_play_whatsnew import (
    PLAY_LOCALE_MAP,
    PLAY_MAX_CHARS,
    extract_changelog_notes,
    prepare_whatsnew,
    truncate_play_notes,
    validate_source_dir,
)
from publish_images import (
    ARCHES,
    MASTER,
    TIERS,
    ls_remote_command,
    promotion_commands,
    published_code,
    read_digests,
    run_with_retry,
)
from release_version import check_workspace_version, next_code, version_code


class AndroidGalleryTest(unittest.TestCase):
    def test_mini_player_layouts_keep_the_language_and_other_prefixes(self):
        names = ["de-320-idle", "ru-360-own", "side-568-waiting", "strip-moving-320", "local-playing"]
        with tempfile.TemporaryDirectory() as folder:
            for name in names:
                (Path(folder) / f"mini-{name}.png").write_bytes(b"sample")
            page = gallery(Path(folder))
        self.assertIn('id="local">On this phone <small>1</small>', page)
        self.assertIn('id="layout">Screen and text sizes <small>4</small>', page)
        for label in ["De 320 idle", "Ru 360 own", "Side 568 waiting", "Strip moving 320", "Playing"]:
            self.assertEqual(page.count(f'alt="{label}"'), 1)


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


class ImageWorkflowTest(unittest.TestCase):
    def setUp(self):
        workflows = Path(__file__).resolve().parents[1] / ".github/workflows"
        images = (workflows / "image-build-push.yml").read_text()
        self.e2e = (workflows / "e2e.yml").read_text()
        self.checks, builds = images.split("\n  server:\n", 1)
        self.server, tiers = builds.split("\n  build:\n", 1)
        self.tiers, self.promotion = tiers.split("\n  merge:\n", 1)

    def test_builds_share_workdir_and_server_cache_keys(self):
        for job in (self.server, self.tiers, self.e2e):
            args = job.split("build-args: |", 1)[1].split("cache-from:", 1)[0]
            self.assertIn("SOURCE_DATE_EPOCH=0", args.split())
            if job != self.e2e:
                self.assertIn("BUILD_ID=${{ needs.metadata.outputs.build_id }}", args)
        scope = "scope=image-${{ matrix.platform }}-rust"
        self.assertIn(scope, self.server.split("cache-to:", 1)[1])
        self.assertIn(scope, self.tiers.split("cache-from:", 1)[1].split("cache-to:", 1)[0])

    def test_promotion_requires_server_success_even_when_tests_are_reused(self):
        self.assertEqual(self.checks.count("if: needs.metadata.outputs.master_tested != 'true'"), 2)
        self.assertIn("needs: [metadata, tests, e2e, server]", self.tiers)
        gate = self.tiers.split("if: >-", 1)[1].split("steps:", 1)[0]
        self.assertEqual(
            " ".join(gate.split()),
            "!cancelled() && needs.metadata.result == 'success' && needs.server.result == 'success' && "
            "((needs.tests.result == 'success' && needs.e2e.result == 'success') || "
            "(needs.metadata.outputs.master_tested == 'true' && "
            "needs.tests.result == 'skipped' && needs.e2e.result == 'skipped'))",
        )
        self.assertIn("needs.build.result == 'success'", self.promotion.split("steps:", 1)[0])


class ImagePromotionTest(unittest.TestCase):
    def setUp(self):
        # Even a failed expectation must never contact the registry.
        run = patch("publish_images.subprocess.run")
        self.inspect = run.start()
        self.addCleanup(run.stop)
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)

    def mock_inspect(self, payload=None, returncode=0, stderr=""):
        stdout = json.dumps(payload) if payload is not None else ""
        self.inspect.return_value = subprocess.CompletedProcess(
            ["docker", "buildx", "imagetools", "inspect"], returncode, stdout=stdout, stderr=stderr
        )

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
        self.mock_inspect({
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
        self.mock_inspect({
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
                self.mock_inspect({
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
            self.mock_inspect({
                f"linux/{arch}": {"config": {"Labels": {"org.opencontainers.image.version": version}}}
                for arch, version in zip(ARCHES, versions)
            })
            with self.subTest(versions=versions), self.assertRaises(ValueError):
                published_code("app")

    def test_missing_latest_returns_zero_for_first_publish(self):
        for stderr in (
            "ERROR: docker.io/org/app:latest: not found\n",
            "ERROR: Manifest Unknown\n",
            "ERROR: no such manifest: docker.io/org/app:latest\n",
        ):
            with self.subTest(stderr=stderr):
                self.mock_inspect(returncode=1, stderr=stderr)
                self.assertEqual(published_code("app"), 0)

        for tier in TIERS:
            for arch in ARCHES:
                self.record("a", tier, arch)
        digests = read_digests(self.root / "a", "a")
        self.mock_inspect(returncode=1, stderr="ERROR: app:latest: not found\n")
        commands = promotion_commands(
            "app", digests, ["v1.0.0", "latest"], True, "refs/tags/v1.0.0",
            "a", {"refs/tags/v1.0.0": "a", MASTER: "a"},
        )
        aliases = {arg for cmd in commands for arg in cmd if arg.startswith("app:")}
        self.assertIn("app:latest", aliases)
        self.assertIn("app:light", aliases)

    def test_non_404_inspect_failure_raises(self):
        for stderr in (
            "ERROR: unauthorized: authentication required\n",
            "ERROR: failed to do request: i/o timeout\n",
            "",
        ):
            with self.subTest(stderr=stderr):
                self.mock_inspect(returncode=1, stderr=stderr)
                with self.assertRaises(subprocess.CalledProcessError):
                    published_code("app")

    def test_null_or_missing_labels_raise_value_error(self):
        for payload in (
            {},
            {"config": None},
            {"config": {}},
            {"config": {"Labels": None}},
            {"config": {"Labels": {}}},
            {"config": {"Labels": {"org.opencontainers.image.version": ""}}},
            {"linux/amd64": None},
            {"linux/amd64": {"config": {"Labels": None}}},
            {"linux/amd64": {"config": {"Labels": {}}}},
        ):
            with self.subTest(payload=payload):
                self.mock_inspect(payload)
                with self.assertRaises(ValueError):
                    published_code("app")

    def test_run_with_retry_recovers_from_transient_failure(self):
        delays = []
        self.inspect.side_effect = [
            subprocess.CalledProcessError(1, ["docker"]),
            subprocess.CalledProcessError(1, ["docker"]),
            subprocess.CompletedProcess(["docker"], 0),
        ]
        result = run_with_retry(["docker", "buildx", "imagetools", "create"], attempts=3, base_delay=1.5, sleep=delays.append)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(self.inspect.call_count, 3)
        self.assertEqual(delays, [1.5, 3.0])

        delays.clear()
        self.inspect.reset_mock()
        self.inspect.side_effect = subprocess.CalledProcessError(1, ["docker"])
        with self.assertRaises(subprocess.CalledProcessError):
            run_with_retry(["docker", "buildx", "imagetools", "create"], attempts=3, base_delay=1.0, sleep=delays.append)
        self.assertEqual(self.inspect.call_count, 3)
        self.assertEqual(delays, [1.0, 2.0])

    def test_missing_master_ref_does_not_crash_and_disables_rolling(self):
        ref = "refs/tags/v1.0.0"
        for tier in TIERS:
            for arch in ARCHES:
                self.record("a", tier, arch)
        digests = read_digests(self.root / "a", "a")
        self.mock_inspect({
            "config": {"Labels": {"org.opencontainers.image.version": "0.10.0"}}
        })
        commands = promotion_commands("app", digests, ["v1.0.0", "latest"], True, ref, "a", {ref: "a"})
        aliases = {arg for cmd in commands for arg in cmd if arg.startswith("app:")}
        self.assertIn("app:v1.0.0", aliases)
        self.assertIn("app:latest", aliases)
        self.assertNotIn("app:light", aliases)

    def test_narrowed_ls_remote_command(self):
        tag_cmd = ls_remote_command("refs/tags/v1.2.3")
        self.assertEqual(
            tag_cmd,
            ["git", "ls-remote", "origin", MASTER, "refs/tags/v1.2.3", "refs/tags/v1.2.3^{}"],
        )
        self.assertNotIn("refs/tags/v*", tag_cmd)

        branch_cmd = ls_remote_command("refs/heads/feature")
        self.assertEqual(
            branch_cmd,
            ["git", "ls-remote", "origin", MASTER, "refs/heads/feature"],
        )
        self.assertNotIn("refs/tags/v*", branch_cmd)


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


class PlayWhatsNewTest(unittest.TestCase):
    def setUp(self):
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)

    def test_extracts_matching_version_and_truncates_safely(self):
        changelog = self.root / "CHANGELOG.md"
        changelog.write_text(
            "# Changelog\n\n"
            "## Unreleased\n\n"
            "## 1.1.0 - 2026-12-20\n\n"
            "### Localization support\n\n"
            "- **Five languages**: Added English, French, German, Spanish, and Russian.\n"
            "[Docs](https://example.invalid/docs)\n\n"
            "## 1.0.0 - 2026-12-12\n\n"
            "- Initial release.\n",
            encoding="utf-8",
        )
        notes = extract_changelog_notes(changelog, "v1.1.0-beta-0")
        self.assertIn("Localization support", notes)
        self.assertIn("Five languages: Added English", notes)
        self.assertNotIn("Initial release", notes)
        self.assertNotIn("[Docs]", notes)
        self.assertLessEqual(len(notes), PLAY_MAX_CHARS)

        long_text = "word " * 140
        truncated = truncate_play_notes(long_text)
        self.assertLessEqual(len(truncated), 495)
        self.assertTrue(truncated.endswith("..."))

    def test_multi_locale_overrides_are_version_scoped_and_tag_overrides_core(self):
        changelog = self.root / "CHANGELOG.md"
        changelog.write_text("## 1.1.0 - 2026-12-20\n\n- English notes.\n", encoding="utf-8")
        src = self.root / "src"
        out = self.root / "out"

        # Stale previous release must never leak into v1.1.0.
        old_dir = src / "1.0.0"
        old_dir.mkdir(parents=True)
        (old_dir / "whatsnew-fr-FR").write_text("Anciennes notes 1.0.0\n", encoding="utf-8")

        core_dir = src / "1.1.0"
        core_dir.mkdir(parents=True)
        (core_dir / "whatsnew-fr-FR").write_text("Nouveautes 1.1.0 en francais.\n", encoding="utf-8")
        (core_dir / "whatsnew-de-DE").write_text("Neuheiten 1.1.0 auf Deutsch.\n", encoding="utf-8")
        (core_dir / "whatsnew-es-ES").write_text("Novedades 1.1.0 en espanol.\n", encoding="utf-8")
        (core_dir / "whatsnew-ru-RU").write_text("Новое в 1.1.0 на русском.\n", encoding="utf-8")
        (core_dir / "whatsnew-it-IT").write_text("   \n", encoding="utf-8")
        (core_dir / "notes.txt").write_text("ignored\n", encoding="utf-8")

        tag_dir = src / "v1.1.0-beta-0"
        tag_dir.mkdir(parents=True)
        (tag_dir / "whatsnew-fr-FR").write_text("Beta 0 en francais.\n", encoding="utf-8")

        written = prepare_whatsnew(
            tag="v1.1.0-beta-0",
            out_dir=out,
            changelog_path=changelog,
            source_dir=src,
        )
        self.assertEqual(
            set(written.keys()),
            {"en-US", "fr-FR", "de-DE", "es-ES", "ru-RU"},
        )
        self.assertEqual((out / "whatsnew-en-US").read_text(encoding="utf-8").strip(), "- English notes.")
        self.assertEqual((out / "whatsnew-fr-FR").read_text(encoding="utf-8").strip(), "Beta 0 en francais.")
        self.assertEqual((out / "whatsnew-de-DE").read_text(encoding="utf-8").strip(), "Neuheiten 1.1.0 auf Deutsch.")
        self.assertNotIn("it-IT", written)

        # Release with no matching override directory only emits en-US (no stale leak).
        written_next = prepare_whatsnew(
            tag="v1.2.0",
            out_dir=out,
            changelog_path=changelog,
            source_dir=src,
        )
        self.assertEqual(list(written_next.keys()), ["en-US"])
        self.assertEqual([p.name for p in out.glob("whatsnew-*")], ["whatsnew-en-US"])

    def test_strict_validation_catches_oversized_or_bad_filenames(self):
        src = self.root / "src" / "1.1.0"
        src.mkdir(parents=True)
        (src / "whatsnew-fr-FR").write_text("a" * (PLAY_MAX_CHARS + 10), encoding="utf-8")
        (src / "bad-name").write_text("oops", encoding="utf-8")
        errors = validate_source_dir(self.root / "src")
        self.assertEqual(len(errors), 2)
        with self.assertRaises(ValueError):
            prepare_whatsnew(
                tag="v1.1.0",
                out_dir=self.root / "out",
                changelog_path=self.root / "missing.md",
                source_dir=self.root / "src",
                strict=True,
            )

    def test_play_workflows_use_shared_whatsnew_helper(self):
        workflows = Path(__file__).resolve().parents[1] / ".github/workflows"
        for name in ("release.yml", "publish-google-play.yml"):
            text = (workflows / name).read_text(encoding="utf-8")
            self.assertIn("python3 scripts/prepare_play_whatsnew.py --tag \"$RELEASE_TAG\" --out-dir play-whatsnew", text)
            self.assertIn("whatsNewDirectory: play-whatsnew", text)
        self.assertEqual(
            PLAY_LOCALE_MAP,
            {"en": "en-US", "fr": "fr-FR", "de": "de-DE", "es": "es-ES", "ru": "ru-RU"},
        )


if __name__ == "__main__":
    unittest.main()
