"""Приложения с диска на настоящей плате, как это делает пользователь: папку Name.app кладёт на диск платы по FTP,
а запускает её командами консоли.

  tools/app.ps1 "tests/programs/Test app"
  tools/build.ps1 -Extra <папка с копией tests/modules/ramdisk> -Flash
  python appboard.py [--port COM15] [--address 192.168.1.118]

Запускать после сброса платы: диск в памяти должен быть пуст. Имя и пароль FTP — случайные: скрипт сам включает доступ командой share и сам же его закрывает."""
import argparse
import ftplib
import io
import re
import secrets
import sys
import time
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parents[1] / "smb"))

import shareboard                                                                       # noqa: E402
from shareboard import Board, check                                                     # noqa: E402

APP = Path(r"E:\zx\cache\tmp\s31os\apps\Test app.app")
PLACE = "/ram32/GAMES"


def with_right(program: bytes, line: bytes) -> bytes:
    """Та же программа, но с другим описанием: строка about заменена просьбой о праве, а остаток строки — примечание."""
    at = program.index(b"about ")
    end = program.index(b"\n", at)
    assert len(line) + 2 <= end - at
    return program[:at] + line + b"\n" + b"#" * (end - at - len(line) - 1) + program[end:]


def main() -> int:
    options = argparse.ArgumentParser()
    options.add_argument("--port", default="COM15")
    options.add_argument("--address", default="192.168.1.118")
    args = options.parse_args()
    board = Board(args.port)
    user, password = "proba" + secrets.token_hex(2), secrets.token_urlsafe(12)
    board.command("")
    board.command("share on ftp", b"Name: ")
    board.command(user, b"Password: ")
    board.command(password, b"again: ")
    board.command(password)
    try:
        ftp = ftplib.FTP(args.address, timeout=20, encoding="utf-8")
        ftp.login(user, password)

        def put(path: str, data: bytes) -> None:
            ftp.storbinary("STOR " + path, io.BytesIO(data))
        program = (APP / "program.elf").read_bytes()
        old = re.search(r"^ *(\d+)  testapp ", board.command("rights"), re.M)          # осталось от прерванной проверки
        if old:
            board.command("rights forget " + old[1])
        for folder in ("", "/Test app.app", "/Test app.app/res", "/Asks.app"):
            ftp.mkd(PLACE + folder)
        for path in APP.rglob("*"):
            if path.is_file():
                put(f"{PLACE}/Test app.app/{path.relative_to(APP).as_posix()}", path.read_bytes())
        put(f"{PLACE}/Asks.app/program.elf", with_right(program, b"right files"))
        put("/ram32/secret.txt", b"secret")

        def run(line: str, code: int, *answers: str) -> bool:
            board.serial.write((line + "\r").encode())
            text = ""
            for answer in answers:
                text += board.wait(b"yes or no: ")
                board.serial.write((answer + "\r").encode())
            end, found = time.time() + 10, None                                         # ответ консоли и строка журнала приходят в любом порядке
            while not (found and "Started, number" in text) and time.time() < end:
                text += board.serial.read(4096).decode("utf-8", "replace")
                found = re.search(r"finished, code (-?\d+)\s", text)
            if not found or int(found[1]) != code:
                print(text)
            return found is not None and int(found[1]) == code and "Started, number" in text

        check("запуск по пути с пробелом", run(f'run "{PLACE}/Test app.app"', 1))
        board.command(f'link /ram32/Ярлык "{PLACE}/Test app.app"')
        shown = board.command("files /ram32")
        check("ссылка видна в files", "Ярлык -> " in shown)
        check("запуск по ссылке, свои записи на месте", run("run /ram32/Ярлык", 2))
        back = io.BytesIO()
        ftp.retrbinary(f"RETR {PLACE}/data/Test app/count", back.write)
        check("записи приложения — рядом с ним", back.getvalue() == b"\x02")
        shown = board.command(f"run {PLACE}/Asks.app read /ram32/secret.txt", b"yes or no: ") + board.command("no")
        check("просит право — консоль спрашивает; «нет» — не запущено", "wants to:" in shown and "Not started." in shown)
        check("«да» — запущено, и файл прочитан", run(f"run {PLACE}/Asks.app read /ram32/secret.txt", 1006, "yes"))
        check("второй раз не спрашивает", run(f"run {PLACE}/Asks.app read /ram32/secret.txt", 1006))
        shown = board.command("rights")
        number = re.search(r"^ *(\d+)  testapp +files\s*$", shown, re.M)
        check("разрешение видно в rights", number is not None)
        if number:
            board.command("rights forget " + number[1])
        shown = board.command(f"run {PLACE}/Asks.app", b"yes or no: ") + board.command("no")
        check("забыли разрешение — спрашивает снова", "Not started." in shown)
        shown = board.command(f'run "{PLACE}/Test app.app" stay')
        number = re.search(r"Started, number (\d+)", shown)
        time.sleep(0.5)
        check("работающее видно в programs", number is not None and "/Test app.app" in board.command("programs"))
        check("stop его снимает", number is not None and "Stopped." in board.command("stop " + number[1]) and "/Test app.app" not in board.command("programs"))
        check("нет приложения — сказано словами", "Failed" in board.command("run /ram32/none.app"))
        ftp.quit()
    finally:
        shown = board.command("share off")
        check("доступ закрыт", "are erased" in shown)
    print("ошибок", shareboard.wrong)
    return shareboard.wrong


if __name__ == "__main__":
    sys.exit(main())
