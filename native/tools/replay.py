"""Portable counterexamples. Only ELF guests, an opaque input and normal ABI calls reach S mode."""

from __future__ import annotations

import hashlib
import json
import re
import struct
import subprocess
import tempfile
import zipfile
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

import kernel as k

FORMAT = "LongKernel/replay/1"
# These numbers are also checked against the generated SDK when testing a release.
OPS = {
    "pick": 0x4C16,
    "advance": 0x4C2C,
    "start": 0x4C11,
    "crash": 0x4C29,
    "commit": 0x4C25,
    "take": 0x4C26,
}
TASK = ("image", "arg", "priority", "deadline", "parked")
BANNER = re.compile(r"LongKernel native \| ABI ([0-9.]+) .* release=([0-9.]+)")
U64 = (1 << 64) - 1


def check(test, message):
    if not test:
        raise ValueError(message)


def fields(items):
    row = {}
    for item in items:
        key, value = item.split("=", 1)
        row[key] = value if key == "digest" else int(value, 0)
    return row


def normalize_case(case, images):
    name = case["name"]
    check(isinstance(name, str) and re.fullmatch(r"[a-zA-Z0-9_-]{1,48}", name), "Invalid case name")
    tasks, actions = [], []
    check(1 <= len(case["tasks"]) <= 8, f"{name}: expected 1..8 tasks")
    for args in case["tasks"]:
        check(isinstance(args, dict) and set(args) <= set(TASK), f"{name}: unknown spawn argument")
        task = dict(zip(TASK, (1, 0, 1, 0, 0)))
        task.update(args)
        check(
            all(type(x) is int and 0 <= x <= U64 for x in task.values()),
            f"{name}: invalid spawn value",
        )
        check(
            1 <= task["image"] <= images and task["parked"] in (0, 1),
            f"{name}: unknown image or state",
        )
        tasks.append(task)
    check(1 <= len(case["actions"]) <= 256, f"{name}: expected 1..256 actions")
    for step in case["actions"]:
        if type(step) is int:
            step = {"pick": step}
        check(isinstance(step, dict) and len(step) == 1, f"{name}: expected a single action")
        op, arg = next(iter(step.items()))
        check(op in OPS and type(arg) is int and 0 <= arg <= U64, f"{name}: invalid action {step}")
        if op in ("pick", "advance", "start"):
            check(1 <= arg <= len(tasks), f"{name}: invalid task {arg}")
        if op in ("commit", "take"):
            check(arg == 0, f"{name}: {op} takes 0")
        if op == "crash":
            check(arg < 256, f"{name}: invalid pending mask")
        actions.append({op: arg})
    return {"name": name, "tasks": tasks, "actions": actions}


def discoveries(output, images):
    """Read a discovery controller's actual inputs and reduced witness, never infer a schedule."""
    cases = {}
    for line in output.splitlines():
        if not line.startswith(("LKTASK ", "LKROOT ", "REPLAY ")):
            continue
        tag, name, *parts = line.split()
        data = fields(parts)
        case = cases.setdefault(name, {"name": name, "tasks": [], "actions": [], "steps": []})
        if tag == "LKTASK":
            check(data.pop("task") == len(case["tasks"]) + 1, f"{name}: out-of-order task")
            case["tasks"].append(data)
        elif tag == "LKROOT":
            check("digest" not in case, f"{name}: duplicate root")
            case["digest"] = data["digest"]
        else:
            check(
                data["step"] == len(case["steps"]) + 1 and "digest" in data, f"{name}: missing step"
            )
            check(
                data.get("op") in (OPS["advance"], OPS["pick"]),
                f"{name}: expected a PICK or ADVANCE opcode at step {data['step']}",
            )
            action = "advance" if data["op"] == OPS["advance"] else "pick"
            case["actions"].append({action: data["task"]})
            case["steps"].append(data)
    check(cases, "No LKTASK/LKROOT/REPLAY records. Use a discovery controller or --plan.")
    return [(normalize_case(c, images), c) for c in cases.values()]


def wire(tasks, paths):
    stream = bytearray(struct.pack("<8sQQQ", b"LKRUN1", len(tasks), len(paths), 0))
    for t in tasks:
        stream += struct.pack("<5Q", *(t[key] for key in TASK))
    for path in paths:
        stream += struct.pack("<Q", len(path))
        for action in path:
            op, arg = next(iter(action.items()))
            stream += struct.pack("<QQ", OPS[op], arg)
    return bytes(stream)


