"""Limit Cargo caches and own disposable files for one test invocation."""

import argparse
from contextlib import nullcontext, redirect_stdout
import fcntl
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
GIB = 1024 ** 3
CARGO_TAG = b"Signature: 8a477f597d28d172789f06886806bc55"


def size(paths):
    if not paths:
        return 0
    output = subprocess.check_output(["du", "-sk", *paths], text=True)
    return sum(int(line.split()[0]) * 1024 for line in output.splitlines())


def clean_profile(folder, limit, apply):
    """Hold the same lock as Cargo for both measurement and deletion."""
    lock = folder / ".cargo-lock"
    tag = folder.parent / "CACHEDIR.TAG"
    if not lock.is_file():
        return
    if (
        lock.resolve() != lock
        or tag.resolve() != tag
        or not tag.is_file()
        or not tag.read_bytes().startswith(CARGO_TAG)
    ):
        print(f"跳过未识别的构建目录 {folder}")
        return

    with lock.open("rb") as handle:
        try:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print(f"跳过正在构建的目录 {folder}")
            return

        shared = [folder / name for name in ("deps", "build", ".fingerprint")]
        incremental = folder / "incremental"
        if any(p.is_symlink() for p in [*shared, incremental]):
            print(f"跳过包含符号链接的缓存目录 {folder}")
            return
        shared = [p for p in shared if p.is_dir()]
        used = size(shared)
        # Keep fingerprints and their outputs together. Never remove the profile,
        # the lock, binaries or app and installer bundles.
        remove = list(shared) if used > limit else []
        reclaim = used if remove else 0
        if incremental.is_dir():
            remove.append(incremental)
            reclaim += size([incremental])
        print(f"{folder}  共享缓存 {used / GIB:.2f} / {limit / GIB:g} GiB")
        if remove:
            print(
                "清理" if apply else "可清理",
                f"{reclaim / 2**20:.1f} MiB",
                ", ".join(p.name for p in remove),
            )
            if apply:
                for path in remove:
                    shutil.rmtree(path)


def cache_dir(root):
    folder = root / ".work/build-cache"
    if folder.resolve() != folder or (folder / ".lock").is_symlink():
        raise ValueError("拒绝使用符号链接指向的测试缓存目录")
    return folder


def clean(root, apply, debug_gib=8, release_gib=4):
    cache = cache_dir(root)
    lock_file = cache / ".lock"
    if apply:
        cache.mkdir(parents=True, exist_ok=True)
    with (lock_file.open("a") if apply or lock_file.exists() else nullcontext()) as lock:
        if lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                print("还有测试在运行，推迟共享缓存清理")
                return

        # A killed runner may not have executed TemporaryDirectory.__exit__.
        for path in cache.glob("run-*"):
            marker = path / ".disposable"
            if (
                path.is_symlink()
                or marker.is_symlink()
                or not marker.is_file()
                or time.time() - path.stat().st_mtime < 86400
            ):
                continue
            print("清理" if apply else "可清理", path)
            if apply:
                shutil.rmtree(path)

        for target, debug, release in (
            ("target", debug_gib, release_gib),
            ("sdk/plugins/target", 1, 1),
            ("sdk/plugins/target/wasm32-unknown-unknown", 1, 1),
            (".work/provider-tests-target", 0, 0),
        ):
            clean_profile(root / target / "debug", debug * GIB, apply)
            clean_profile(root / target / "release", release * GIB, apply)


def run(root, command, service):
    cache = cache_dir(root)
    cache.mkdir(parents=True, exist_ok=True)
    with (cache / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_SH)
        with tempfile.TemporaryDirectory(dir=cache, prefix="run-") as tmp:
            scratch = Path(tmp)
            (scratch / ".disposable").touch()
            env = dict(os.environ, LOCAL_AGENT_TEST_SCRATCH=tmp)
            if service and not env.get("LOCAL_AGENT_TEST_SERVICE_BINARY"):
                target = root / "target"
                build = subprocess.run(
                    ["cargo", "build", "--locked", "-p", "local-agent-service", "--target-dir", target],
                    cwd=root,
                    env=env,
                    pass_fds=(lock.fileno(),),
                )
                if build.returncode:
                    return build.returncode
                binary = scratch / "local-agent-service"
                shutil.copy2(target / "debug/local-agent-service", binary)
                env["LOCAL_AGENT_TEST_SERVICE_BINARY"] = str(binary)
            return subprocess.run(
                command, cwd=root, env=env, pass_fds=(lock.fileno(),)
            ).returncode


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", action="store_true", help="执行清理，默认仅预览")
    parser.add_argument("--service", action="store_true", help="为测试准备独立服务副本")
    parser.add_argument("--run", action="store_true", help="执行后续命令并在结束时清理")
    # Keep the child's arguments intact, including Clippy's "-- -D warnings".
    argv = sys.argv[1:]
    boundary = argv.index("--run") + 1 if "--run" in argv else len(argv)
    args = parser.parse_args(argv[:boundary])
    command = argv[boundary:]
    if (args.run or args.service) and not command:
        parser.error("--run 需要指定测试命令")
    try:
        debug = int(os.environ.get("LOCAL_AGENT_DEBUG_CACHE_GIB", "8"))
        release = int(os.environ.get("LOCAL_AGENT_RELEASE_CACHE_GIB", "4"))
    except ValueError:
        parser.error("缓存上限须为整数 GiB")
    if min(debug, release) < 0:
        parser.error("缓存上限不能为负数")
    status = 0
    try:
        if args.run:
            status = run(ROOT, command, args.service)
    finally:
        try:
            # Keep machine-readable test output on stdout intact.
            with redirect_stdout(sys.stderr if args.run else sys.stdout):
                clean(ROOT, args.apply or bool(args.run), debug, release)
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            print(f"缓存清理失败 {error}", file=sys.stderr)
            status = status or 1
    return status if status >= 0 else 128 - status


if __name__ == "__main__":
    sys.exit(main())
