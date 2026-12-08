#!/usr/bin/env python3
"""Where a samply profile spent its CPU time, by crate and by function. Windows (it reads the PDBs with dbghelp.dll).

    python tools/profile_summary.py PROFILE.json.gz [--top 25]

The function list is self time: where the CPU was, inlined functions told apart. Standard library code (hash maps, locks,
`memcpy`, 128-bit division) counts for the crate that called it, and is shown as `function <- caller`. The programs must still be the files that were recorded (their symbols are read now: `samply record` writes
only placeholder names, the profile naming the PDB without its folder).
"""
import argparse
import collections
import ctypes as C
import gzip
import json
import os
import struct
import sys

STD = ("core::", "alloc::", "std::", "compiler_builtins::", "hashbrown::")
RUNTIME = ("vcruntime", "ucrtbase")  # Windows' C library: memcpy and friends
DEPTH = 24


def stack_time(profile):
    """{call stack as ((lib index, address in it), ...) innermost first: CPU microseconds spent there}."""
    total = collections.Counter()
    for t in profile["threads"]:
        samples, stacks, frames = t["samples"], t["stackTable"], t["frameTable"]
        used = samples.get("threadCPUDelta") or samples.get("weight") or [1] * samples["length"]
        for stack, cpu in zip(samples["stack"], used):
            if not cpu:
                continue
            chain = []
            while stack is not None and len(chain) < DEPTH:
                frame = stacks["frame"][stack]
                resource = t["funcTable"]["resource"][frames["func"][frame]]
                if resource >= 0:
                    chain.append((t["resourceTable"]["lib"][resource], frames["address"][frame]))
                stack = stacks["prefix"][stack]
            total[tuple(chain)] += cpu
    return dict(total)


def crate_of(name):
    """The crate a function belongs to, or None for the standard library."""
    path = name.removeprefix("enum2$<")
    if path.startswith(STD):
        return None
    return path.split("::")[0].split("<")[0] or path


def owner(names):
    """(crate, function) from functions listed innermost first: the first that is not the standard library's."""
    for name in names:
        crate = crate_of(name)
        if crate:
            return crate, name
    return "std", names[0]


def attribute(frames):
    """(crate, label) of one call stack: `frames` is a list per address, innermost first, of the functions there."""
    crate, function = owner([n for names in frames for n in names])
    if any(crate_of(n) for n in frames[0]) or crate == "std":
        return crate, owner(frames[0])[1]
    return crate, f"{frames[0][0]} <- {function}"


def outside(library):
    """(crate, function) of time spent outside our program: one line in the table, the library kept in the function list."""
    return "Windows", library


def code_id(path):
    """The identity samply gives an executable: its link time and size in memory."""
    with open(path, "rb") as f:
        head = f.read(4096)
    pe = struct.unpack_from("<I", head, 0x3C)[0]
    stamp = struct.unpack_from("<I", head, pe + 8)[0]
    size = struct.unpack_from("<I", head, pe + 24 + 56)[0]
    return f"{stamp:08X}{size:x}"


