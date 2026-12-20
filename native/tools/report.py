"""Pure-Python ELF64 + DWARF v4/v5 source-level counterexample symbolizer and report generator."""

from __future__ import annotations

import re
import struct
from collections import Counter
from pathlib import Path

import kernel as k
from native.sdk.build import compile_client

PC_RE = re.compile(r"\b(race_pc|fault_pc|ipi_pc|conflict_pc|resumed_pc|at)=(0x[0-9a-fA-F]+)")
INT_RE = re.compile(
    r"hart:(\d+), async:([01]), cause:([0-9a-fA-F]+), epc:(0x[0-9a-fA-F]+), tval:(0x[0-9a-fA-F]+), desc=(\w+)"
)


def _uleb128(data: bytes, off: int) -> tuple[int, int]:
    val = 0
    shift = 0
    while off < len(data):
        b = data[off]
        off += 1
        val |= (b & 0x7F) << shift
        if (b & 0x80) == 0:
            break
        shift += 7
    return val, off


def _sleb128(data: bytes, off: int) -> tuple[int, int]:
    val = 0
    shift = 0
    b = 0
    while off < len(data):
        b = data[off]
        off += 1
        val |= (b & 0x7F) << shift
        shift += 7
        if (b & 0x80) == 0:
            break
    if shift < 64 and (b & 0x40):
        val |= -(1 << shift)
    return val, off


def _cstr(data: bytes, off: int) -> tuple[str, int]:
    end = data.find(b"\x00", off)
    if end == -1:
        return "", len(data)
    return data[off:end].decode("utf-8", errors="replace"), end + 1


def _parse_sections(elf: bytes) -> dict[str, bytes]:
    if len(elf) < 64 or elf[:6] != b"\x7fELF\x02\x01":
        return {}
    shoff = struct.unpack_from("<Q", elf, 40)[0]
    shent, shnum, shstr = struct.unpack_from("<HHH", elf, 58)
    str_off, str_sz = struct.unpack_from("<QQ", elf, shoff + shstr * shent + 24)
    shstrtab = elf[str_off : str_off + str_sz]
    out: dict[str, bytes] = {}
    for i in range(shnum):
        name_off, sh_type, _, _, off, sz = struct.unpack_from("<IIQQQQ", elf, shoff + i * shent)
        if sh_type == 8:  # SHT_NOBITS
            continue
        name, _ = _cstr(shstrtab, name_off)
        out[name] = elf[off : off + sz]
    return out


def _find_symbol(sections: dict[str, bytes], pc: int) -> str:
    symtab = sections.get(".symtab", b"")
    strtab = sections.get(".strtab", b"")
    if not symtab or not strtab:
        return ""
    for i in range(0, len(symtab) - 23, 24):
        st_name, st_info, _, _, st_value, st_size = struct.unpack_from("<IBBHQQ", symtab, i)
        if st_value == 0:
            continue
        st_type = st_info & 0xF
        if st_type not in (2, 0):  # STT_FUNC or STT_NOTYPE
            continue
        if st_size > 0 and st_value <= pc < st_value + st_size:
            name, _ = _cstr(strtab, st_name)
            return name
    return ""


def _read_form(data: bytes, off: int, form: int, debug_str: bytes, line_str: bytes):
    if form == 0x08:  # DW_FORM_string
        return _cstr(data, off)
    if form == 0x0E:  # DW_FORM_strp
        s_off = struct.unpack_from("<I", data, off)[0]
        return _cstr(debug_str, s_off)[0], off + 4
    if form == 0x1F:  # DW_FORM_line_strp
        s_off = struct.unpack_from("<I", data, off)[0]
        return _cstr(line_str, s_off)[0], off + 4
    if form == 0x0B:  # DW_FORM_data1
        return data[off], off + 1
    if form == 0x05:  # DW_FORM_data2
        return struct.unpack_from("<H", data, off)[0], off + 2
    if form == 0x06:  # DW_FORM_data4
        return struct.unpack_from("<I", data, off)[0], off + 4
    if form == 0x07:  # DW_FORM_data8
        return struct.unpack_from("<Q", data, off)[0], off + 8
    if form == 0x1E:  # DW_FORM_data16
        return data[off : off + 16], off + 16
    if form == 0x0F:  # DW_FORM_udata
        return _uleb128(data, off)
    return None, off


