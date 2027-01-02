"""Служба update: приём по сети, файл, сервер, пробный запуск и возврат."""
import hashlib
import importlib.util
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "screen")]

from bench import (ABI, E, FAILED, N, OsError, Pc, RUNNING, S, Screen, U, WAITING, UpdateTest, advance, host, make_parts, make_release, system_part)   # noqa: E402
from nor import make_core                                                               # noqa: E402

# Обычный сервер выпусков (modules/update/server.cpp, default_source): папка Release зеркала на Git-сервере автора
SOURCE = "git.andrew-lazarev.com/andrewinsidelazarev/OS31/raw/branch/main/Release/"
SERVER = SOURCE.split("/")[0]


class LanTest(UpdateTest):
    """Приём с компьютера."""

    def test_busy_before_send(self) -> None:
        code = self.lan()
        self.files.guard_error = E["BUSY"]
        pc = Pc(self.port())
        try:
            self.assertIn("error the system is busy", pc.order(make_release(), code))
        finally:
            pc.close()
        self.assertEqual(self.files.guards, [ABI["FILES_BUSY_UPDATE"]])
        self.assertEqual(self.state()["phase"], U["IDLE"])
        self.assertFalse(self.slots.prepared)
        self.check_untouched()

    def test_off_until_asked(self) -> None:
        self.assertEqual(self.call("LAN", U["LAN_SHOW"], room=40), ([0, U["PORT"], 0, 0], b""))
        time.sleep(0.3)
        self.assertEqual(self.net.ports, {})

    def test_code(self) -> None:
        code = self.lan()
        self.assertRegex(code, r"^[A-HJ-NP-Z2-9]{16}$")
        self.assertEqual(self.lan("SHOW"), code)
        self.assertEqual(self.lan(), code)                                              # уже включён — код прежний
        self.assertEqual(self.settings.values["update.code"][1], ABI["SETTINGS_SECRET"])
        self.assertNotEqual(self.lan("NEW"), code)
        self.assertEqual(self.lan("OFF"), "")
        self.assertIsNone(self.settings.text("update.code"))

    def test_code_is_not_read(self) -> None:
        """Код не прочёлся: «выключено» было бы неправдой — дверь-то открыта."""
        code = self.lan()
        self.settings.unread.add("update.code")
        for what in ("SHOW", "ON", "OFF"):
            self.refused("IO", self.lan, what)
        self.settings.unread.clear()
        self.assertEqual(self.lan("SHOW"), code)
        self.assertEqual(self.lan("OFF"), "")

    def test_install_and_keep(self) -> None:
        code, release = self.lan(), make_release()
        pc = Pc(self.port())
        self.assertEqual([pc.board[k] for k in ("vdac4-os", "name", "version", "trial")], ["1", "vdac4", "0.2.0", "0"])
        self.assertNotIn("last", pc.board)
        self.assertEqual(pc.order(release, code), "send")
        self.assertEqual(self.files.reservation[1], ABI["FILES_BUSY_UPDATE"])
        pc.socket.sendall(release[:70000])
        state = self.wait(lambda s: s["phase"] == U["LOADING"] and s["done"] >= 65536)
        self.assertEqual((state["total"], state["other_state"]), (len(release), 0))
        self.refused("BUSY", self.call, "INSTALL")
        self.refused("BUSY", self.call, "BACK")
        pc.socket.sendall(release[70000:])
        self.assertEqual(pc.line(), "done")
        pc.close()
        self.wait_restart()
        self.assertEqual(self.files.reservation[1], ABI["FILES_BUSY_UPDATE"])           # защита нужна и после переключения слота
        self.check_written("0.3.0", 3)
        self.assertEqual(self.files.flushed, ["/sys", "/evo"])
        self.assertTrue(self.settings.text("update.trial").endswith(" 1 settings,wifi,update,"))

        self.reboot()
        trial = Pc(self.port())
        self.assertEqual((trial.board["version"], trial.board["trial"]), ("0.3.0", "1"))
        self.assertEqual(trial.order(release, code), "error another update is in progress")   # пока версия на пробе, другую не поставить
        trial.close()
        state = self.pass_trial()
        self.assertEqual((state["version"], state["last"], state["last_version"], state["other_version"], state["other_state"]), ("0.3.0", U["KEPT"], "0.3.0", "0.2.0", S["GOOD"]))
        self.assertEqual(self.slots.copies[1].state, S["GOOD"])
        self.assertIsNone(self.settings.text("update.trial"))
        after = Pc(self.port())
        self.assertRegex(after.board["last"], r"^kept 0\.3\.0 [0-9A-F]{8} $")
        after.close()

    def test_wrong_code_and_repeated_signature(self) -> None:
        code, release = self.lan(), make_release()
        first, second = Pc(self.port()), None
        self.assertEqual(self.wrong(first, release, "A" * 16), "error the code is wrong")
        nonce = first.board["nonce"]
        first.close()
        second = Pc(self.port())
        self.assertNotEqual(second.board["nonce"], nonce)
        self.assertEqual(self.wrong(second, release, code, nonce), "error the code is wrong")  # подпись из чужого разговора
        second.close()
        for line in (b"install\n", b"hello\n", b"install 5 " + b"0" * 64 + b"\n", b"x" * 3000):
            pc = Pc(self.port())
            pc.socket.sendall(line)
            pc.socket.shutdown(socket.SHUT_WR)
            advance(1500)
            time.sleep(0.05)
            advance(1500)
            pc.close()
        self.check_untouched()
        self.assertEqual(self.slots.log, [])

    def wrong(self, pc: Pc, data: bytes, code: str, nonce: str = "") -> str:
        pushing = threading.Timer(0.3, advance, (1500,))                                # после неверного кода служба ждёт секунду
        pushing.start()
        try:
            return pc.order(data, code, nonce)
        finally:
            pushing.join()

    def send(self, order: bytes, real: bytes | None = None) -> str:
        """Объявить один файл, а послать другой: вернёт ответ платы."""
        pc = Pc(self.port())
        self.assertEqual(pc.order(order, self.lan("SHOW")), "send")
        try:
            pc.socket.sendall(order if real is None else real)
            pc.socket.shutdown(socket.SHUT_WR)
            answer = pc.line()
        except OSError:
            answer = "обрыв"
        pc.close()
        self.wait(lambda s: s["phase"] == U["IDLE"])
        return answer

    def test_damaged(self) -> None:
        self.lan()
        release = make_release()
        for name, data, answer in (
            ("испорчены модули", release[:5000] + b"?" + release[5001:], "error the checksum does not match: the data is damaged"),
            ("испорчено ядро", release[:-1] + bytes([release[-1] ^ 1]), "error the checksum does not match: the data is damaged"),
            ("оборвалась", release[:-100], "error the file ends too early"),
            ("оборвалась на заголовке", release[:300], "error the file ends too early"),
        ):
            with self.subTest(name):
                self.assertEqual(self.send(release, data), answer)
                self.check_untouched()
                self.assertNotEqual(self.state()["other_state"], S["GOOD"])

    def test_not_for_us(self) -> None:
        self.lan()
        for name, data, answer in (
            ("заголовок испорчен", make_release(spoil="head"), "not an OS release"),
            ("не выпуск", b"MZ" + bytes(5000), "not an OS release"),
            ("другая плата", make_release(chip=b"esp32s3"), "for another board"),
            ("другая разметка", make_release(layout=2), "another flash layout"),
            ("новый вид файла", make_release(format=2), "not an OS release"),
            ("нет ядра", make_release(spoil="alone"), "not an OS release"),
            ("два ядра", make_release(spoil="twice"), "not an OS release"),
            ("не помещается", make_release(modules=200001), "not an OS release"),
            ("лишнее в конце", make_release() + b"tail", "not an OS release"),
        ):
            with self.subTest(name):
                self.assertIn(answer, self.send(data, data[:512]))
                self.check_untouched()
                self.assertEqual(self.slots.log, [])                                    # до записи дело не дошло

    def test_unknown_part_is_skipped(self) -> None:
        self.lan()
        self.assertEqual(self.send_good(make_release(extra=b"from the future" * 5000)), "done")
        self.wait_restart()
        self.check_written("0.3.0", 3)

    def send_good(self, data: bytes) -> str:
        pc = Pc(self.port())
        self.assertEqual(pc.order(data, self.lan("SHOW")), "send")
        pc.socket.sendall(data)
        answer = pc.line()
        pc.close()
        return answer

    def test_flash_failures(self) -> None:
        self.lan()
        for step in ("PREPARE", "WRITE", "READ", "SWITCH"):
            with self.subTest(step):
                self.slots.fail = step
                self.assertEqual(self.send(make_release()), "error the flash memory failed")
                self.check_untouched()
        self.slots.fail, self.slots.lie = "", True
        self.assertEqual(self.send(make_release()), "error the flash memory failed")
        self.check_untouched()
        self.slots.lie = False
        self.assertEqual(self.send_good(make_release()), "done")                        # и после всего этого обновление ставится
        self.wait_restart()

    def test_switch_off_closes_door(self) -> None:
        self.lan()
        port = self.port()
        self.lan("OFF")
        advance(3000)
        for _ in range(100):
            if not self.net.sockets:
                break
            time.sleep(0.02)
        with self.assertRaises(OSError):
            socket.create_connection(("127.0.0.1", port), 1)

    def test_search(self) -> None:
        self.lan()
        pc = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        pc.settimeout(10)
        pc.sendto(b"something else", ("127.0.0.1", self.port(socket.SOCK_DGRAM)))
        pc.sendto(b"VDAC4 OS?", ("127.0.0.1", self.port(socket.SOCK_DGRAM)))
        self.assertRegex(pc.recv(1000).decode(), r"^VDAC4 OS vdac4 0\.2\.0 [0-9A-F]{8} 021122334455\n$")
        pc.close()

    def test_real_script(self) -> None:
        """tools/send.ps1 целиком: отправил, дождался пробы и её конца; и то же — с версией, которая не справилась."""
        folder = Path(os.environ.get("OS_BENCH_DIR", r"E:\zx\cache\tmp\s31os\host")) / f"send_{os.getpid()}"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "send.ps1").write_bytes((HERE.parents[1] / "tools" / "send.ps1").read_bytes())
        code = self.lan()
        for version, seed, fate in (("0.3.0", 3, "kept"), ("0.4.0", 4, "returned")):
            (folder / "os.bin").write_bytes(make_release(version, seed))
            old = self.port()
            # Плата после перезапуска отвечает на прежнем порту: здесь порт у каждого запуска свой, поэтому между ними стоит мостик.
            with Bridge(self) as bridge:
                more = ["-Code", "-".join(code[i:i + 4] for i in range(0, 16, 4)).lower()] if fate == "kept" else []   # второй раз код взят из send.codes
                run = subprocess.Popen(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(folder / "send.ps1"), str(folder / "os.bin"), "-To", "127.0.0.1", "-Port",
                                        str(bridge.port), *more], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                self.wait_restart_of(run)
                self.reboot()
                self.assertNotEqual(self.port(), old)
                self.wait(lambda s: s["phase"] == U["TRIAL"])
                time.sleep(4)                                                           # скрипт успеет увидеть пробу
                if fate == "kept":
                    self.pass_trial()
                else:
                        self.reboot("CRASH")
                out = run.communicate(timeout=60)[0].decode("cp866")
            self.assertIn("The board restarts", out)
            self.assertIn(f"Version {version} has started and is on trial", out)
            self.assertIn("works and stays" if fate == "kept" else "did not pass the trial: it crashed. The board returned to 0.3.0", out)
            self.assertEqual(run.returncode, 0 if fate == "kept" else 2)
        self.assertNotIn(code.encode(), (folder / "send.codes").read_bytes())           # на диске код зашифрован
        for path in folder.iterdir():
            path.unlink()
        folder.rmdir()

    def wait_restart_of(self, run: subprocess.Popen) -> None:
        end = time.time() + 40
        while not self.slots.restarted.wait(0.05):
            advance(100)
            if run.poll() is not None or time.time() > end:
                self.fail(run.communicate()[0].decode("cp866"))