def runs(output, paths, n):
    results = []
    trial = None
    for line in output.splitlines():
        if not line.startswith(
            ("LKBEGIN ", "LKSTEP ", "LKGRAPH ", "LKROW ", "LKEDGE ", "LKSTATE ", "LKEND ")
        ):
            continue
        tag, *parts = line.split()
        row = fields(parts)
        if tag == "LKBEGIN":
            check(trial is None and row.pop("trial") == len(results), "Unexpected trial order")
            trial = {
                "initial": row,
                "timer_cuts": [],
                "steps": [],
                "rows": [],
                "edges": [],
                "states": [],
            }
        elif trial is None:
            raise ValueError("Output outside trial")
        elif tag == "LKSTEP":
            trial["timer_cuts"].append(row.pop("cuts"))
            trial["steps"].append(row)
        elif tag == "LKGRAPH":
            trial["graph"] = row["valid"]
        elif tag == "LKROW":
            trial["rows"].append(row)
        elif tag == "LKEDGE":
            trial["edges"].append(row)
        elif tag == "LKSTATE":
            trial["states"].append(row)
        elif tag == "LKEND":
            trial["complete"] = row["complete"]
            check(
                len(trial["states"]) == n and len(trial["rows"]) == n * trial["graph"],
                "Incomplete task graph",
            )
            check(len(results) < len(paths), "Unexpected extra trial")
            path = paths[len(results)]
            check(
                len(trial["steps"]) <= len(path)
                and (not row["complete"] or len(trial["steps"]) == len(path)),
                "Incomplete steps",
            )
            for i, (step, act) in enumerate(zip(trial["steps"], path), 1):
                op, arg = next(iter(act.items()))
                check(
                    (step["step"], step["op"], step["arg"]) == (i, OPS[op], arg),
                    f"Unexpected action at {i}",
                )
            # Cross-check that the kernel's transitive AFFECTED query agrees with
            # traversal of the direct CAUSE rows returned to the external caller.
            for src in trial["rows"]:
                mask = 1 << (src["task"] - 1)
                while True:
                    prev = mask
                    for edge in trial["edges"]:
                        if mask & (1 << (edge["src"] - 1)):
                            mask |= 1 << (edge["dst"] - 1)
                    if mask == prev:
                        break
                check(mask == src["affected"], "Inconsistent rollback graph")
            results.append(trial)
            trial = None
    check(
        len(results) == len(paths) and trial is None and "REPLAY DRIVER PASS" in output,
        "Missing driver result",
    )
    return results


@dataclass
class Machine:
    kernel: Path
    driver: Path
    modules: list[Path]
    harts: int = 1
    clock: str = "count"
    timeout: float = 30
    fail_write: int | None = None
    sectors: bytes | None = None
    boots: int = 0
    version: tuple | None = None

    def boot(self, app, *, payload=None, trace=None):
        k.BUILD.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=k.BUILD, prefix="trial-") as temp:
            disk = None
            if self.sectors is not None:
                # Only the visible sixteen sectors travel with a recording.
                disk = Path(temp) / "scratch.img"
                disk.write_bytes(self.sectors.ljust(65536, b"\0"))
            output = k.boot(
                app,
                kernel=self.kernel,
                modules=self.modules,
                harts=self.harts,
                clock=self.clock,
                timeout=self.timeout,
                fail_write=self.fail_write,
                disk=disk,
                payload=payload,
                trace=trace,
            )
        self.boots += 1
        banner = BANNER.search(output)
        check(
            banner and (self.version is None or self.version == banner.groups()),
            "Inconsistent kernel ABI or release",
        )
        self.version = banner.groups()
        return output

    def run(self, case, paths, trace=None):
        payload = wire(case["tasks"], paths)
        output = self.boot(self.driver, payload=payload, trace=trace)
        return runs(output, paths, len(case["tasks"])), output

    def variants(self, case, paths):
        """A successful commit invalidates marks. Device faults are also one-shot."""
        cold = any("commit" in a or "take" in a for a in case["actions"])
        batch = []
        used = 32 + 40 * len(case["tasks"])
        for path in paths:
            needed = 8 + 16 * len(path)
            if batch and (cold or len(batch) >= 256 or used + needed > 65536):
                yield from self.run(case, batch)[0]
                batch = []
                used = 32 + 40 * len(case["tasks"])
            batch.append(path)
            used += needed
        if batch:
            yield from self.run(case, batch)[0]


