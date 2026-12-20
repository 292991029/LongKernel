"""Offline end-to-end check of the release ZIP in an isolated build directory."""

import json
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BUILD = ROOT / "build"
ARCHIVE = ROOT / "dist" / "LongKernel-0.1.0.zip"


def check():
    BUILD.mkdir(exist_ok=True)
    cache = ROOT / ".tools" / "cache"
    evidence = {}
    with tempfile.TemporaryDirectory(prefix="重建 验证 ", dir=BUILD) as tmp:
        folder = Path(tmp).resolve()
        assert folder.parent == BUILD.resolve()
        with zipfile.ZipFile(ARCHIVE) as z:
            z.extractall(folder)
            evidence["members"] = len(z.namelist())
        project = folder / "LongKernel"
        verified = 0
        for doc in [project / "README.md", *(project / "docs").glob("*.md")]:
            for link in re.findall(r"\]\(([^)]+)\)", doc.read_text(encoding="utf-8")):
                if link.startswith("https://"):
                    continue
                location = (doc.parent / link).resolve()
                assert location.is_relative_to(project) and location.is_file(), (doc.name, link)
                verified += 1
        evidence["local_document_links"] = verified
        local = project / ".tools" / "cache"
        local.mkdir(parents=True)
        for pattern in ("*.tar.xz", "qemu-w64-setup-*.exe"):
            for src in cache.glob(pattern):
                target = local / src.name
                try:
                    target.hardlink_to(src)
                except OSError:
                    shutil.copyfile(src, target)

        def run(*params):
            print(">", *params, flush=True)
            subprocess.run(
                [sys.executable, "-X", "utf8", *params], cwd=project, check=True, timeout=240
            )

        run("tools/setup.py", "--offline", "--qemu-only")
        run("lab.py", "--prebuilt", "smoke")
        run("lab.py", "--prebuilt", "inspect")
        run("lab.py", "pulse")
        run("lab.py", "core", "put ver ready", "crash", "cat ver", "halt")
        run("lab.py", "--prebuilt", "ui", "--offscreen-test")
        evidence["prebuilt"] = ["lab", "pulse", "core", "ui", "inspect"]
        run("tools/setup.py", "--offline")
        run("lab.py", "test")
        run("lab.py", "pack")
        evidence["source_runs"] = json.loads(
            (project / "build/checks/result.json").read_text("utf-8")
        )["runs"]
        binaries = ["LongKernel-rv64.elf", "LongCore-rv64.elf", "LongDesk.bin", "Pulse.bin"]
        evidence["same_binary_in_another_directory"] = {
            n: (ROOT / "dist" / n).read_bytes() == (project / "dist" / n).read_bytes()
            for n in binaries
        }
    (BUILD / "reproduce.json").write_text(json.dumps(evidence, indent=2), encoding="utf-8")
    print(evidence)
    if not all(evidence["same_binary_in_another_directory"].values()):
        raise RuntimeError("Binary differs after relocation. See build/reproduce.json.")


if __name__ == "__main__":
    check()
