"""Command line for capturing and consuming a portable LongKernel experiment."""

from __future__ import annotations

import json
import tempfile
import zipfile
from pathlib import Path

import kernel as k
from native.tools.causal import analyze_case, render, target
from native.tools.replay import Machine, check, open_archive, record, reproduce, result_document

DEFAULT = k.BUILD / "counterexample.lkr"


def capture(opt):
    check(not opt.input and not opt.trace, "record accepts --plan or a discovery client")
    check(not opt.plan or not opt.app, "Use --plan or a discovery client, not both")
    check(not opt.plan or opt.module, "Pass --module for the worker images in the plan")
    check(len(opt.module) <= 2, "A controller may load up to two images")
    check(not (opt.prebuilt and opt.kernel), "Choose --prebuilt or --kernel")
    check(opt.fail_write is None or 0 <= opt.fail_write < 16, "Expected LBA 0..15")
    out = opt.out or DEFAULT
    plan = json.loads(opt.plan.read_text(encoding="utf-8-sig")) if opt.plan else None
    pre = opt.prebuilt
    ctl = opt.app or (Path("checker") if pre else k.PROBES / "checker.rs")
    modules = opt.module or [Path("racer-c") if pre else k.PROBES / "racer.c"]
    kernel = opt.kernel or (k.DIST / "LongKernel-rv64.elf" if pre else k.KERNEL)
    if not (pre or opt.kernel or opt.no_build):
        k.cargo()
    sectors = None
    if plan is not None and "disk" in plan:
        check(
            plan["disk"] == "blank" and not opt.disk and opt.fail_write is None,
            "A blank-disk plan cannot be combined with disk options",
        )
        sectors = bytes(8192)
    if opt.disk:
        with opt.disk.open("rb") as src:
            sectors = src.read(8192)
        check(len(sectors) == 8192, "A recording needs at least 16 sectors of input")
    k.BUILD.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=k.BUILD, prefix="record-") as tmp:

        def client(src, label, debug=False):
            if pre:
                return k.bundled(src)
            if src.suffix in (".rs", ".c"):
                return k.build_client(src, Path(tmp) / (label + ".elf"), debug=debug)
            return src

        driver = client(Path("replay") if pre else k.PROBES / "replay.rs", "driver")
        images = [client(m, f"image-{i}", True) for i, m in enumerate(modules, 1)]
        machine = Machine(
            kernel,
            driver,
            images,
            opt.harts or 1,
            opt.clock or "count",
            opt.timeout,
            opt.fail_write,
            sectors,
        )
        info = record(
            out,
            machine,
            discovery=None if plan else client(ctl, "origin"),
            plan=plan,
            labels=[m.name for m in modules],
        )
        for case in info["cases"]:
            print(f"RECORD {case['name']} steps={len(case['actions'])} {target(case['witness'])}")
        print(f"RECORD PASS | boots={machine.boots} file={out}")
        return info


def consume(opt):
    check(
        not any(
            (
                opt.input,
                opt.module,
                opt.prebuilt,
                opt.plan,
                opt.kernel,
                opt.disk,
                opt.clock,
                opt.fail_write is not None,
            )
        ),
        "replay and analyze load images, input and clock from the .lkr file",
    )
    path = opt.app or DEFAULT
    analyze = opt.action == "analyze"
    check(not (analyze and opt.trace), "--trace is available with replay")
    out = opt.out or path.with_suffix(".md" if analyze else ".replay.json")
    check(
        out.suffix.lower() == (".md" if analyze else ".json"),
        "Use .md for analyze and .json for replay",
    )
    check(path.resolve() != out.resolve(), "A report cannot overwrite its recording")
    reports = []
    with open_archive(path, harts=opt.harts, timeout=opt.timeout) as (info, machine):
        for case in info["cases"]:
            name = case["name"]
            if opt.case and name != opt.case:
                continue
            if analyze:
                data = analyze_case(machine, case)
                reports.append(data)
                print(f"ANALYZE {name} trials={len(data['trials'])} orders={data['orders']}")
            else:
                trace = k.BUILD / f"replay-{name}.log" if opt.trace else None
                trial, _ = reproduce(machine, case, trace=trace)
                reports.append({"name": name, "run": trial, "witness": case["witness"]})
                print(
                    f"REPLAY {name} steps={len(trial['steps'])} cuts={sum(trial['timer_cuts'])} {target(case['witness'])}"
                )
        check(reports, f"No such case: {opt.case}")
        out.parent.mkdir(parents=True, exist_ok=True)
        results = result_document(opt.action, info, machine, reports)
        raw = out.with_suffix(".json") if analyze else out
        check(raw.resolve() != path.resolve(), "A report cannot overwrite its recording")
        raw.write_text(json.dumps(results, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        if analyze:
            out.write_text(render(info, reports), encoding="utf-8")
        print(
            f"{opt.action.upper()} PASS | cases={len(reports)} boots={machine.boots} harts={machine.harts} file={out}"
        )
        return results


def command(opt):
    check(opt.timeout > 0, "--timeout must be positive")
    check(
        not (opt.disk and opt.out and opt.out.resolve() == opt.disk.resolve()),
        "Recording cannot overwrite the input disk",
    )
    try:
        if opt.action in ("rescue", "adapt"):
            from native.tools.rescue import rescue

            opt.app = opt.app or DEFAULT
            return rescue(opt)
        if opt.action == "record":
            check(not opt.case, "Use --case with replay, analyze, rescue or adapt")
            capture(opt)
        else:
            consume(opt)
    except (zipfile.BadZipFile, KeyError, TypeError, IndexError, AttributeError) as exc:
        raise ValueError(f"Invalid recording or plan: {exc}") from exc
