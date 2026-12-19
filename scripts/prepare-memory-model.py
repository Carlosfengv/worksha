"""Verify or stage optional E5/BGE test fixtures. These are never bundled."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SPECS = ROOT / "crates/local-agent-service/src/task_memory"
RESOURCES = ROOT / "src-tauri/resources/task-memory"


def verify(path, digest):
    with path.open("rb") as source:
        sha = hashlib.sha256()
        for block in iter(lambda: source.read(1024 * 1024), b""):
            sha.update(block)
    if sha.hexdigest() != digest:
        raise SystemExit(f"Checksum mismatch for {path.name}")


def prepare(model, source):
    spec = json.loads((SPECS / f"{model}.json").read_text())
    dest = RESOURCES / model
    if dest.exists():
        for name, digest in spec["files"].items():
            verify(dest / name, digest)
        print(f"Verified existing {model} resources")
        return
    with tempfile.TemporaryDirectory(dir=dest.parent, prefix=".staging-") as tmp:
        staging = Path(tmp) / model
        for name, digest in spec["files"].items():
            target = staging / name
            target.parent.mkdir(parents=True, exist_ok=True)
            if source:
                shutil.copyfile(source / name, target)
            else:
                repo = spec.get("tokenizer", spec["model"]) if name == "tokenizer.json" else spec["model"]
                subprocess.run([
                    "curl", "--fail", "--location", "--proto", "=https", "--retry", "3",
                    "--connect-timeout", "20", "--max-time", "1800", "--output", str(target),
                    f"https://huggingface.co/{repo}/{name}",
                ], check=True)
            verify(target, digest)
        staging.rename(dest)
    print(f"Verified and prepared {model} resources")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--from-dir", type=Path, help="reuse an offline copy of the pinned files")
    parser.add_argument("--model", choices=("e5", "bge", "all"))
    args = parser.parse_args()
    # Preserve the original flat E5 offline layout.
    model = args.model or ("e5" if args.from_dir and (args.from_dir / "e5-small.mlpackage").exists() else "all")
    for name in (("e5", "bge") if model == "all" else (model,)):
        source = args.from_dir
        if source and model == "all":
            source = source / name
        prepare(name, source)


if __name__ == "__main__":
    main()