class Bridge:
    """Постоянный порт, за которым — плата, какой бы порт у неё сейчас ни был."""

    def __init__(self, test: UpdateTest) -> None:
        self.test, self.server = test, socket.create_server(("127.0.0.1", 0))
        self.port = self.server.getsockname()[1]

    def __enter__(self) -> "Bridge":
        threading.Thread(target=self.serve, daemon=True).start()
        return self

    def __exit__(self, *_) -> None:
        self.server.close()

    def serve(self) -> None:
        while True:
            try:
                guest = self.server.accept()[0]
            except OSError:
                return
            try:
                board = socket.create_connection(("127.0.0.1", self.test.net.ports[U["PORT"], socket.SOCK_STREAM]), 2)
            except (OSError, KeyError):
                guest.close()
                continue
            board.settimeout(None)
            for a, b in ((guest, board), (board, guest)):
                threading.Thread(target=self.carry, args=(a, b), daemon=True).start()

    @staticmethod
    def carry(a: socket.socket, b: socket.socket) -> None:
        try:
            while part := a.recv(65536):
                b.sendall(part)
            b.shutdown(socket.SHUT_WR)
        except OSError:
            for s in (a, b):
                s.close()


class ServerTest(UpdateTest):
    """Выпуск с сервера."""

    def publish(self, release: bytes, version: str = "0.3.0", folder: str = SOURCE, **changes) -> None:
        fields = {"version": version, "build": "0000ABCD", "file": f"os-{version}.bin", "size": len(release), "sha256": hashlib.sha256(release).hexdigest(), "note": "Быстрее сеть", **changes}
        self.web.pages[folder + "latest.txt"] = 200, "\r\n".join(["# последний выпуск", *(f"{k} {v}" for k, v in fields.items() if v is not None), "note Second line", "later unknown"]).encode()
        self.web.pages[folder + f"os-{version}.bin"] = 200, release

    def check(self) -> tuple:
        ret, data = self.call("CHECK", room=2000)
        return ret[0], data[:24].split(b"\0")[0].decode(), int.from_bytes(data[24:28], "little"), int.from_bytes(data[28:32], "little"), data[32:].split(b"\0")[0].decode()

    def test_only_install_needs_guard(self) -> None:
        self.publish(make_release())
        self.files.guard_error = E["BUSY"]
        self.assertEqual(self.check()[1], "0.3.0")
        self.assertEqual(self.files.guards, [])
        self.refused("BUSY", self.call, "INSTALL")
        self.assertEqual(self.files.guards, [ABI["FILES_BUSY_UPDATE"]])
        self.assertEqual(len(self.web.asked), 1)
        self.assertFalse(self.slots.prepared)

    def check_fails(self, why: int, more: int = 0, text: str = "") -> None:
        with self.assertRaises(OsError) as caught:
            self.check()
        self.assertEqual((caught.exception.status, caught.exception.ret[:2]), (E["IO"], [why, more]))
        state = self.state()
        self.assertEqual((state["phase"], state["why"]), (U["IDLE"], why))
        self.assertIn(text, state["text"])

    def test_what_build_makes(self) -> None:
        """Выпуск и описание, которые делает tools/build.py, — под тем именем, под каким их кладут на сервер."""
        tools = HERE.parents[1] / "tools"
        sys.path.insert(0, str(tools))
        spec = importlib.util.spec_from_file_location("os_build", tools / "build.py")
        build = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(build)
        sys.path.remove(str(tools))
        modules, kernel, number = make_parts("0.4.0", 9)
        with tempfile.TemporaryDirectory() as folder:
            build.release(kernel, modules, "0.4.0", number, Path(folder) / "os.bin", ["Faster network", "Second line"])
            release = (Path(folder) / "os.bin").read_bytes()
            self.web.pages[SOURCE + "latest.txt"] = 200, (Path(folder) / "latest.txt").read_bytes()
        self.web.pages[SOURCE + "os-0.4.0.bin"] = 200, release
        self.assertEqual(self.check(), (1, "0.4.0", number, len(release), "Faster network\nSecond line"))
        self.call("INSTALL")
        self.wait_restart()

    def test_check(self) -> None:
        release = make_release()
        for version, newer in (("0.3.0", 1), ("0.2.0", 0), ("0.1.9", 0), ("0.10.0", 1), ("1.0.0", 1), ("0.2.1", 1)):
            self.publish(release, version)
            self.assertEqual(self.check(), (newer, version, 0xABCD, len(release), "Быстрее сеть\nSecond line"))
        self.check_untouched()

    def test_check_failures(self) -> None:
        self.check_fails(U["E_NOTHING"], text="no release is published")
        self.web.pages[SOURCE + "latest.txt"] = 503, b"busy"
        self.check_fails(U["E_SERVER"], 503, "error 503")
        for name, change in (("нет суммы", {"sha256": None}), ("сумма коротка", {"sha256": "12ab"}), ("нет размера", {"size": "x"}), ("чужая папка", {"file": "../../evil.bin"}),
                             ("версии нет", {"version": None}), ("длинная", {"version": "1" * 30})):
            with self.subTest(name):
                self.publish(make_release(), **change) if "version" not in change else self.web.pages.update({SOURCE + "latest.txt": (200, f"{'version ' + change['version'] if change['version'] else ''}\nfile a\nsize 5\nsha256 {'0' * 64}".encode())})
                self.check_fails(U["E_ANSWER"], text="not a release description")
        self.web.pages[SOURCE + "latest.txt"] = 200, b"<html>" * 5000
        self.check_fails(U["E_ANSWER"])
        for why, text in ((ABI["TLS_E_NOT_TRUSTED"], "not trusted"), (ABI["TLS_E_NO_TIME"], "does not know the time"), (N["E_NO_DNS"], "not connected"), (N["E_NO_NAME"], "not found")):
            self.web.pages[SERVER] = why
            self.check_fails(why, text=text)
        del self.web.pages[SERVER]
        self.settings.put("update.source", "http://example.org/latest.txt")
        self.check_fails(U["E_SOURCE"], text="update.source")

    def test_install(self) -> None:
        self.publish(make_release())
        self.call("INSTALL")
        self.wait_restart()
        self.check_written("0.3.0", 3)
        self.assertEqual(self.web.asked, [(SOURCE + "latest.txt", 0), (SOURCE + "os-0.3.0.bin", 0)])
        self.assertEqual(self.web.sockets, {})

    def test_only_the_agreed_release(self) -> None:
        """Пока человек думал, на сервере сменился выпуск: на новый он не соглашался."""
        self.publish(make_release())
        self.assertEqual(self.check()[2], 0xABCD)
        self.publish(make_release("0.4.0", 5), "0.4.0", build="0000BEEF")
        self.call("INSTALL", 0xABCD)
        state = self.wait(lambda s: s["phase"] == U["IDLE"])
        self.assertEqual((state["why"], state["placed"]), (U["E_CHANGED"], 1), state["text"])
        self.check_untouched()
        self.check()
        self.assertEqual(self.state()["placed"], 0)                                     # теперь только спросили
        self.call("INSTALL", 0xBEEF)
        self.wait_restart()

    def test_other_source_redirect_chunks(self) -> None:
        self.settings.put("update.source", "https://my.server:8443/vdac/latest.txt")
        self.publish(make_release(), folder="my.server:8443/vdac/")
        self.web.pages["my.server:8443/vdac/os-0.3.0.bin"] = 302, b"", "LOCATION: /store/a.bin\r\n"
        self.web.pages["my.server:8443/store/a.bin"] = 307, b"moved", "Location: https://cdn.example/b?x=1\r\n"
        self.web.pages["cdn.example/b?x=1"] = 200, make_release()
        self.web.chunked = True
        self.call("INSTALL")
        self.wait_restart()
        self.check_written("0.3.0", 3)

    def install_fails(self, why: int) -> dict:
        self.call("INSTALL")
        for _ in range(600):
            state = self.state()
            if state["phase"] == U["IDLE"]:
                break
            advance(500)                                                                # между попытками служба ждёт
            time.sleep(0.01)
        self.assertEqual((state["phase"], state["status"], state["why"]), (U["IDLE"], E["IO"], why), state["text"])
        self.check_untouched()
        return state

    def test_redirect_loops_and_leaves_https(self) -> None:
        self.publish(make_release())
        for where in ("Location: os-0.3.0.bin\r\n", f"Location: https://{SOURCE}os-0.3.0.bin\r\n", "Location: http://cdn.example/b\r\n", ""):
            self.web.pages[SOURCE + "os-0.3.0.bin"] = 302, b"", where
            self.install_fails(U["E_ANSWER"])

    def test_resume(self) -> None:
        for ranges in (True, False):                                                    # сервер умеет отдавать с середины и не умеет
            with self.subTest(ranges=ranges):
                release = make_release()
                self.publish(release)
                self.web.ranges, self.web.cut_after, self.web.asked = ranges, [100000, 20000 if ranges else 120000, 0], []
                self.call("INSTALL")
                self.wait_restart()
                self.check_written("0.3.0", 3)
                self.assertEqual([at for _, at in self.web.asked], [0, 0, 100000, 120000, 120000])
                self.stop()
                self.slots.stop()
                self.parts.remove(self.slots)
                host.journal()
                from bench import Slots
                self.slots = Slots()
                self.parts.append(self.slots)
                self.settings.put("update.trial", None)
                self.start()

    def test_connection_never_recovers(self) -> None:
        self.publish(make_release())
        self.web.cut_after = [50000] + [0] * 20
        self.install_fails(ABI["TLS_E_CUT"])
        self.assertEqual(len(self.web.asked), 7)                                        # описание, файл и пять повторов

    def test_wrong_file(self) -> None:
        release = make_release()
        self.publish(release, sha256="0" * 64)
        self.assertIn("checksum", self.install_fails(U["E_SPOILED"])["text"])
        self.publish(release)
        self.web.pages[SOURCE + "os-0.3.0.bin"] = 200, release[:-5000]                  # на сервере файл короче, чем в описании
        self.install_fails(U["E_SHORT"])
        self.publish(release, size=len(release) + 7)
        self.install_fails(U["E_NOT_RELEASE"])
        del self.web.pages[SOURCE + "os-0.3.0.bin"]
        self.install_fails(U["E_NOTHING"])