def observations(run, kind, task):
    """An alternate path may expose the same failure at a different step."""
    last = {}
    for s in run["steps"]:
        if s["task"]:
            last[s["task"]] = s
        if s["conflict"] and kind in (None, "race"):
            yield dict(
                kind="race",
                **{
                    key: s[key] for key in ("task", "image", "ip", "addr", "page", "write", "peers")
                },
            )
        if s["cycles"] and kind in (None, "cycle"):
            members = []
            for i in range(8):
                if s["cycles"] & (1 << i):
                    at = last[i + 1]
                    members.append(
                        [
                            i + 1,
                            (s["waits"] >> (4 * i)) & 15,
                            (s["resources"] >> (8 * i)) & 255,
                            at["image"],
                            at.get("tail_ip", at["ip"]),
                        ]
                    )
            yield {"kind": "cycle", "members": members}
        if s["event"] == 11 and kind in (None, "fault"):
            yield dict(
                kind="fault",
                ip=s.get("tail_ip", s["ip"]),
                **{key: s[key] for key in ("task", "image", "object", "fault")},
            )
        if s["op"] == OPS["commit"] and s["status"] and kind in (None, "commit-error"):
            yield {"kind": "commit-error", "code": s["status"]}
        if kind == "exit" and s["event"] == 2 and s["task"] == task:
            yield {
                "kind": "exit",
                "task": task,
                "image": s["image"],
                "value": s["object"],
                "ip": s.get("tail_ip", s["ip"]),
            }


def witness(run, kind=None, task=None, *, goal=None):
    """Prefer an exact requested observation, even after an unrelated one."""
    first = None
    for hit in observations(run, kind, task):
        if first is None:
            first = hit
        if goal is None or all(key in hit and hit[key] == value for key, value in goal.items()):
            return hit
    return first


def compare(name, expected, actual, *, partial=False):
    """Stop at the first mismatching observation, before summarizing an endpoint."""

    def row(where, want, got):
        for key in sorted(want if partial else set(want) | set(got)):
            if key not in got or key not in want or want[key] != got[key]:
                raise ValueError(
                    f"{name}: divergence at {where}.{key}, expected {want.get(key)}, observed {got.get(key)}"
                )

    row(
        "initial",
        {"digest": expected["digest"]} if partial else expected["initial"],
        actual["initial"],
    )
    for i, (want, got) in enumerate(zip(expected["steps"], actual["steps"]), 1):
        row(f"step {i}", want, got)
    check(
        len(expected["steps"]) == len(actual["steps"]),
        f"{name}: divergence at step {min(len(expected['steps']), len(actual['steps'])) + 1}, step count differs",
    )
    if not partial:
        for key in ("complete", "graph", "states", "rows", "edges"):
            check(expected[key] == actual[key], f"{name}: divergence in {key}")
    check(actual["complete"], f"{name}: unavailable action at step {len(actual['steps'])}")


def fingerprint(data):
    return hashlib.sha256(data).hexdigest()


