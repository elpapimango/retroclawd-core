#!/usr/bin/env python3
"""Where a samply profile spent its CPU time, by crate and by function. Windows (it reads the PDBs with dbghelp.dll).

    python tools/profile_summary.py PROFILE.json.gz [--top 25]

"Self time": the function the CPU was in, inlined functions told apart; standard library code counts for the function it is
inlined into. The programs must still be the files that were recorded (their symbols are read now: `samply record` writes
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

STD = ("core::", "alloc::", "std::", "compiler_builtins::")


def self_time(profile):
    """{(lib index, address in it): CPU microseconds spent with that as the innermost frame}."""
    total = collections.Counter()
    for t in profile["threads"]:
        samples, stacks, frames = t["samples"], t["stackTable"], t["frameTable"]
        used = samples.get("threadCPUDelta") or samples.get("weight") or [1] * samples["length"]
        for stack, cpu in zip(samples["stack"], used):
            if not cpu:
                continue
            key = (None, None)
            if stack is not None:
                frame = stacks["frame"][stack]
                resource = t["funcTable"]["resource"][frames["func"][frame]]
                if resource >= 0:
                    key = (t["resourceTable"]["lib"][resource], frames["address"][frame])
            total[key] += cpu
    return dict(total)


def owner(names):
    """(crate, function) of one sample, from the functions at its address, innermost first."""
    for name in names:
        if not name.startswith(STD):
            crate = name.removeprefix("enum2$<").split("::")[0].split("<")[0]
            return crate or name, name
    return "std", names[0]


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
    times = self_time(profile)
    total = sum(times.values())
    if not total:
        sys.exit(f"{a.profile}: no CPU time recorded")

    symbols = {}
    crates, functions = collections.Counter(), collections.Counter()
    for (lib, rva), cpu in times.items():
        library = profile["libs"][lib] if lib is not None else None
        name = library["name"] if library else "(unknown)"
        key = outside(name)
        # programs of our own: the ones whose symbols are beside them
        if library and name.lower().endswith(".exe"):
            if lib not in symbols:
                path = library["path"]
                if not os.path.exists(path) or code_id(path).lower() != library["codeId"].lower():
                    sys.exit(f"{path} is not the program that was recorded (rebuilt since?): record again")
                symbols[lib] = Symbols(path, lib)
            found = symbols[lib].names(rva)
            if found:
                key = owner(found)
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