class FileTest(UpdateTest):
    """Выпуск из файла."""

    def test_guard_before_install_and_core(self) -> None:
        self.files.files["/evo/os.bin"] = make_release()
        for error in ("BUSY", "IO", "NO_OPERATION"):
            self.files.guard_error = E[error]
            self.refused(error, self.call, "INSTALL", data=b"/evo/os.bin")
            self.refused(error, self.call, "TANG", U["TANG_WRITE"])
            self.assertEqual(self.files.guards[-2:], [ABI["FILES_BUSY_UPDATE"], ABI["FILES_BUSY_CORE"]])
            self.assertEqual(self.state()["phase"], U["IDLE"])
        self.assertEqual(self.files.asked, [])
        self.assertFalse(self.slots.prepared)
        self.check_untouched()
        self.files.guard_error = 0
        self.call("INSTALL", data=b"/evo/os.bin")
        self.wait_restart()

    def test_failed_flush_releases_guard_before_switch(self) -> None:
        self.files.files["/evo/os.bin"] = make_release()
        self.files.flush_error = E["IO"]
        self.call("INSTALL", data=b"/evo/os.bin")
        state = self.wait(lambda s: s["phase"] == U["IDLE"])
        self.assertEqual((state["status"], state["why"]), (E["IO"], U["E_FILE"]))
        self.assertIsNone(self.files.reservation)
        self.assertNotIn(S["SWITCH"], self.slots.log)
        self.check_untouched()

    def test_files_restarted_while_loading(self) -> None:
        self.files.files["/evo/os.bin"] = make_release()
        self.files.lose_at = 2                                                          # после проверки записанного, до подмены файлов и копии ОС
        self.call("INSTALL", data=b"/evo/os.bin")
        state = self.wait(lambda s: s["phase"] == U["IDLE"])
        self.assertEqual(state["status"], E["RESTARTED"])
        self.assertIsNone(self.files.reservation)
        self.assertIn(S["READ"], self.slots.log)
        self.assertNotIn(S["SWITCH"], self.slots.log)
        self.check_untouched()

    def test_install(self) -> None:
        self.files.files["/evo/os.bin"] = make_release()
        self.call("INSTALL", data=b"/evo/os.bin")
        self.wait_restart()
        self.check_written("0.3.0", 3)

    def test_files_for_the_os_disk(self) -> None:
        """Часть system: модули форматов и прочее, что не обязано лежать во flash-пакете, приезжают файлами на /sys."""
        wanted = {"SYSTEM31/FORMATS/JPEG.format/format.txt": b"kind picture\n", "SYSTEM31/FORMATS/JPEG.format/program.elf": bytes(range(256)) * 400,
                  "SYSTEM31/FONTS/empty": b"", "SYSTEM31/last": b"z"}
        self.files.files["/sys/SYSTEM31/FORMATS/JPEG.format/format.txt"] = b"old"          # прежний файл подменяется новым
        kept = {"wall.jpg": b"mine", "SYSTEM31/SOUNDFONTS/my.sf2": b"mine too"}          # а чужое на диске ОС не трогают
        gone = ("SYSTEM31/FORMATS/OLD.format/format.txt", "SYSTEM31/FORMATS/OLD.format/more/deep", "SYSTEM31/FORMATS/JPEG.format/extra", "SYSTEM31/FORMATS/a.new",
                "SYSTEM/FORMATS/JPEG.format/program.elf", "SYSTEM/last")                 # чего в выпуске больше нет, то уходит, и прежняя папка тоже
        self.files.files.update({f"/sys/{path}": data for path, data in (kept | dict.fromkeys(gone, b"old")).items()})
        self.files.files["/evo/os.bin"] = make_release(system=system_part(wanted))
        self.call("INSTALL", data=b"/evo/os.bin")
        self.wait_restart()
        self.check_written("0.3.0", 3)
        on_disk = {path[5:]: data for path, data in self.files.files.items() if path.startswith("/sys/")}
        self.assertEqual(on_disk, wanted | kept)
        self.assertIn("/sys", self.files.flushed)

    def test_video_moves_to_card(self) -> None:
        """После обновления имя video свободно для плеера с карты. Его файлы остаются на месте."""
        old = "/sys/SYSTEM31/APPS/Video.app"
        card = {"/tang/SYSTEM31/APPS/Video.app/program.elf": b"card", "/tang/SYSTEM31/APPS/Video.app/data/list.txt": b"mine"}
        viewer = "SYSTEM31/APPS/Viewer.app/program.elf"
        release = make_release(system=system_part({viewer: b"new"}))
        self.files.files.update(card | {f"{old}/program.elf": b"built-in", "/evo/os.bin": release})
        self.call("INSTALL", data=b"/evo/os.bin")
        self.wait_restart()
        self.assertEqual(self.files.files, card | {f"/sys/{viewer}": b"new", "/evo/os.bin": release})
        self.assertNotIn(old, self.files.emptied)

    def test_no_room_on_the_os_disk(self) -> None:
        """Мало места на диске ОС: известно заранее — отказ сразу, flash не тронута; кончилось посреди дела — ни файлов, ни пустых папок."""
        before = {"/sys/SYSTEM31/APPS/Old.app/program.elf": b"old"}
        part = system_part({"SYSTEM31/APPS/Old.app/program.elf": b"n" * 90000, "SYSTEM31/APPS/New.app/program.elf": b"x" * 90000})
        self.files.files.update(before | {"/evo/os.bin": make_release(system=part)})
        for free, room in ((400, None), (None, 120000)):
            with self.subTest(free=free, room=room):
                self.files.free, self.files.room = free, room
                self.files.emptied.clear()
                erased = len(self.slots.log)
                self.call("INSTALL", data=b"/evo/os.bin")
                state = self.wait(lambda s: s["phase"] == U["IDLE"])
                self.assertEqual((state["why"], state["more"]), (U["E_FILE"], -ABI["OS_E_NO_SPACE"]))
                self.assertIn("not enough free space on the internal disk", state["text"])
                self.assertEqual(len(self.slots.log) == erased, room is None)
                self.assertEqual({path: data for path, data in self.files.files.items() if path.startswith("/sys/")}, before)
                self.assertNotIn("/sys/SYSTEM31/APPS/New.app", self.files.emptied)       # папку, заведённую ради этого файла, тоже убрали
        self.files.free, self.files.room = 440, None                                     # 176 КБ файлов и запас
        self.call("INSTALL", data=b"/evo/os.bin")
        self.wait_restart()

    def test_bad_files_leave_the_disk_alone(self) -> None:
        """Часть system испорчена или лезет не в свою папку — на диске ОС всё остаётся как было, и ОС не переключается."""
        before = {"/sys/SYSTEM31/FORMATS/JPEG.format/format.txt": b"old", "/sys/wall.jpg": b"mine"}
        whole = system_part({"SYSTEM31/a": b"x" * 50000, "SYSTEM31/b": b"y"})
        bad = [whole[:-1], whole + b"!", b"garbage" * 10, system_part({"SYSTEM31/a": b"1", "wall.jpg": b"not mine"}), system_part({"SYSTEM31/../wall.jpg": b"x"}),
               system_part({"SYSTEM31/dir/": b"x"}), system_part({"SYSTEM31/" + "n" * 200: b"x"}), system_part({f"SYSTEM31/{n}": b"" for n in range(129)})]
        for number, part in enumerate(bad):
            with self.subTest(number):
                self.files.files.update(before)
                self.files.files["/evo/os.bin"] = make_release(system=part)
                self.call("INSTALL", data=b"/evo/os.bin")
                self.assertEqual(self.wait(lambda s: s["phase"] == U["IDLE"])["why"], U["E_NOT_RELEASE"])
                self.assertEqual({path: data for path, data in self.files.files.items() if path.startswith("/sys/")}, before)
        self.assertEqual(self.files.open_files, {})

    def test_never_back(self) -> None:
        """Назад версию не ставят: выпуск старее работающей ОС (здесь 0.2.0) служба не берёт. Ту же версию переставить можно."""
        for version in ("0.1.9", "0.1.10", "0.0.99"):
            self.files.files["/evo/os.bin"] = make_release(version)
            self.call("INSTALL", data=b"/evo/os.bin")
            state = self.wait(lambda s: s["phase"] == U["IDLE"])
            self.assertEqual((state["why"], state["text"]), (U["E_OLDER"], "this release is older than the OS that is installed"), version)
        self.check_untouched()
        self.slots.unknown = True                                                       # не узнали, какая версия работает: сравнить не с чем — не ставим
        self.files.files["/evo/os.bin"] = make_release("0.3.0")
        self.call("INSTALL", data=b"/evo/os.bin")
        self.assertEqual(self.wait(lambda s: s["phase"] == U["IDLE"])["why"], U["E_FLASH"])
        self.slots.unknown = False
        self.check_untouched()
        self.files.files["/evo/os.bin"] = make_release("0.2.0", seed=9)                   # та же версия, другая сборка
        self.call("INSTALL", data=b"/evo/os.bin")
        self.wait_restart()
        self.check_written("0.2.0", 9)

    def test_big_numbers_in_a_version(self) -> None:
        """Большое число в версии — это новее, а не ноль: 0.1024.0 не старее, чем 0.2.0."""
        self.files.files["/evo/os.bin"] = make_release("0.1024.0")
        self.call("INSTALL", data=b"/evo/os.bin")
        self.wait_restart()

    def test_failures(self) -> None:
        self.call("INSTALL", data=b"/evo/none.bin")
        state = self.wait(lambda s: s["phase"] == U["IDLE"])
        self.assertEqual((state["why"], state["text"]), (U["E_FILE"], "no such file"))
        self.files.files["/evo/half.bin"] = make_release()[:99999]
        self.call("INSTALL", data=b"/evo/half.bin")
        self.assertEqual(self.wait(lambda s: s["phase"] == U["IDLE"])["why"], U["E_SHORT"])
        self.assertEqual(self.files.open_files, {})
        self.refused("TOO_BIG", self.call, "INSTALL", data=b"/" * 2000)
        self.check_untouched()


