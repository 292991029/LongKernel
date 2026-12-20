"""Decode only data received from the guest. A run spans BEGIN to matching END."""

from dataclasses import dataclass, field


def fields(line):
    result = {}
    for token in line.split()[1:]:
        k, v = token.split("=", 1)
        try:
            v = int(v, 0)
        except ValueError:
            pass
        result[k] = v
    return result


@dataclass
class Run:
    meta: dict
    events: list[dict] = field(default_factory=list)
    slots: str = ""
    ready: list[int] = field(default_factory=list)
    tasks: dict[str, dict] = field(default_factory=dict)
    result: dict = field(default_factory=dict)


def parse(text: str) -> list[Run]:
    runs = []
    item = None
    for line in text.splitlines():
        tag = line.partition(" ")[0]
        if tag in ("ERR", "FATAL", "KERNEL"):
            raise RuntimeError(line)
        if tag == "BEGIN":
            item = Run(fields(line))
        elif item is not None:
            if tag == "END":
                if item.meta["id"] != fields(line)["id"] or not item.result:
                    raise ValueError("Incomplete UART experiment")
                runs.append(item)
                item = None
            elif tag == "EV":
                item.events.append(fields(line))
            elif tag == "TASK":
                t = fields(line)
                item.tasks[t["id"]] = t
            elif tag == "SLOTS":
                item.slots = line[6:]
            elif tag == "READY":
                item.ready = list(bytes.fromhex(line[6:]))
            elif tag == "RESULT":
                item.result = fields(line)
    if item is not None:
        raise ValueError("Truncated UART experiment")
    return runs