def write_archive(path, machine, manifest):
    files = {"kernel.elf": machine.kernel.read_bytes(), "driver.elf": machine.driver.read_bytes()}
    for i, file in enumerate(machine.modules, 1):
        files[f"image-{i}.elf"] = file.read_bytes()
    if machine.sectors is not None:
        files["sectors.bin"] = machine.sectors
    manifest["files"] = {name: fingerprint(data) for name, data in files.items()}
    files["manifest.json"] = (json.dumps(manifest, indent=2, ensure_ascii=False) + "\n").encode()
    path.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        target = Path(tmp) / "session.lkr"
        with zipfile.ZipFile(target, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            for name, data in files.items():
                archive.writestr(name, data)
        target.replace(path)


def symbols(machine, entries):
    from native.tools.report import resolve_pc

    result = {}
    for entry in entries:
        for s in entry["expected"]["steps"]:
            image = s["image"]
            for ip in (s["ip"], s.get("tail_ip", 0)):
                key = f"{image}/{ip:#x}"
                if image and ip and key not in result:
                    func, file, ln, src = resolve_pc(machine.modules[image - 1], ip)
                    if func or file:
                        result[key] = {
                            "function": func,
                            "file": Path(file).name,
                            "line": ln,
                            "source": src.strip(),
                        }
    return result


def record(path, machine, *, discovery=None, plan=None, labels=None):
    check(path.suffix.lower() == ".lkr", "Recordings use the .lkr extension")
    check(1 <= len(machine.modules) <= 2, "Record requires one or two worker ELFs")
    check((discovery is None) != (plan is None), "Choose a discovery controller or a plan")
    versions = subprocess.check_output([k.QEMU, "--version"], text=True).splitlines()[0]
    origins = []
    if discovery:
        discovered = machine.boot(discovery)
        origins = discoveries(discovered, len(machine.modules))
    else:
        for c in plan["cases"]:
            origins.append((normalize_case(c, len(machine.modules)), c))
    check(origins and len(origins) <= 32, "Expected 1..32 cases")
    check(len({c["name"] for c, _ in origins}) == len(origins), "Duplicate case name")
    entries = []
    for case, original in origins:
        name = case["name"]
        observed, output = machine.run(case, [case["actions"]])
        trial = observed[0]
        if discovery:
            compare(name, original, trial, partial=True)
        else:
            check(trial["complete"], f"{name}: unavailable action at step {len(trial['steps'])}")
        goal = original.get("goal", {})
        check(isinstance(goal, dict), f"{name}: invalid goal")
        hit = witness(trial, goal.get("kind"), goal.get("task"), goal=goal)
        check(
            hit and all(key in hit and hit[key] == val for key, val in goal.items()),
            f"{name}: target not observed, got {hit}",
        )
        if hit["kind"] == "commit-error" and machine.fail_write is not None:
            check(
                f"kind=1 lba={machine.fail_write} status=1" in output,
                "Missing injected VirtIO failure",
            )
        if discovery:
            check(
                name not in ("race", "cycle") or hit["kind"] == name, f"{name}: different witness"
            )
        entries.append({**case, "witness": hit, "expected": trial})
    abi, release = machine.version
    manifest = {
        "format": FORMAT,
        "abi": abi,
        "release": release,
        "qemu": versions,
        "clock": machine.clock,
        "harts": machine.harts,
        "fail_write": machine.fail_write,
        "modules": labels or [m.name for m in machine.modules],
        "discovery": fingerprint(discovery.read_bytes()) if discovery else None,
        "cases": entries,
        "locations": symbols(machine, entries),
    }
    write_archive(path, machine, manifest)
    return manifest


@contextmanager
def open_archive(path, *, harts=None, timeout=30):
    """Only known member names are copied into the VM's private directory."""
    k.BUILD.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=k.BUILD, prefix="replay-") as tmp:
        folder = Path(tmp)
        with zipfile.ZipFile(path) as archive:

            def read(name):
                info = archive.getinfo(name)
                check(info.file_size <= 32 * 1024 * 1024, f"Oversize replay member {name}")
                return archive.read(name)

            info = json.loads(read("manifest.json"))
            check(info["format"] == FORMAT, "Unknown replay format")
            count = len(info["modules"])
            check(
                1 <= count <= 2
                and info["clock"] in ("count", "wall")
                and info["harts"] in range(1, 5),
                "Invalid machine settings",
            )
            files = info["files"]
            sectors = None

            def materialize(name):
                data = read(name)
                check(
                    files[name] == fingerprint(data), f"{name}: ELF or input differs from recording"
                )
                dest = folder / name
                dest.write_bytes(data)
                return dest

            if "sectors.bin" in files:
                sectors = materialize("sectors.bin").read_bytes()
                check(len(sectors) == 8192 and info["fail_write"] is None, "Invalid disk snapshot")
            machine = Machine(
                materialize("kernel.elf"),
                materialize("driver.elf"),
                [materialize(f"image-{i}.elf") for i in range(1, count + 1)],
                harts or info["harts"],
                info["clock"],
                timeout,
                info["fail_write"],
                sectors,
                version=(info["abi"], info["release"]),
            )
            check(1 <= len(info["cases"]) <= 32, "Invalid case count")
            for c in info["cases"]:
                check(normalize_case(c, count)["actions"] == c["actions"], "Non-canonical actions")
        yield info, machine


def result_document(command, info, machine, reports):
    """CLI and release artifacts intentionally expose the same JSON fields."""
    source = {item["name"]: item for item in info["cases"]}
    return {
        "format": "LongKernel/result/1",
        "command": command,
        "release": info["release"],
        "abi": info["abi"],
        "recorded_harts": info["harts"],
        "harts": machine.harts,
        "clock": machine.clock,
        "boots": machine.boots,
        "modules": info["modules"],
        "locations": info["locations"],
        "cases": [
            {
                **data,
                "tasks": source[data["name"]]["tasks"],
                "actions": source[data["name"]]["actions"],
            }
            for data in reports
        ],
    }


def reproduce(machine, case, *, trace=None):
    observed, out = machine.run(case, [case["actions"]], trace=trace)
    trial = observed[0]
    compare(case["name"], case["expected"], trial)
    hit = case["witness"]
    check(
        witness(trial, hit["kind"], hit.get("task"), goal=hit) == hit,
        f"{case['name']}: different witness",
    )
    if hit["kind"] == "commit-error" and machine.fail_write is not None:
        check(f"kind=1 lba={machine.fail_write} status=1" in out, "Missing injected VirtIO failure")
    return trial, out