class CoreBench(UpdateTest):
    """Плата, у которой есть экран: он принимает ядра для Tang."""

    def setUp(self) -> None:
        super().setUp()
        self.screen = Screen()
        self.parts.append(self.screen)
        self.stop()                                                                     # служба находит экран, когда запускается
        self.start()

    def check_quiet(self) -> None:
        """Ни плату не перезапускали, ни копию ОС не трогали."""
        self.assertFalse(self.slots.restarted.is_set())
        self.check_untouched()

    def install(self, image: bytes) -> dict:
        self.files.files["/evo/core.bin"] = image
        self.call("INSTALL", data=b"/evo/core.bin")
        return self.wait(lambda s: s["phase"] == U["IDLE"])


class CoreTest(CoreBench):
    """Вместо выпуска прислали ядро ОС для Tang."""

    def test_files_restarted_before_core_write(self) -> None:
        self.files.lose_at = 1
        state = self.install(make_core(7))
        self.assertEqual(state["status"], E["RESTARTED"])
        self.assertEqual((self.screen.asked, self.screen.image), (0, b""))
        self.assertIsNone(self.files.reservation)
        self.check_quiet()

    def test_file(self) -> None:
        for size in (30000, 32768, 65536, 150001):
            image = make_core(size, size)
            state = self.install(image)
            self.assertEqual((state["status"], self.screen.image), (0, image))
        self.assertIn("/sys", self.files.flushed)                                       # диски сохранены раньше, чем пропадёт карта Tang
        self.assertEqual(self.files.open_files, {})
        self.check_quiet()

    def test_refusals(self) -> None:
        texts = {(E["IO"], ABI["SCREEN_CORE_FLASH"]): "the flash memory of Tang failed",
                 (E["IO"], ABI["SCREEN_CORE_RETURNED"]): "the new core of Tang does not work, the previous one is back",
                 (E["IO"], ABI["SCREEN_CORE_SILENT"]): "the new core of Tang does not work, and the previous one is not restored",
                 (E["ABSENT"], 0): "Tang does not answer or is busy with another core", (E["BAD_VALUE"], 0): "this is not an OS core for Tang, or it is damaged"}
        for (status, why), text in texts.items():
            self.screen.end = status, (why,)
            state = self.install(make_core(7))
            self.assertEqual((state["status"], state["text"]), (E["IO"], text))
            self.assertEqual(self.screen.image, b"")                                    # экран забыл присланное
        self.screen.end = 0, (ABI["SCREEN_CORE_UNTRIED"],)
        state = self.install(make_core(7))
        self.assertEqual((state["status"], state["more"], state["text"]), (0, ABI["SCREEN_CORE_UNTRIED"], ""))
        self.check_quiet()

    def test_network(self) -> None:
        code, image = self.lan(), make_core(8)
        pc = Pc(self.port())
        self.assertEqual(pc.order(image, code), "send")
        pc.socket.sendall(image)
        self.assertEqual(pc.line(), "done")
        pc.close()
        self.assertEqual((self.screen.image, self.screen.asked), (image, 1))
        self.wait(lambda s: s["phase"] == U["IDLE"])
        pc = Pc(self.port())                                                            # по дороге испортилось
        self.assertEqual(pc.order(image, code), "send")
        pc.socket.sendall(image[:-20000] + b"?" + image[-19999:])
        self.assertEqual(pc.line(), "error the checksum does not match: the data is damaged")
        pc.close()
        self.assertEqual((self.screen.image, self.screen.asked), (b"", 1))
        self.wait(lambda s: s["phase"] == U["IDLE"])
        pc = Pc(self.port())                                                            # оборвалось
        self.assertEqual(pc.order(image, code), "send")
        pc.socket.sendall(image[:70000])
        pc.close()
        self.wait(lambda s: s["phase"] == U["IDLE"])
        self.assertEqual((self.screen.image, self.screen.asked), (b"", 1))
        self.check_quiet()

    def test_real_script(self) -> None:
        folder = Path(os.environ.get("OS_BENCH_DIR", r"E:\zx\cache\tmp\s31os\host")) / f"send_core_{os.getpid()}"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "send.ps1").write_bytes((HERE.parents[1] / "tools" / "send.ps1").read_bytes())
        image, code = make_core(9), self.lan()
        (folder / "os_core.bin").write_bytes(image)
        run = lambda: subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(folder / "send.ps1"), str(folder / "os_core.bin"), "-To", "127.0.0.1",
                                      "-Port", str(self.port()), "-Code", code], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)       # noqa: E731
        done = run()
        self.assertEqual((done.returncode, self.screen.image), (0, image), done.stdout.decode("cp866"))
        self.assertIn("The core is written and checked", done.stdout.decode("cp866"))
        self.wait(lambda s: s["phase"] == U["IDLE"])
        self.screen.end = E["IO"], (ABI["SCREEN_CORE_RETURNED"],)
        done = run()
        self.assertEqual(done.returncode, 1)
        self.assertIn("Failed: the new core of Tang does not work, the previous one is back", done.stdout.decode("cp866"))
        for path in folder.iterdir():
            path.unlink()
        folder.rmdir()


