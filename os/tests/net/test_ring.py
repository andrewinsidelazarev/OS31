"""Кольцо принятого из эфира (modules/common/ring.hpp): кадры целы и по порядку, и служба не засыпает над полным кольцом."""
import ctypes as ct
import unittest

from bench import HERE
import host


class RingTest(unittest.TestCase):
    def run_ring(self, size: int, seed: int) -> dict:
        class Result(ct.Structure):
            _fields_ = [(name, ct.c_uint32) for name in ("put", "lost", "taken", "wrong", "calls", "asleep")]
        library = ct.CDLL(str(host.compile_dll("ring", [HERE / "ring_test.cpp"], [host.MODULES / "common"], [], False)))
        result = Result()
        library.ring_test(3000, size, seed, ct.byref(result))
        answer = {name: getattr(result, name) for name, _ in Result._fields_}
        self.assertEqual((answer["wrong"], answer["asleep"], answer["taken"]), (0, 0, answer["put"]), answer)
        self.assertGreater(answer["calls"], 1000, answer)                               # засыпал много раз — было что проверять
        return answer

    def test_big_ring(self) -> None:
        self.run_ring(256 * 1024, 1)

    def test_small_ring(self) -> None:                                                  # часто через край и часто полно
        self.assertGreater(self.run_ring(8 * 1024, 2)["lost"], 0)


if __name__ == "__main__":
    unittest.main()