class Symbols:
    """Function names for addresses in one executable, from its PDB."""

    BASE = 0x10000000

    class _Info(C.Structure):
        _fields_ = [("size", C.c_ulong), ("type", C.c_ulong), ("reserved", C.c_uint64 * 2), ("index", C.c_ulong),
                    ("length", C.c_ulong), ("base", C.c_uint64), ("flags", C.c_ulong), ("value", C.c_uint64),
                    ("address", C.c_uint64), ("register", C.c_ulong), ("scope", C.c_ulong), ("tag", C.c_ulong),
                    ("name_length", C.c_ulong), ("max_name_length", C.c_ulong), ("name", C.c_wchar * 1)]

    def __init__(self, exe, number):
        from ctypes import wintypes as W
        d = self.d = C.WinDLL("dbghelp", use_last_error=True)
        u64, handle = C.c_uint64, W.HANDLE
        d.SymInitializeW.argtypes = [handle, W.LPCWSTR, W.BOOL]
        d.SymLoadModuleExW.argtypes = [handle, handle, W.LPCWSTR, W.LPCWSTR, u64, W.DWORD, C.c_void_p, W.DWORD]
        d.SymLoadModuleExW.restype = u64
        d.SymAddrIncludeInlineTrace.argtypes = [handle, u64]
        d.SymQueryInlineTrace.argtypes = [handle, u64, W.DWORD, u64, u64, C.POINTER(W.DWORD), C.POINTER(W.DWORD)]
        d.SymFromInlineContextW.argtypes = [handle, u64, W.ULONG, C.POINTER(u64), C.c_void_p]
        d.SymFromAddrW.argtypes = [handle, u64, C.POINTER(u64), C.c_void_p]
        self.handle = handle(0x1000 + number)
        d.SymSetOptions(0x2 | 0x10)  # undecorated names, line information
        if not d.SymInitializeW(self.handle, os.path.dirname(exe), False):
            raise OSError(C.get_last_error(), "dbghelp did not start")
        if not d.SymLoadModuleExW(self.handle, None, exe, None, self.BASE, 0, None, 0):
            raise OSError(C.get_last_error(), f"no symbols for {exe}")

    def _name(self, call, *args):
        buffer = C.create_string_buffer(C.sizeof(self._Info) + 8192)
        info = self._Info.from_buffer(buffer)
        info.size, info.max_name_length = C.sizeof(self._Info), 4000
        if not call(self.handle, *args, C.byref(C.c_uint64()), buffer):
            return None
        return C.wstring_at(C.addressof(buffer) + self._Info.name.offset)

    def names(self, rva):
        """The functions at an address, innermost first."""
        from ctypes import wintypes as W
        at, found = self.BASE + rva, []
        inlined = self.d.SymAddrIncludeInlineTrace(self.handle, at)
        if inlined:
            context, index = W.DWORD(), W.DWORD()
            if self.d.SymQueryInlineTrace(self.handle, at, 0, at, at, C.byref(context), C.byref(index)):
                found = [self._name(self.d.SymFromInlineContextW, at, context.value + i) for i in range(inlined)]
        found.append(self._name(self.d.SymFromAddrW, at))
        return [n for n in found if n]


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("profile")
    ap.add_argument("--top", type=int, default=25)
    a = ap.parse_args()
    with gzip.open(a.profile) as f:
        profile = json.load(f)
    times = stack_time(profile)
    total = sum(times.values())
    if not total:
        sys.exit(f"{a.profile}: no CPU time recorded")

    symbols, known = {}, {}

    def names(lib, rva):
        """The functions at an address of our own program; for the C library its name; None for the rest of Windows."""
        library = profile["libs"][lib]
        name = library["name"]
        if name.lower().startswith(RUNTIME):
            return [f"std::{name}"]
        if not name.lower().endswith(".exe"):
            return None
        if lib not in symbols:
            path = library["path"]
            if not os.path.exists(path) or code_id(path).lower() != library["codeId"].lower():
                sys.exit(f"{path} is not the program that was recorded (rebuilt since?): record again")
            symbols[lib] = Symbols(path, lib)
        if (lib, rva) not in known:
            # a caller's address is where it returns to: one byte back is still in the call
            known[(lib, rva)] = symbols[lib].names(rva) or [name]
        return known[(lib, rva)]

    crates, functions = collections.Counter(), collections.Counter()
    for chain, cpu in times.items():
        leaf = names(*chain[0]) if chain else None
        if leaf is None:
            key = outside(profile["libs"][chain[0][0]]["name"] if chain else "(unknown)")
        else:
            frames = [leaf] + [found for found in (names(lib, rva - 1) for lib, rva in chain[1:]) if found]
            key = attribute(frames)
        crates[key[0]] += cpu
        functions[key] += cpu

    print(f"{a.profile}: {total / 1e6:.2f} s of CPU time\n\nby crate")
    for crate, cpu in crates.most_common():
        if cpu / total >= 0.005:
            print(f"{100 * cpu / total:6.1f} %  {crate}")
    print(f"\ntop {a.top} functions (self time)")
    for (crate, function), cpu in functions.most_common(a.top):
        print(f"{100 * cpu / total:6.1f} %  {crate:<14} {function[:110]}")


if __name__ == "__main__":
    main()
