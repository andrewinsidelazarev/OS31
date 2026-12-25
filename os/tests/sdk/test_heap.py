"""Память модулей, sdk/heap.c, на ПК: куски не накладываются, выровнены, а всё освобождённое возвращается ядру."""
import ctypes as ct
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "host"))
import host  # noqa: E402

KEPT = 256 * 1024                                       # столько пустых блоков модуль оставляет себе


class HeapTest(unittest.TestCase):
    def setUp(self) -> None:
        self.heap = ct.CDLL(str(host.compile_dll("heap", [HERE / "heap_test.c"], [HERE, host.OS_ROOT / "sdk"], [], False)))
        self.heap.heap_take.restype, self.heap.heap_take.argtypes = ct.c_void_p, [ct.c_size_t]
        self.heap.heap_give.restype, self.heap.heap_give.argtypes = None, [ct.c_void_p]
        self.heap.heap_empty.restype = ct.c_size_t
        self.held, self.limit, self.calls = (ct.c_int64.in_dll(self.heap, n) for n in ("pages_bytes", "pages_limit", "pages_calls"))
        self.limit.value = 64 << 20

    def fill(self, size: int) -> list:
        """Брать, пока дают."""
        taken = []
        while memory := self.heap.heap_take(size):
            taken.append(memory)
        return taken

    def give(self, taken: list) -> None:
        for memory in taken:
            self.heap.heap_give(memory)

    def test_random(self) -> None:
        """Шесть потоков, случайные размеры; второй круг — когда памяти мало и ядро часто отказывает."""
        for limit in (64 << 20, 1 << 20):
            self.limit.value = limit
            for seed in (1, 77):
                self.assertEqual(self.heap.heap_play(seed, 300000, 6), 0)
                self.assertLessEqual(self.held.value, KEPT)
                self.assertEqual(self.held.value, self.heap.heap_empty())               # учтено всё, что осталось

    def test_returns(self) -> None:
        """Набрали 4 МБ мелочи и отдали: у модуля остаётся не больше 256 КБ, в каком бы порядке ни отдавали."""
        self.limit.value = 4 << 20
        for size in (1, 16, 17, 100, 500, 1000, 1500, 2048):
            for order in (lambda t: t, lambda t: t[::-1], lambda t: t[::2] + t[1::2]):
                taken = self.fill(size)
                self.assertGreater(len(taken) * max(size, 16), 1 << 20)
                self.assertGreater(len(taken) * (max(size, 16) + 16), self.held.value * (0.45 if size in (17, 1000, 500, 100) else 0.6))
                self.give(order(taken))
                self.assertLessEqual(self.held.value, KEPT, size)

    def test_other_size(self) -> None:
        """Пустые блоки одного размера не мешают взять память под другой: когда ядро отказывает, они возвращаются."""
        self.limit.value = 300 * 1024
        self.give(self.fill(1500))
        self.assertGreater(self.held.value, 200 * 1024)
        big = self.heap.heap_take(280 * 1024)
        self.assertTrue(big)
        self.heap.heap_give(big)
        self.give(self.fill(1500))
        self.assertGreater(len(small := self.fill(16)), 8000)
        self.give(small)

    def test_steady_work_asks_nothing(self) -> None:
        """Пока данные просто идут, модуль к ядру не обращается: 90 кусков по 1500 — окно TCP — то заняты, то свободны."""
        self.give([self.heap.heap_take(1500) for _ in range(90)])
        before = self.calls.value
        for _ in range(200):
            self.give([self.heap.heap_take(1500) for _ in range(90)])
        self.assertEqual(self.calls.value, before)

    def test_refusals(self) -> None:
        for size in (2 ** 64 - 1, 2 ** 64 - 4096, 2 ** 63):
            self.assertIsNone(self.heap.heap_take(size))
        self.limit.value = 0
        self.assertIsNone(self.heap.heap_take(1))
        self.assertIsNone(self.heap.heap_take(5000))
        self.heap.heap_give(None)


if __name__ == "__main__":
    unittest.main()
