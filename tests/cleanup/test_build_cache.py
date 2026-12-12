import fcntl
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from scripts import build_cache


class BuildCacheTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.profile = self.root / "target/debug"
        self.profile.mkdir(parents=True)
        (self.profile.parent / "CACHEDIR.TAG").write_bytes(build_cache.CARGO_TAG)
        (self.profile / ".cargo-lock").touch()
        for name in ("deps", "build", ".fingerprint", "incremental"):
            (self.profile / name).mkdir()
            (self.profile / name / "file").write_bytes(b"fixture")

    def test_preview_and_under_budget_preserve_shared_cache(self):
        build_cache.clean(self.root, False, debug_gib=0)
        self.assertFalse((self.root / ".work").exists())
        self.assertTrue((self.profile / "incremental/file").exists())
        build_cache.clean(self.root, True)
        self.assertFalse((self.profile / "incremental").exists())
        self.assertTrue((self.profile / "deps/file").exists())

    def test_over_budget_only_removes_compiler_directories(self):
        keep = [
            self.profile / "local-agent-service",
            self.profile / "bundle/macos/Test.app/Contents/Info.plist",
            self.profile / "bundle/pkg/release.pkg",
            self.root / ".work/acceptance/log.txt",
            self.root / ".work/test-results/trace.zip",
            self.root / "output/test.sqlite3",
        ]
        for file in keep:
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text("keep")
        build_cache.clean(self.root, True, debug_gib=0)
        for name in ("deps", "build", ".fingerprint", "incremental"):
            self.assertFalse((self.profile / name).exists())
        for file in keep:
            self.assertEqual(file.read_text(), "keep")

    def test_cargo_lock_and_parallel_runners_protect_caches(self):
        with (self.profile / ".cargo-lock").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            build_cache.clean(self.root, True, debug_gib=0)
        self.assertTrue((self.profile / "incremental/file").exists())
        with (build_cache.cache_dir(self.root) / ".lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_SH)
            build_cache.clean(self.root, True, debug_gib=0)
        self.assertTrue((self.profile / "incremental/file").exists())

    def test_refuses_unknown_targets_and_links(self):
        tag = self.profile.parent / "CACHEDIR.TAG"
        tag.write_text("not cargo")
        build_cache.clean(self.root, True, debug_gib=0)
        self.assertTrue((self.profile / "deps/file").exists())
        tag.write_bytes(build_cache.CARGO_TAG)
        protected = self.root / "data"
        (self.profile / "deps").rename(protected)
        (self.profile / "deps").symlink_to(protected)
        build_cache.clean(self.root, True, debug_gib=0)
        self.assertTrue((protected / "file").exists())
        (self.root / ".work").rename(self.root / "archive")
        (self.root / ".work").symlink_to(protected)
        with self.assertRaises(ValueError):
            build_cache.clean(self.root, True)

    def test_orphan_recovery_requires_age_and_marker(self):
        cache = build_cache.cache_dir(self.root)
        for name in ("run-old", "run-new", "run-unknown"):
            folder = cache / name
            folder.mkdir(parents=True)
            if name != "run-unknown":
                (folder / ".disposable").touch()
            if name != "run-new":
                os.utime(folder, (1, 1))
        build_cache.clean(self.root, True)
        self.assertFalse((cache / "run-old").exists())
        self.assertTrue((cache / "run-new").exists())
        self.assertTrue((cache / "run-unknown").exists())

    def test_run_forwards_clippy_separator_and_lint_flags(self):
        command = ["cargo", "clippy", "--locked", "--", "-D", "warnings"]
        with patch.object(sys, "argv", ["build_cache.py", "--run", *command]), \
                patch.object(build_cache, "run", return_value=0) as run, \
                patch.object(build_cache, "clean"):
            self.assertEqual(build_cache.main(), 0)
        run.assert_called_once_with(build_cache.ROOT, command, False)

    def test_failed_test_reclaims_own_scratch_and_keeps_exit_code(self):
        script = self.root / "scripts/build_cache.py"
        script.parent.mkdir()
        shutil.copyfile(build_cache.__file__, script)
        result = subprocess.run([
            sys.executable, script, "--run", sys.executable, "-c",
            "import os, pathlib, sys; "
            "p = pathlib.Path(os.environ['LOCAL_AGENT_TEST_SCRATCH']); "
            "(p / 'vite').mkdir(); print(p); sys.exit(23)",
        ], text=True, capture_output=True)
        self.assertEqual(result.returncode, 23, result.stderr)
        scratch = Path(result.stdout.strip())
        self.assertEqual(scratch.parent, build_cache.cache_dir(self.root))
        self.assertFalse(scratch.exists())
        self.assertFalse((self.profile / "incremental").exists())

    def test_service_uses_disposable_copy_or_explicit_binary(self):
        service = self.profile / "local-agent-service"
        service.write_text("debug")
        for override in ("", str(service)):
            with self.subTest(override=override), patch.dict(
                os.environ, LOCAL_AGENT_TEST_SERVICE_BINARY=override
            ), patch.object(build_cache.subprocess, "run") as run:
                run.return_value.returncode = 0
                self.assertEqual(build_cache.run(self.root, ["node", "test"], True), 0)
                env = run.call_args.kwargs["env"]
                binary = Path(env["LOCAL_AGENT_TEST_SERVICE_BINARY"])
                self.assertEqual(run.call_count, 1 if override else 2)
                if override:
                    self.assertEqual(binary, service)
                else:
                    self.assertEqual(binary.parent, Path(env["LOCAL_AGENT_TEST_SCRATCH"]))
                    self.assertFalse(binary.exists())
                self.assertEqual(service.read_text(), "debug")
