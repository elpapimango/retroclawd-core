"""Tests of the parts of profile_summary.py that need no symbol files: python tools/test_profile_summary.py"""
import unittest

import profile_summary as ps


class Owner(unittest.TestCase):
    def test_a_standard_library_function_inlined_into_a_crate_counts_for_the_crate(self):
        # innermost first
        names = ["core::ptr::write", "agnus::Agnus::tick", "amiga::Amiga::run_frame"]
        self.assertEqual(ps.owner(names), ("agnus", "agnus::Agnus::tick"))

    def test_a_generic_function_belongs_to_its_own_crate_not_its_parameter(self):
        self.assertEqual(ps.owner(["m68k::cpu::Cpu::step<amiga::bus::Bus>"])[0], "m68k")

    def test_a_method_of_an_enum_belongs_to_the_enums_crate(self):
        self.assertEqual(ps.owner(["enum2$<m68k::Size>::bytes"])[0], "m68k")

    def test_only_standard_library_stays_standard_library(self):
        self.assertEqual(ps.owner(["core::slice::copy_from_slice"])[0], "std")


class Callers(unittest.TestCase):
    def test_standard_library_code_counts_for_the_crate_that_called_it(self):
        frames = [["compiler_builtins::int::udiv::__udivti3"], ["mc68901::Mfp::advance"], ["atari_st::Bus::run"]]
        self.assertEqual(ps.attribute(frames), ("mc68901", "compiler_builtins::int::udiv::__udivti3 <- mc68901::Mfp::advance"))

    def test_a_function_of_a_crate_is_shown_alone(self):
        frames = [["core::ptr::write", "agnus::Agnus::tick"], ["amiga::Amiga::run_frame"]]
        self.assertEqual(ps.attribute(frames), ("agnus", "agnus::Agnus::tick"))

    def test_a_core_enum_method_is_standard_library(self):
        self.assertEqual(ps.owner(["enum2$<core::option::Option<u16> >::take"])[0], "std")


class Programs(unittest.TestCase):
    def test_everything_outside_our_program_is_windows(self):
        self.assertEqual(ps.outside("ntdll.dll"), ("Windows", "ntdll.dll"))
        self.assertEqual(ps.outside("RtlRbRemoveNode"), ("Windows", "RtlRbRemoveNode"))


class Samples(unittest.TestCase):
    def test_time_is_the_cpu_time_of_each_call_stack(self):
        profile = {"threads": [{
            "samples": {"length": 3, "stack": [1, 1, None], "threadCPUDelta": [700, 0, 100], "weight": [1, 4, 1]},
            "stackTable": {"frame": [0, 1], "prefix": [None, 0]},
            "frameTable": {"address": [10, 20], "func": [0, 1]},
            "funcTable": {"resource": [0, 0]},
            "resourceTable": {"lib": [2]},
        }]}
        # the second sample used no CPU (the thread was waiting), the third has no stack; frames innermost first
        self.assertEqual(ps.stack_time(profile), {((2, 20), (2, 10)): 700, (): 100})


if __name__ == "__main__":
    unittest.main()
