"""Память модулей, sdk/heap.c, на ПК: куски не накладываются, выровнены, а всё освобождённое возвращается ядру."""
import ctypes as ct
import random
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
        self.heap.heap_resize.restype, self.heap.heap_resize.argtypes = ct.c_void_p, [ct.c_void_p, ct.c_size_t]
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
        for size in (1, 16, 17, 100, 500, 1000, 1500, 2032, 2048):
            for order in (lambda t: t, lambda t: t[::-1], lambda t: t[::2] + t[1::2]):
                taken = self.fill(size)
                self.assertGreater(len(taken) * max(size, 16), 1 << 20)
                # Заголовков у кусков нет: страницы заняты самими данными. Хуже всего с 2048 — два таких куска рядом с записью о блоке не помещаются.
                self.assertGreater(len(taken) * max(size, 16), self.held.value * {17: 0.5, 1500: 0.7, 2048: 0.49}.get(size, 0.85), size)
                self.give(order(taken))
                self.assertLessEqual(self.held.value, KEPT, size)

    def test_many_big(self) -> None:
        """Тысячи крупных кусков вперемешку: список, где записаны их размеры, растёт и снова уменьшается, и ни один не теряется."""
        order = random.Random(5)
        for _ in range(3):
            taken = [(self.heap.heap_take(size), size) for size in (order.randrange(2100, 30000) for _ in range(1500))]
            order.shuffle(taken)
            for index, (memory, size) in enumerate(taken):
                self.assertTrue(memory and not memory % 4096)
                if index % 3 == 0:
                    less = order.randrange(2049, size + 1)
                    self.assertEqual(self.heap.heap_resize(memory, less), memory)
                self.heap.heap_give(memory)
            self.assertEqual(self.held.value, self.heap.heap_empty())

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

    def test_smaller(self) -> None:
        """Крупный кусок уменьшили — он остался на месте, а лишние страницы сразу у ядра."""
        self.limit.value = 4 << 20
        before, big = self.held.value, self.heap.heap_take(1_843_200)
        ct.memset(big, 0x5A, 1_843_200)
        self.assertEqual(self.heap.heap_resize(big, 1_382_400), big)
        self.assertLessEqual(self.held.value - before, 1_382_400 + 2 * 4096)
        self.assertEqual(self.heap.heap_resize(big, 5000), big)
        self.assertEqual(self.held.value - before, 8192)
        self.assertEqual(ct.string_at(big, 5000), b"\x5A" * 5000)
        self.heap.heap_give(big)
        self.assertEqual(self.held.value, before)

    def test_smaller_without_memory(self) -> None:
        """Памяти больше нет, а крупный кусок просят сделать мелким: это не отказ, остаётся прежний кусок."""
        self.limit.value = 1 << 20
        big, small = self.heap.heap_take(8000), []
        ct.memset(big, 0x5A, 8000)
        self.limit.value = self.held.value
        while one := self.heap.heap_take(100):
            small.append(one)
        self.assertEqual(self.heap.heap_resize(big, 100), big)
        self.assertEqual(ct.string_at(big, 100), b"\x5A" * 100)
        self.assertFalse(self.heap.heap_resize(big, 80_000))                            # а больше — отказ, и кусок цел
        self.assertEqual(ct.string_at(big, 100), b"\x5A" * 100)
        for one in [big, *small]:
            self.heap.heap_give(one)

    def test_refusals(self) -> None:
        for size in (2 ** 64 - 1, 2 ** 64 - 4096, 2 ** 63):
            self.assertIsNone(self.heap.heap_take(size))
        self.limit.value = 0
        self.assertIsNone(self.heap.heap_take(1))
        self.assertIsNone(self.heap.heap_take(5000))
        self.heap.heap_give(None)


if __name__ == "__main__":
    unittest.main()