def _parse_debug_line_unit(
    data: bytes, start: int, debug_str: bytes, line_str: bytes
) -> tuple[int, list[tuple[int, int, str, int]]]:
    off = start
    unit_len = struct.unpack_from("<I", data, off)[0]
    off += 4
    if unit_len == 0xFFFFFFFF:
        unit_len = struct.unpack_from("<Q", data, off)[0]
        off += 8
        off_size = 8
    else:
        off_size = 4
    unit_end = off + unit_len
    version = struct.unpack_from("<H", data, off)[0]
    off += 2
    if version not in (4, 5):
        return unit_end, []

    addr_size = 8
    if version == 5:
        addr_size = data[off]
        off += 2  # address_size + segment_selector_size

    header_len = struct.unpack_from("<Q" if off_size == 8 else "<I", data, off)[0]
    off += off_size
    prog_start = off + header_len

    min_inst_len = data[off]
    max_ops = data[off + 1]
    default_is_stmt = data[off + 2]
    line_base = struct.unpack_from("<b", data, off + 3)[0]
    line_range = data[off + 4]
    opcode_base = data[off + 5]
    off += 6
    std_lengths = list(data[off : off + opcode_base - 1])
    off += opcode_base - 1

    dirs: list[str] = []
    files: list[tuple[str, int]] = []
    if version == 4:
        dirs.append("")
        while off < prog_start and data[off] != 0:
            d, off = _cstr(data, off)
            dirs.append(d)
        off += 1
        while off < prog_start and data[off] != 0:
            fname, off = _cstr(data, off)
            dir_idx, off = _uleb128(data, off)
            _, off = _uleb128(data, off)
            _, off = _uleb128(data, off)
            files.append((fname, dir_idx))
    else:
        dir_fmt_cnt = data[off]
        off += 1
        dir_fmts = []
        for _ in range(dir_fmt_cnt):
            ct, off = _uleb128(data, off)
            fm, off = _uleb128(data, off)
            dir_fmts.append((ct, fm))
        dir_cnt, off = _uleb128(data, off)
        for _ in range(dir_cnt):
            path_val = ""
            for ct, fm in dir_fmts:
                val, off = _read_form(data, off, fm, debug_str, line_str)
                if ct == 1 and isinstance(val, str):
                    path_val = val
            dirs.append(path_val)

        file_fmt_cnt = data[off]
        off += 1
        file_fmts = []
        for _ in range(file_fmt_cnt):
            ct, off = _uleb128(data, off)
            fm, off = _uleb128(data, off)
            file_fmts.append((ct, fm))
        file_cnt, off = _uleb128(data, off)
        for _ in range(file_cnt):
            fname = ""
            dir_idx = 0
            for ct, fm in file_fmts:
                val, off = _read_form(data, off, fm, debug_str, line_str)
                if ct == 1 and isinstance(val, str):
                    fname = val
                elif ct == 2 and isinstance(val, int):
                    dir_idx = val
            files.append((fname, dir_idx))

    def file_path(idx: int) -> str:
        adj = idx - 1 if version == 4 else idx
        if not (0 <= adj < len(files)):
            return ""
        name, didx = files[adj]
        d = dirs[didx] if 0 <= didx < len(dirs) else ""
        if not d or Path(name).is_absolute():
            return name
        return str(Path(d) / name)

    ranges: list[tuple[int, int, str, int]] = []
    addr = 0
    op_index = 0
    file_idx = 1
    line = 1
    _is_stmt = default_is_stmt
    prev: tuple[int, str, int] | None = None
    off = prog_start
    while off < unit_end:
        op = data[off]
        off += 1
        if op == 0:
            length, off = _uleb128(data, off)
            ext_end = off + length
            sub = data[off]
            off += 1
            if sub == 1:  # end_sequence
                if prev is not None and addr > prev[0]:
                    ranges.append((prev[0], addr, prev[1], prev[2]))
                prev = None
                addr = 0
                op_index = 0
                file_idx = 1
                line = 1
                _is_stmt = default_is_stmt
            elif sub == 2:  # set_address
                fmt = "<Q" if addr_size == 8 else "<I"
                addr = struct.unpack_from(fmt, data, off)[0]
                op_index = 0
            elif sub == 3 and version == 4:  # define_file
                fname, off = _cstr(data, off)
                didx, off = _uleb128(data, off)
                files.append((fname, didx))
            off = ext_end
        elif op < opcode_base:
            if op == 1:  # copy
                cur = (addr, file_path(file_idx), line)
                if prev is not None and addr > prev[0]:
                    ranges.append((prev[0], addr, prev[1], prev[2]))
                prev = cur
            elif op == 2:  # advance_pc
                adv, off = _uleb128(data, off)
                addr += min_inst_len * ((op_index + adv) // max_ops)
                op_index = (op_index + adv) % max_ops
            elif op == 3:  # advance_line
                d, off = _sleb128(data, off)
                line += d
            elif op == 4:  # set_file
                file_idx, off = _uleb128(data, off)
            elif op == 5:  # set_column
                _, off = _uleb128(data, off)
            elif op == 6:  # negate_stmt
                _is_stmt ^= 1
            elif op == 7:  # set_basic_block
                pass
            elif op == 8:  # const_add_pc
                adv = (255 - opcode_base) // line_range
                addr += min_inst_len * ((op_index + adv) // max_ops)
                op_index = (op_index + adv) % max_ops
            elif op == 9:  # fixed_advance_pc
                adv = struct.unpack_from("<H", data, off)[0]
                off += 2
                addr += adv
                op_index = 0
            elif op in (10, 11):
                pass
            elif op == 12:
                _, off = _uleb128(data, off)
            else:
                for _ in range(std_lengths[op - 1]):
                    _, off = _uleb128(data, off)
        else:
            adjusted = op - opcode_base
            adv = adjusted // line_range
            line += line_base + (adjusted % line_range)
            addr += min_inst_len * ((op_index + adv) // max_ops)
            op_index = (op_index + adv) % max_ops
            cur = (addr, file_path(file_idx), line)
            if prev is not None and addr > prev[0]:
                ranges.append((prev[0], addr, prev[1], prev[2]))
            prev = cur
    return unit_end, ranges


def _source_line(path_str: str, line_no: int) -> str:
    if not path_str or line_no <= 0:
        return ""
    p = Path(path_str)
    if not p.is_file():
        return ""
    lines = p.read_text(encoding="utf-8", errors="replace").splitlines()
    if 1 <= line_no <= len(lines):
        return lines[line_no - 1].strip()
    return ""


def resolve_pc(elf_path: Path, pc: int) -> tuple[str, str, int, str]:
    elf = elf_path.read_bytes()
    sections = _parse_sections(elf)
    func = _find_symbol(sections, pc)
    dbg_line = sections.get(".debug_line", b"")
    dbg_str = sections.get(".debug_str", b"")
    line_str = sections.get(".debug_line_str", b"")
    best_file = ""
    best_line = 0
    off = 0
    while off + 10 < len(dbg_line):
        next_off, ranges = _parse_debug_line_unit(dbg_line, off, dbg_str, line_str)
        for lo, hi, fpath, lno in ranges:
            if lo <= pc < hi:
                best_file, best_line = fpath, lno
                break
        if best_file:
            break
        if next_off <= off:
            break
        off = next_off
    return func, best_file, best_line, _source_line(best_file, best_line)


def generate_report(
    app: Path,
    *,
    modules: list[Path] | tuple[Path, ...] = (),
    harts: int = 1,
    disk: Path | None = None,
    fail_write: int | None = None,
    kernel: Path = k.KERNEL,
    clock: str = "count",
    timeout: float = 60,
    out: Path | None = None,
) -> Path:
    dbg_dir = k.BUILD / "debug"
    dbg_dir.mkdir(parents=True, exist_ok=True)
    cfg = k.env()
    if k.ZIG.exists():
        cfg.setdefault("LK_ZIG", str(k.ZIG))
    cfg.setdefault("LK_LLD", str(k.LINK / "rust-lld.exe"))

    def build_dbg(src: Path, name: str) -> Path:
        if src.suffix not in (".c", ".rs"):
            return src
        return compile_client(src, dbg_dir / (name + ".elf"), cfg, debug=True)

    app_elf = build_dbg(app, app.stem + ("-c" if app.suffix == ".c" else ""))
    mod_elfs = [
        build_dbg(m, f"mod-{i}-{m.stem}" + ("-c" if m.suffix == ".c" else ""))
        for i, m in enumerate(modules, 1)
    ]
    trap_log = dbg_dir / "trap.log"
    output = k.boot(
        app_elf,
        modules=mod_elfs,
        harts=harts,
        kernel=kernel,
        clock=clock,
        disk=disk,
        fail_write=fail_write,
        trace=trap_log,
        timeout=timeout,
    )

    counts = Counter()
    if trap_log.exists():
        for line in trap_log.read_text(encoding="utf-8", errors="replace").splitlines():
            m = INT_RE.search(line)
            if m:
                counts[f"hart{m.group(1)}_{m.group(6)}"] += 1

    # Each independently linked ELF starts at the same virtual address.
    # Resolve marked PCs only against the image identified by the controller.
    images = [app_elf, *mod_elfs]
    labels = [app.name, *(m.name for m in modules)]
    cache = {}

    def symbol(image, pc):
        key = (image, pc)
        if key not in cache:
            cache[key] = resolve_pc(images[image], pc)
        func, file, line, src = cache[key]
        name = Path(file).name if file else "-"
        where = f"{name}:{line}" if line else name
        return func or "-", where, src.replace("|", "\\|")

    rows = []
    steps = []
    seen = set()
    for line in output.splitlines():
        if line.startswith("REPLAY "):
            _, scenario, *fields = line.split()
            v = dict(item.split("=", 1) for item in fields if "=" in item)
            image = int(v["image"])
            ip = int(v["ip"], 16)
            if image < len(images):
                _, loc, code = symbol(image, ip)
            else:
                loc, code = "-", ""
            event = {"2": "EXIT", "3": "YIELD", "4": "LOCK", "5": "WAIT", "6": "UNLOCK"}.get(
                v["event"], v["event"]
            )
            if v["conflict"] == "1":
                event = "RACE"
            steps.append(
                f"| {scenario} | {v['step']} | {v['task']} | {image} | {event} | `{ip:#x}` | `{loc}` | `{code}` |"
            )
        hint = re.search(r"\bpc_image=(\d+)\b", line)
        owner = int(hint[1]) if hint else None
        for kind, raw in PC_RE.findall(line):
            pc = int(raw, 16)
            key = (kind, pc, owner)
            if key in seen:
                continue
            seen.add(key)
            found = False
            for image, label in enumerate(labels):
                if owner is not None and image != owner:
                    continue
                func, loc, code = symbol(image, pc)
                if owner is None and func == "-" and loc == "-":
                    continue
                origin = f"{image} · {label}"
                if owner is None and len(images) > 1:
                    origin += " (候选)"
                rows.append(f"| `{kind}` | `{pc:#x}` | {origin} | `{func}` | `{loc}` | `{code}` |")
                found = True
            if not found:
                rows.append(f"| `{kind}` | `{pc:#x}` | - | - | - | - |")

    report_path = out or (dbg_dir / "report.md")
    report_path.parent.mkdir(parents=True, exist_ok=True)
    md = [
        f"# 龙核反例报告 · `{app.name}`",
        "",
        f"本次使用 {harts} 个虚拟核，时钟模式为 `{clock}`。镜像按加载顺序编号。",
        "",
        *(f"- 镜像 {i} 为 `{label}`" for i, label in enumerate([app, *modules])),
        *([f"- 虚拟磁盘使用 `{disk}`"] if disk else []),
        *([f"- 临时磁盘在扇区 {fail_write} 首次写入时返回错误"] if fail_write is not None else []),
        "",
        *(
            [
                "## 缩减后的调度重放",
                "",
                "每行对应一次派发。竞态行显示冲突指令，其他行显示派发结束时的陷入指令。",
                "",
                "| 场景 | 步骤 | 任务 | 镜像 | 事件 | PC | 源码位置 | 指令对应的源码 |",
                "|---|---:|---:|---:|---|---|---|---|",
                *steps,
                "",
            ]
            if steps
            else []
        ),
        "## 指令地址与源码",
        "",
        "| 字段 | PC | 镜像 | 函数 | 位置 | 源码 |",
        "|---|---|---|---|---|---|",
        *(rows or ["| - | - | - | - | - | (no PC fields matched) |"]),
        "",
        "## QEMU 陷入统计",
        "",
        "| Counter | Count |",
        "|---|---:|",
        *(f"| `{key}` | {val} |" for key, val in sorted(counts.items())),
        "",
        "## 原始串口输出",
        "",
        "```text",
        output.rstrip(),
        "```",
        "",
    ]
    report_path.write_text("\n".join(md), encoding="utf-8")
    return report_path
