"""«Видео» через SHELL_OPEN. Картинку принимает модель Tang, звук записывает модель audio."""
import time
import unittest

from test_shell import Desk, app
from disks import RealDisks
from fakes import Audio
import host
import movies


CARD_VIDEO = "/tang/SYSTEM31/APPS/Video.app"


def player_card():
    video = app(theme="media", name="video", papers="title Видео\ntitle.en Video\ngenre video-player")
    return {"SYSTEM31": {"APPS": {"Video.app": video}}}


class VideoAudio(Audio):
    def __init__(self):
        self.before_start, self.drained = [], []
        super().__init__()

    def answer(self, request, data):
        with self.lock:
            stream = self.streams.get(request.arg[0])
            if stream and request.code == host.ABI["AUDIO_PAUSE"] and request.arg[1] == 0:
                self.before_start.append(len(stream["sound"]) // stream["frame"])
            if stream and request.code == host.ABI["AUDIO_DRAIN"]:
                self.drained.append(len(stream["sound"]) // stream["frame"])
                return 0, (), b""
            return super().answer(request, data)


class VideoPlayerTest(unittest.TestCase):
    def setUp(self):
        host.forget()

    def desktop(self, tree, formats=("v31",), more=(), **disks):
        self.audio = VideoAudio()
        self.d = Desk(disks={"evo": tree, **disks}, real=RealDisks, pictures=formats,
                      extra=("library",), more=(self.audio, *more))
        self.addCleanup(self.d.stop)
        self.d.see("Карта Evo")
        self.app = host.Client("program", host.PROGRAM, "programs files")
        self.addCleanup(self.app.stop)
        self.shell = self.app.open("shell")
        return self.d

    def start(self, tree, formats=("jpeg", "mjpeg", "tgv", "v31"), more=()):
        self.desktop(tree, formats, more, tang=player_card())
        self.player = host.Module("video", folder=host.CARD_APPS / "video", place=(CARD_VIDEO, "", "/tang/SYSTEM31/APPS/Video.app/data"))
        self.addCleanup(self.stop)
        self.d.see("Нажмите Enter")
        return self.d

    def stop(self):
        self.assertEqual(self.player.faults(), 0, host.journal())
        self.player.stop()

    def show(self, path):
        self.app.call(self.shell, host.ABI["SHELL_OPEN"], data=f"/evo/{path}".encode())

    def playing(self, *shown, hidden=()):
        # У всех тестовых роликов длительность меньше минуты. Пока ролик идёт,
        # виден таймер с длительностью, но нет подписи состояния.
        self.d.see(" / 0:", *shown, hidden=("Пауза", "Продолжить", "Сначала", *hidden))

    def wait(self, ready, limit=8):
        end = time.monotonic() + limit
        while not ready():
            self.assertLess(time.monotonic(), end, (self.d.tang.lines(), host.journal()))
            time.sleep(0.01)

    def test_open_from_card(self):
        # Оболочка сама выберет плеер по формату ролика и передаст путь целиком.
        d = self.desktop(player_card() | {"A sample.v31": movies.stream(audio=False)})
        d.programs.asks = "files"
        self.show("A sample.v31")
        d.see("читать файлы", "Запустить")
        self.assertEqual(d.programs.started, [])
        d.click("Запустить")
        self.wait(lambda: d.programs.started == ["/evo/SYSTEM31/APPS/Video.app\0/evo/A sample.v31"])
        self.assertEqual(len(d.programs.allowed), 1)

    def test_player_on_tang_movie_on_evo(self):
        d = self.desktop({"clip.v31": movies.stream(audio=False)}, tang=player_card())
        self.show("clip.v31")
        self.wait(lambda: d.programs.started == [CARD_VIDEO + "\0/evo/clip.v31"])

    def test_player_from_start(self):
        d = self.desktop({}, tang=player_card())
        d.keyboard.press("win")
        d.click("Видео")
        self.wait(lambda: d.programs.started == [CARD_VIDEO])

    def test_root_apps_not_a_system_player(self):
        # Даже правильный плеер вне SYSTEM31 не запускается автоматически.
        d = self.desktop({"APPS": {"Другая.app": app()}, "clip.v31": movies.stream(audio=False)},
                         tang={"apps": player_card()["SYSTEM31"]["APPS"]})
        self.show("clip.v31")
        d.see("Открыть с помощью", "Другая")
        self.assertEqual(d.programs.started, [])

    def test_no_player_on_card(self):
        d = self.desktop({"APPS": {"Другая.app": app()}, "clip.v31": movies.stream(audio=False)})
        self.show("clip.v31")
        d.see("Открыть с помощью", "Другая")
        self.assertEqual(d.programs.started, [])

    def test_wrong_program_in_video_folder(self):
        # Одно только имя папки не даёт разрешения на автоматический запуск.
        d = self.desktop({"APPS": {"Другая.app": app()}, "clip.v31": movies.stream(audio=False)},
                         tang={"SYSTEM31": {"APPS": {"Video.app": app(name="other")}}})
        self.show("clip.v31")
        d.see("Открыть с помощью", "Другая")
        self.assertEqual(d.programs.started, [])

    def test_name_taken_without_running_player(self):
        # EXISTS без номера процесса нельзя принять за уже открытое окно.
        d = self.desktop({"clip.v31": movies.stream(audio=False)}, tang=player_card())
        d.programs.status = host.ABI["OS_E_EXISTS"]
        self.show("clip.v31")
        d.see("именем, которое занято самой", "Video.app")
        self.assertEqual(d.programs.started, [])

    def test_player_still_starting(self):
        # Процесс создан, но ещё не успел сообщить оболочке, что принимает файлы.
        d = self.desktop({"clip.v31": movies.stream(audio=False)}, tang=player_card())
        player = host.Client("video").placed(CARD_VIDEO)
        self.addCleanup(player.stop)
        d.programs.status = host.ABI["OS_E_EXISTS"]
        d.programs.why = (host.host().host_program_id(player.pointer), b"")
        attempts = []

        def watch(request, data):
            if request.code == host.ABI["PROGRAMS_START"]:
                attempts.append(data)
            return d.programs.answer(request, data)

        d.programs.handle = watch
        self.show("clip.v31")
        self.wait(lambda: attempts)
        shell, port = player.open("shell"), player.port()
        player.call(shell, host.ABI["SHELL_FILES"], give=port)
        event = player.receive(port, timeout=3000)
        self.assertIsNotNone(event)
        self.assertEqual(event[0].code, host.ABI["SHELL_EV_FILE"])
        self.assertEqual(player.call(shell, host.ABI["SHELL_TAKE"], room=256)[1], b"/evo/clip.v31")
        self.assertEqual(attempts, [(CARD_VIDEO + "\0/evo/clip.v31").encode()])

    def test_mjpeg_uses_s31(self):
        clip = movies.avi(2)
        requests = []
        # Модель драйвера. Буфер DMA имеет 368 строк, клиенту положены только 360.
        def decode(request, data):
            requests.append((request.code, data[:2], request.out_size))
            return 0, (640, 360), b"\x1f\0" * (640 * 360)
        driver = host.Service("jpegdma", "jpeg.hw", decode)
        d = self.start({"clip.avi": clip}, formats=("mjpeg",), more=(driver,))
        self.show("clip.avi")
        self.playing("clip.avi", "0:02")
        d.see("Сначала", "Текущая папка", timeout=15)
        self.assertGreaterEqual(len(requests), 2)
        self.assertEqual(requests[0], (host.ABI["JPEG_HW_DECODE"], b"\xff\xd8", 640 * 480 * 2))
        self.assertEqual(set(requests[1:]), {(host.ABI["JPEG_HW_DECODE"], b"\xff\xd8", 640 * 360 * 2)})
        self.assertNotIn("jpeg", d.runner.started)
        self.assertTrue(any(src == (640, 360) and dst == (800, 450) for _, src, _, dst in d.tang.movies), d.tang.failure)
        self.assertIsNone(d.tang.video)

    def test_mjpeg_full_tiles(self):
        clip = movies.avi(2)
        modes = []

        def decode(request, data):
            modes.append(request.arg[0])
            if len(modes) == 1:  # Однократный срыв DMA. Повторяем именно этот кадр.
                return host.ABI["OS_E_BAD_VALUE"], (), b""
            return 0, (640, 360, 0, 3), b"\x1f\0\0\0" * (40 * 45)

        driver = host.Service("jpegdma", "jpeg.hw", decode)
        d = self.start({"clip.avi": clip}, formats=("mjpeg",), more=(driver,))
        self.show("clip.avi")
        self.playing("clip.avi", "0:02")
        d.see("Сначала", "Текущая папка", timeout=15)
        self.assertGreaterEqual(modes.count(3), 3)
        self.assertEqual(set(modes), {3})  # под списком выводим тот же кадр без повторного JPEG
        self.assertNotIn("jpeg", d.runner.started)
        self.assertTrue(any(src == (640, 360) and dst == (800, 450) for _, src, _, dst in d.tang.movies), d.tang.failure)

    def test_mjpeg_bounded_read_ahead(self):
        # Файл больше доступной кучи. Даже если не повторяется ни одна
        # строка, весь ответ декодера и новые кадры после перемотки влезают.
        clip = movies.avi(18)
        limit = 4 * 1024 * 1024
        self.assertGreater(len(clip), limit)
        tiles = (b"\x00\x00\x02\x00" + b"\x1f\0" * 128) * (40 * 45)
        sizes = []

        def decode(request, data):
            sizes.append(request.out_size)
            return 0, (640, 360, 0, 3), tiles

        driver = host.Service("jpegdma", "jpeg.hw", decode)
        d = self.start({"clip.avi": clip}, formats=("mjpeg",), more=(driver,))
        self.player.room(limit)
        self.show("clip.avi")
        self.playing("clip.avi", "0:18")
        self.wait(lambda: len(sizes) >= 12)
        d.keyboard.press(" ")
        d.see("Пауза")
        d.keyboard.press("home")
        d.see("0:00 / 0:18")
        d.hand.click(704, 589)
        d.see("0:10 / 0:18", "Пауза")
        before = len(sizes)
        d.keyboard.press(" ")
        self.wait(lambda: len(sizes) >= before + 12)
        self.assertEqual(min(sizes), len(tiles))
        self.assertNotIn("jpeg", d.runner.started)
        self.assertFalse(d.tang.error or d.tang.overflow, d.tang.failure)

    def test_mjpeg_bad_dma_size_uses_software(self):
        clip = movies.avi(1, "160x120")
        requests = []
        def decode(request, data):
            requests.append(request.code)
            return 0, (160, 120), b"\0" * 4
        driver = host.Service("jpegdma", "jpeg.hw", decode)
        d = self.start({"clip.avi": clip}, more=(driver,))
        self.show("clip.avi")
        d.see("Сначала", "Текущая папка", timeout=15)
        self.assertTrue(requests)
        self.assertIn("jpeg", d.runner.started)

    def test_prebuffer_and_end_of_sound(self):
        d = self.start({"clip.avi": movies.avi(2, "160x120")})
        self.show("clip.avi")
        self.wait(lambda: self.audio.before_start)
        self.assertGreaterEqual(self.audio.before_start[0], 44100)
        d.see("Список воспроизведения", "Сначала")
        self.wait(lambda: self.audio.drained)
        self.assertEqual(self.audio.drained, [2 * 44100])
        self.assertEqual(len(self.audio.heard()[-1][1]), 2 * 44100 * 8)

    def test_speaker_outputs(self):
        d = self.start({"clip.v31": movies.stream(still=True, wide=True)}, formats=("v31",))
        self.audio.speed = 0.02
        self.show("clip.v31")
        self.playing("clip.v31", "0:02")
        self.wait(lambda: self.audio.before_start)
        d.hand.click(770, 589)
        d.see("Выход звука", "Без звука", "ЦАП VDAC4")
        self.assertLess(d.at("Без звука")[1], d.at("ЦАП VDAC4")[1])
        self.audio.plug(2, "HEADPHONES", "Волна BT-07")
        d.see("Волна BT-07 · Bluetooth")
        d.click("Без звука")
        self.wait(lambda: self.audio.level == 0)
        self.playing("clip.v31", hidden=["Выход звука"])
        d.keyboard.press("o")
        d.see("Выход звука", "Без звука", "ЦАП VDAC4")
        d.click("Волна BT-07")
        self.wait(lambda: self.audio.direct == 2 and self.audio.level == 100)
        self.wait(lambda: d.settings.text("video.output") == "Волна BT-07")
        self.audio.plug(2)
        self.wait(lambda: self.audio.direct == 0)
        self.audio.plug(5, "HEADPHONES", "Волна BT-07")
        self.wait(lambda: self.audio.direct == 5)
        d.keyboard.press("f11")
        d.see("Esc")
        d.hand.click(770, 686)
        d.see("Выход звука", "Без звука", "Волна BT-07")
        d.click("ЦАП VDAC4")
        self.wait(lambda: self.audio.direct == 1)
        d.keyboard.press("m")
        self.wait(lambda: self.audio.level == 0)
        d.keyboard.press("m")
        self.wait(lambda: self.audio.level == 100)
        self.assertEqual(len(self.audio.opened), 1)

    def test_seek_buttons(self):
        d = self.start({"clip.avi": movies.avi(12, "160x120")})
        self.audio.speed = 0.1
        self.show("clip.avi")
        self.playing("clip.avi", "0:12", hidden=["-10", "+10"])
        d.keyboard.press(" ")
        d.see("Пауза")
        d.keyboard.press("home")
        d.see("0:00 / 0:12")
        # Центры кнопок справа и слева от Play. В обоих режимах остаёмся на паузе.
        for y in (589, 686):
            if y == 686:
                d.keyboard.press("f11")
                d.see("Esc", "Пауза")
            d.hand.click(704, y)
            d.see("0:10 / 0:12", "Пауза")
            d.hand.click(576, y)
            d.see("0:00 / 0:12", "Пауза")

    def test_window_full_pause_and_seek(self):
        d = self.start({"clip.avi": movies.avi(4), "color.tgv": movies.tgv(64, lines=64)})
        self.show("clip.avi")
        self.playing("clip.avi", "0:04", "F11")
        self.wait(lambda: self.audio.heard() and len(self.audio.heard()[-1][1]) > 20000)
        self.assertIn("jpeg", d.runner.started)
        self.assertEqual(self.audio.opened[0][:2], (44100, host.ABI["AUDIO_F32"]))
        d.keyboard.press(" ")
        d.see("Пауза")
        self.wait(lambda: self.audio.streams[1]["paused"])
        heard = self.audio.heard()
        d.keyboard.press("f11")
        d.see("Esc", "Пауза", hidden=["F11"])
        d.hand.click(800, 640)
        d.see("0:02 / 0:04")
        d.keyboard.press("esc")
        d.see("F11", "Пауза")
        self.assertEqual(self.audio.heard(), heard)
        d.keyboard.press("right")
        d.see("0:03 / 0:04")
        d.keyboard.press("left")
        d.see("0:00 / 0:04")
        d.keyboard.press("down")
        self.wait(lambda: self.audio.level == 95)
        d.keyboard.press("m")
        self.wait(lambda: self.audio.level == 0)
        d.keyboard.press("m")
        d.keyboard.press(" ")
        self.playing("clip.avi", "F11")
        self.show("color.tgv")
        self.playing("color.tgv", "0:05")
        self.wait(lambda: self.audio.opened[-1][0] == 32000)
        d.hand.click(550, 310)
        d.hand.click(550, 310)
        d.see("Esc", hidden=["F11"])
        # У модели Tang редкая сетка цветов, у полноэкранного окна она совпадает с сеткой монитора.
        self.wait(lambda: (d.tang.color(640, 300) or (0, 0, 0))[2] == 255)
        d.keyboard.press("esc")
        d.see("F11")

    def test_index_error_then_silent_replay(self):
        data = movies.avi(size="160x120", audio=False)
        index = data.rindex(b"idx1")
        d = self.start({"broken.avi": data[:index] + b"JUNK" + data[index + 4:], "short.tgv": movies.tgv(9, audio=False)})
        self.show("broken.avi")
        d.see("нет индекса")
        self.show("short.tgv")
        d.see("short.tgv", "Нет звука", "Сначала", "Текущая папка", "Библиотека видео", "broken.avi")
        d.keyboard.press("esc")
        d.see("Сначала", hidden=["Библиотека видео"])
        self.assertFalse(self.audio.opened)
        d.keyboard.press(" ")
        self.playing("short.tgv", "Нет звука")
        d.see("Сначала", "Текущая папка")

    def test_enter_opens_paused_playlist(self):
        d = self.start({"First.v31": movies.stream(), "Second.tgv": movies.tgv(80, audio=False)})
        self.audio.speed = 0.1
        self.show("First.v31")
        self.playing("First.v31")
        for key in ("INPUT_KEY_ENTER", "INPUT_KEY_PAD_ENTER"):
            for down in (host.ABI["INPUT_PRESSED"], 0):
                d.keyboard.tell(host.ABI["INPUT_EV_KEY"], 1, host.ABI[key] | down, 0, 0)
            d.see("Пауза", "Текущая папка", "Библиотека видео", "Second.tgv", "1 / 2")
            self.wait(lambda: any(s.get("paused") for s in self.audio.streams.values()))
            d.keyboard.press("esc")
            self.playing("First.v31", hidden=["Текущая папка"])
            if key == "INPUT_KEY_ENTER":
                d.keyboard.press("f11")
                d.see("Esc")

    def test_single_player(self):
        d = self.start({"First.tgv": movies.tgv(80, audio=False), "Second.v31": movies.stream()})
        self.audio.speed = 0.1
        self.show("First.tgv")
        self.playing("First.tgv")
        # Повторный запуск приложения без параметров оставляет ролик на месте.
        self.app.call(self.shell, host.ABI["SHELL_OPEN"], data=CARD_VIDEO.encode())
        self.show("Second.v31")
        self.app.call(self.shell, host.ABI["SHELL_OPEN"], data=CARD_VIDEO.encode())
        self.playing("Second.v31", hidden=["First.tgv"])
        self.assertEqual(d.programs.started, [])

    def test_next_movie_and_library(self):
        tree = {"Films": {"A.avi": movies.avi(1, "160x120"), "B.tgv": movies.tgv(18, audio=False),
                          "Other.avi": b"RIFF1234AVI " + bytes(500), "note.txt": b"abc"},
                "Clips": {"C.v31": movies.stream(), "ignored.mp4": b"abc"}}
        d = self.start(tree)
        self.show("Films/A.avi")
        d.see("Сначала", "Список воспроизведения", "B.tgv", "1 / 2", hidden=["Other.avi", "note.txt", "C.v31"])
        d.keyboard.press("down")
        d.see("2 / 2")
        d.keyboard.press("\r")
        self.playing("B.tgv", "Нет звука", hidden=["Текущая папка"])
        d.keyboard.press("f11")
        d.see("Esc", "Текущая папка", "2 / 2")
        d.keyboard.press("\t")
        d.see("C.v31", "/evo/Clips", "2 / 3", hidden=["ignored.mp4"])
        d.keyboard.press("end")
        d.see("3 / 3")
        # У стенда полноэкранный рисунок на медленном ПК может занять дольше короткого ролика.
        self.audio.speed = 0.1
        d.keyboard.press("\r")
        self.playing("C.v31", "Esc", hidden=["Текущая папка"])
        self.wait(lambda: self.audio.opened[-1][0] == 48000)
        d.keyboard.press("\r")
        d.see("Пауза", "Текущая папка", "1 / 1", hidden=["A.avi"])
        d.keyboard.press("esc")
        self.playing("C.v31", "Esc", hidden=["Список воспроизведения"])

    def check_scale(self, name, clip, src, window, full, more=()):
        extension = name.split(".")[-1]
        d = self.start({name: clip}, formats=("mjpeg" if extension == "avi" else extension,), more=more)
        self.audio.speed = 0.15
        self.show(name)
        self.playing(name)
        self.wait(lambda: any(s == src and dst == window for _, s, _, dst in d.tang.movies))
        d.keyboard.press("f11")
        d.see("Esc")
        # Панель внизу должна быть видна и при ускоренном выводе.
        self.wait(lambda: any(s[0] == src[0] and dst[0] == 1280 and at[1] + dst[1] == 616 for _, s, at, dst in d.tang.movies))
        self.wait(lambda: any(s == src and dst == full for _, s, _, dst in d.tang.movies))
        # Настоящий плеер и служба files должны передать запрос FAST диску.
        disk, _ = d.disks.disks["evo"]
        self.assertGreater(host.host().host_disk_fast_blocks(disk.pointer), 0, name)
        self.assertNotIn("jpeg", d.runner.started)
        self.assertFalse(d.tang.error or d.tang.overflow, d.tang.failure)

    def test_avi_scale(self):
        def decode(request, data):
            return 0, (640, 360), b"\x1f\0" * (640 * 360)
        clip = movies.avi()
        driver = host.Service("jpegdma", "jpeg.hw", decode)
        self.check_scale("native.avi", clip, (640, 360), (800, 450), (1280, 720), more=(driver,))

    def test_tgv_scale(self):
        self.check_scale("native.tgv", movies.tgv(), (256, 126), (800, 393), (1280, 630))

    def test_v31_scale(self):
        self.check_scale("native.v31", movies.stream(wide=True), (428, 240), (800, 450), (1280, 720))

    def test_v31_without_picture_modules(self):
        d = self.start({"only.v31": movies.stream(still=True, wide=True)}, formats=("v31",))
        self.show("only.v31")
        self.playing("only.v31", "0:02")
        d.keyboard.press("f11")
        d.see("Esc")
        self.wait(lambda: (d.tang.color(640, 300) or (0, 0, 0))[2] > 110)
        d.see("Сначала", "Текущая папка", "1 / 1")
        # Локальный V31 декодируется в процессе Video. Изображение и
        # конец ролика проверены выше, отдельный процесс ему не нужен.
        self.assertNotIn("v31", d.runner.started)
        self.assertNotIn("jpeg", d.runner.started)