class TangTest(CoreBench):
    """Ядро, которое привёз выпуск: то ли лежит в Tang."""
    FILE = "/sys/SYSTEM31/TANG/os_core.bin"

    def begin(self, own: bytes, slot: bytes | None) -> None:
        """Плату включили: на диске ОС лежит own, в Tang — slot."""
        self.files.files[self.FILE], self.screen.slot = own, slot
        self.reboot()

    def tang(self, order: str = "SHOW", app=None) -> list:
        return (app or self.app).call(self.handle, U["TANG"], U["TANG_" + order])[0][:3]

    def shows(self, state: str, written: int = 0, good: int = 0) -> None:
        self.assertEqual(self.tang(), [U["TANG_" + state], written, good])

    def test_same_or_not(self) -> None:
        mine, other = make_core(1, 300_000), make_core(2, 300_000)
        for slot, state in ((None, "UNKNOWN"), (mine, "SAME"), (mine + b"tail of a longer core" * 20000, "SAME"), (other, "OTHER"), (b"", "OTHER")):
            with self.subTest(state, slot=slot and slot[:30]):
                self.begin(mine, slot)
                self.shows(state)
        for at in range(0, 300_000, 0x8000):                                            # разница видна в любом образце
            self.screen.slot = mine[:at + 63] + bytes([mine[at + 63] ^ 1]) + mine[at + 64:]
            self.shows("OTHER")
        del self.files.files[self.FILE]                                                 # ОС поставили по кабелю: файлов на её диске нет
        self.reboot()
        self.shows("UNKNOWN")
        self.assertEqual(self.files.open_files, {})

    def test_short_and_empty_files(self) -> None:
        for size in (1, 63, 64, 4095, 4096, 4097, 0x8000, 0x8040, 0x10000):
            own = make_core(5, 200_000)[:size]
            self.begin(own, own)
            self.shows("SAME")
        self.begin(b"", b"")
        self.shows("UNKNOWN")

    def test_write(self) -> None:
        mine = make_core(1, 300_000)
        self.begin(mine, make_core(2, 300_000))
        self.shows("OTHER")
        self.tang("WRITE")
        self.assertEqual(self.wait(lambda s: s["phase"] == U["IDLE"])["status"], 0)
        self.assertEqual(self.screen.image, mine)
        self.shows("SAME", 1, 1)
        self.reboot()
        self.shows("SAME")
        self.assertIsNone(self.settings.text("update.last"))
        self.check_quiet()

    def test_write_fails(self) -> None:
        """Не вышло — сама ОС второй раз его не предложит, а записать по просьбе по-прежнему можно."""
        mine = make_core(1, 300_000)
        self.begin(mine, make_core(2, 300_000))
        self.screen.end = E["IO"], (ABI["SCREEN_CORE_RETURNED"],)
        self.tang("WRITE")
        self.assertEqual(self.wait(lambda s: s["phase"] == U["IDLE"])["why"], U["E_CORE"])
        self.shows("KEPT", 1, 0)
        self.reboot()
        self.shows("KEPT")
        self.screen.end = 0, ()
        self.tang("WRITE")
        self.wait(lambda s: s["phase"] == U["IDLE"])
        self.shows("SAME", 1, 1)

    def test_keep(self) -> None:
        """Отказались — об этой паре больше не спрашиваем. Новое ядро в выпуске или третье в Tang — уже другая пара."""
        mine, other = make_core(1, 300_000), make_core(2, 300_000)
        self.begin(mine, other)
        self.assertEqual(self.tang("KEEP"), [U["TANG_KEPT"], 0, 0])
        self.reboot()
        self.shows("KEPT")
        self.begin(make_core(3, 300_000), other)
        self.shows("OTHER")
        self.begin(mine, make_core(4, 300_000))
        self.shows("OTHER")
        self.begin(mine, mine)
        self.shows("SAME")

    def test_cores_with_the_same_samples(self) -> None:
        """Ядра разнятся там, куда образцы не попали: что записали, служба помнит, и новое всё равно предложит."""
        first = make_core(1, 300_000)
        second = first[:1000] + bytes([first[1000] ^ 1]) + first[1001:]
        self.begin(first, make_core(2, 300_000))
        self.tang("WRITE")
        self.wait(lambda s: s["phase"] == U["IDLE"])
        self.begin(second, self.screen.slot)
        self.shows("OTHER")
        self.tang("WRITE")
        self.wait(lambda s: s["phase"] == U["IDLE"])
        self.assertEqual(self.screen.slot[:300_000], second)
        self.shows("SAME", 1, 1)

    def test_core_sent_by_hand(self) -> None:
        """Другое ядро прислали сами — значит, так и хотели."""
        mine = make_core(1, 300_000)
        self.begin(mine, mine)
        self.shows("SAME")
        self.install(make_core(2, 300_000))
        self.shows("KEPT", 1, 1)
        self.reboot()
        self.shows("KEPT")
        self.install(mine)
        self.shows("SAME", 1, 1)

    def test_order_and_rights(self) -> None:
        mine = make_core(1, 300_000)
        self.begin(mine, b"")
        stranger = host.Client("stranger", host.PROGRAM)
        self.addCleanup(stranger.stop)
        handle = stranger.open("update")
        self.assertEqual(stranger.call(handle, U["TANG"], 0)[0][0], U["TANG_OTHER"])
        for order in ("WRITE", "KEEP"):
            self.refused("DENIED", stranger.call, handle, U["TANG"], U["TANG_" + order])
        self.refused("BAD_VALUE", self.call, "TANG", 3)
        self.shows("OTHER")

    def test_not_during_the_trial(self) -> None:
        self.begin(make_core(1, 300_000), make_core(2, 300_000))
        self.files.files["/evo/os.bin"] = make_release()
        self.call("INSTALL", data=b"/evo/os.bin")
        self.wait_restart()
        self.reboot()
        self.wait(lambda s: s["phase"] == U["TRIAL"])
        self.refused("BUSY", self.tang)                                                  # версия, может быть, ещё и не останется
        self.refused("BUSY", self.tang, "WRITE")
        self.pass_trial()
        self.shows("OTHER")


