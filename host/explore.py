"""Fork real guest execution at each time slice and retain the observed outcomes."""

from __future__ import annotations

import csv
import json
from dataclasses import asdict, dataclass

from .board import BUILD, Board
from .protocol import Run, parse


@dataclass
class Sweep:
    original: Run
    branches: list[Run]

    @property
    def deadline(self):
        return self.original.meta["due"] * 1000

    @property
    def latest(self):
        return max(
            (i for i, row in enumerate(self.branches) if row.result["a_us"] <= self.deadline),
            default=None,
        )

    def near(self, tick: int):
        # Show the reference run, immediate switch, selected switch and its neighbor.
        cases = sorted({0, tick, min(tick + 1, len(self.branches) - 1)})
        return [self.original, *(self.branches[i] for i in cases)], 1 + cases.index(tick)


def explore(background=10, hold=2, due=10, *, clock="count", log=None, progress=None):
    """Only the monitor changes policy. The PC, CPU charges and clocks come from the guest."""
    with Board(clock, app=None) as vm:
        if log:
            log.write(vm.banner)

        def run(command):
            answer = vm.command(command)
            if log:
                log.write("lk> " + answer)
            (row,) = parse(answer)
            return row

        entry = run(f"watch {background} {hold} {due}")
        n = entry.meta["bg"]
        run("mark")
        original = run("go fixed")
        branches = []
        for tick in range(n + 1):
            if progress:
                progress(tick, n + 1)
            state = run("back")
            if tick:
                run("step 1 fixed")
                state = run("mark")
            result = run("go pi")
            changes = [e["tick"] for e in result.events if e["kind"] == "pi"]
            if (
                changes != [tick]
                or len(state.slots) != tick
                or not result.slots.startswith(state.slots)
                or not result.result["complete"]
            ):
                raise RuntimeError("Guest did not resume at the requested checkpoint")
            result.meta["switch_after"] = changes[0]
            branches.append(result)
        return Sweep(original, branches)


def report(clock="count"):
    out = BUILD / ("rescue" if clock == "count" else "wall-rescue")
    out.mkdir(exist_ok=True, parents=True)
    with (out / "uart.txt").open("w", encoding="utf-8") as f:
        sample = explore(clock=clock, log=f)
    evidence = asdict(sample)
    evidence.update(clock=clock, last_on_time=sample.latest, deadline_us=sample.deadline)
    (out / "result.json").write_text(json.dumps(evidence, indent=2), encoding="utf-8")
    with (out / "results.csv").open("w", encoding="utf-8-sig", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["切换前已跑片数", "A 完成片", "A 用时 μs", "距期限 μs", "执行序列"])
        for r in [sample.original, *sample.branches]:
            cols = [
                r.meta.get("switch_after", "fixed"),
                r.result["a_end"],
                r.result["a_us"],
                sample.deadline - r.result["a_us"],
                r.slots,
            ]
            writer.writerow(cols)
            print("%5s  end=%2d  %5d us  margin=%+5d us  %s" % tuple(cols))
    print("Last on-time switch after", sample.latest, "slots")
    print(out)