class TrialTest(UpdateTest):
    """Пробный запуск."""

    def install(self) -> None:
        self.files.files["/sys/os.bin"] = make_release()
        self.call("INSTALL", data=b"/sys/os.bin")
        self.wait_restart()

    def end(self) -> dict:
        """Довести пробу до конца: вернёт состояние после последнего перезапуска."""
        self.reboot()
        self.wait(lambda s: s["phase"] == U["TRIAL"])
        for _ in range(1200):
            if self.slots.restarted.is_set():
                self.reboot()
                return self.state()
            state = self.state()
            if state["phase"] == U["IDLE"]:
                return state
            advance(250)
            time.sleep(0.005)
        raise TimeoutError("проба не кончается")

    def check_returned(self, state: dict, why: str) -> None:
        self.assertEqual((state["version"], state["last"], state["last_version"], state["last_text"]), ("0.2.0", U["RETURNED"], "0.3.0", why))
        self.assertEqual((state["other_version"], state["other_state"], state["phase"]), ("0.3.0", S["REFUSED"], U["IDLE"]))
        self.assertIsNone(self.settings.text("update.trial"))

    def test_module_does_not_work(self) -> None:
        self.install()
        self.files.guard_error = self.files.flush_error = E["BUSY"]                    # аварийный откат от files не зависит
        host.set_modules(settings=(RUNNING, 1), wifi=(FAILED, 6), update=(RUNNING, 1))
        self.check_returned(self.end(), "module wifi does not work")

    def test_module_does_not_start(self) -> None:
        self.install()
        host.set_modules(settings=(RUNNING, 1), wifi=(WAITING, 0), update=(RUNNING, 1))
        self.check_returned(self.end(), "module wifi does not start")

    def test_no_network(self) -> None:
        self.install()
        self.net.online = False
        self.check_returned(self.end(), "the network does not come up")

    def test_no_network_before(self) -> None:
        self.net.online = False                                                         # её и не было: новой версии это не в вину
        self.install()
        self.assertEqual(self.end()["last"], U["KEPT"])

    def test_not_worse_than_before(self) -> None:
        """Модуль, который не работал и раньше, новый модуль и исчезнувший — не повод возвращаться."""
        self.install()
        host.set_modules(settings=(RUNNING, 1), evo=(WAITING, 0), fresh=(FAILED, 6), update=(RUNNING, 1))
        host.journal()
        self.assertEqual(self.end()["last"], U["KEPT"])
        gone = [line for line in host.journal() if "is not in this version" in line]
        self.assertEqual([line.split("module ")[1].split()[0] for line in gone], ["wifi"])

    def test_nothing_to_compare_with(self) -> None:
        """Записи о прежней версии нет: тогда плохо любое падение, а тот, кто ещё ждёт своего, не мешает."""
        for state, last in ((WAITING, U["KEPT"]), (FAILED, U["RETURNED"])):
            with self.subTest(state):
                self.slots.copies[1 - self.slots.now].state = 0
                self.install()
                self.settings.put("update.trial", None)
                host.set_modules(settings=(RUNNING, 1), wifi=(state, 1), update=(RUNNING, 1))
                self.assertEqual(self.end()["last"], last)
                host.set_modules(settings=(RUNNING, 1), wifi=(RUNNING, 1), update=(RUNNING, 1))
                self.slots.now = self.slots.next = 0
                self.slots.copies[0].state = S["GOOD"]

    def test_settings_are_read_late(self) -> None:
        """Настройки не прочлись сразу — это не «записи нет»: проба ждёт их и сравнивает как положено."""
        self.install()
        self.settings.unread.add("update.trial")
        host.set_modules(settings=(RUNNING, 1), wifi=(WAITING, 0), update=(RUNNING, 1))
        self.reboot()
        for _ in range(100):                                                            # прошло больше, чем длится спокойная проба
            advance(250)
            time.sleep(0.005)
        self.assertEqual(self.state()["phase"], U["TRIAL"])
        self.settings.unread.clear()
        while not self.slots.restarted.is_set():
            advance(250)
            time.sleep(0.005)
        self.reboot()
        self.check_returned(self.state(), "module wifi does not start")

    def test_settings_are_never_read(self) -> None:
        self.install()
        self.settings.unread.add("update.trial")
        self.reboot()
        while not self.slots.restarted.is_set():
            advance(1000)
            time.sleep(0.005)
        self.settings.unread.clear()
        self.reboot()
        self.check_returned(self.state(), "the settings cannot be read")

    def test_restless_module(self) -> None:
        self.install()
        self.reboot()
        self.wait(lambda s: s["phase"] == U["TRIAL"])
        for starts in range(2, 200):                                                    # падает и встаёт, падает и встаёт
            host.set_modules(settings=(RUNNING, 1), wifi=(RUNNING, starts), update=(RUNNING, 1))
            advance(5000)
            time.sleep(0.03)
            if self.slots.restarted.is_set():
                break
        self.reboot()
        self.check_returned(self.state(), "module wifi keeps restarting")

    def test_one_fall_is_forgiven(self) -> None:
        self.install()
        host.set_modules(settings=(RUNNING, 1), wifi=(RUNNING, 2), update=(RUNNING, 1))
        self.assertEqual(self.end()["last"], U["KEPT"])

    def test_crash_hang_button(self) -> None:
        for reset, why in (("CRASH", "it crashed"), ("HANG", "it hung"), ("POWER", "the board was restarted during the trial")):
            with self.subTest(reset):
                self.install()
                self.reboot()
                self.wait(lambda s: s["phase"] == U["TRIAL"])
                self.reboot(reset)
                self.check_returned(self.state(), why)

    def test_power_lost_before_switch(self) -> None:
        self.files.files["/sys/os.bin"] = make_release()
        self.slots.fail = "RESTART"                                                     # настройка записана, а переключиться не успели
        self.call("INSTALL", data=b"/sys/os.bin")
        self.wait(lambda s: self.settings.text("update.trial"))
        self.stop()
        self.slots.fail = ""
        self.slots.next = self.slots.now
        self.slots.copies[1].state = 0
        self.slots.reboot("POWER")
        self.start()
        state = self.state()
        self.assertEqual((state["version"], state["last"], state["last_version"]), ("0.2.0", U["STOPPED"], "0.3.0"))

    def test_service_falls_during_trial(self) -> None:
        self.install()
        self.reboot()
        self.wait(lambda s: s["phase"] == U["TRIAL"])
        self.stop()                                                                     # сама служба упала и запустилась снова
        self.start()
        self.assertEqual(self.pass_trial()["last"], U["KEPT"])

    def test_keep_fails(self) -> None:
        self.install()
        self.slots.fail = "KEEP"
        self.reboot()
        self.wait(lambda s: s["phase"] == U["TRIAL"])
        while not self.slots.restarted.is_set():
            advance(250)
            time.sleep(0.005)
        self.slots.fail = ""
        self.reboot()
        self.check_returned(self.state(), "the flash memory failed")


class BackTest(UpdateTest):
    """Возврат к другой копии."""

    def test_back(self) -> None:
        self.refused("NOT_FOUND", self.call, "BACK")
        self.assertEqual(self.state()["phase"], U["IDLE"])
        self.files.files["/sys/os.bin"] = make_release()
        self.call("INSTALL", data=b"/sys/os.bin")
        self.wait_restart()
        self.reboot()
        self.assertEqual(self.pass_trial()["version"], "0.3.0")
        self.files.guard_error = E["BUSY"]
        self.refused("BUSY", self.call, "BACK")
        self.assertEqual(self.slots.next, self.slots.now)
        self.assertFalse(self.slots.restarted.is_set())
        self.files.guard_error = 0
        self.call("BACK")
        self.wait_restart()
        self.reboot()
        state = self.pass_trial()
        self.assertEqual((state["version"], state["last"], state["last_version"], state["other_version"]), ("0.2.0", U["KEPT"], "0.2.0", "0.3.0"))


class RightsTest(UpdateTest):
    """Без права system.update."""
    rights = "net"

    def test_rights(self) -> None:
        self.assertEqual(self.state()["version"], "0.2.0")
        for name in ("INSTALL", "BACK", "LAN"):
            self.refused("DENIED", self.call, name, room=40)
        self.assertEqual((self.slots.log, self.settings.log), ([], []))
