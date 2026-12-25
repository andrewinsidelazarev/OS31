"""Светодиод на плате: дать ОС дела и прочитать из журнала, какие цвета пошли по его проводу.

  python board.py АДРЕС [--port COM15]

В ОС должны быть модули ledwatch (папка board рядом) и feed (tests/update/board): build.ps1 -Extra.
"""
import argparse
import re
import socket
import time

import serial


def main() -> None:
    options = argparse.ArgumentParser()
    options.add_argument("board")
    options.add_argument("--port", default="COM15")
    args = options.parse_args()
    line = serial.Serial()
    line.port, line.timeout, line.dtr, line.rts = args.port, 0.05, False, False
    line.open()

    def journal(seconds: float) -> str:
        came, end = b"", time.time() + seconds
        while time.time() < end:
            came += line.read(4096)
        return came.decode("utf-8", "replace")

    def colors(text: str) -> str:
        return " ".join(re.findall(r"ledwatch: ([0-9A-F]{6})", text))

    def command(text: str) -> str:
        line.write((text + "\r").encode())
        came, end = "", time.time() + 30
        while "os31> " not in came.partition(text)[2]:
            if time.time() > end:
                raise TimeoutError(came)
            came += journal(0.1)
        return came + journal(0.7)

    journal(1)
    print("файл из сети на диск:", end=" ")
    with socket.create_connection((args.board, 5003), 10) as link:
        link.settimeout(30)
        link.sendall(b"/sys/led.bin 400000\n" + bytes(400000))
        print(link.recv(100).decode().strip(), "|", colors(journal(1.5)))
        link.close()
    with socket.create_connection((args.board, 5003), 10) as link:
        link.sendall(b"/sys/led.bin 0\n")
        link.recv(100)
    journal(1)
    text = command("update check")
    print("обращение к серверу:", colors(text))
    for value in ("100", "0", "3"):
        text += (came := command(f"set light.brightness {value}"))
        print(f"яркость {value}:", colors(came))
    text += (came := command("unset light.brightness"))
    print("обычная:", colors(came))
    print(re.findall(r"ledwatch: \S+ (.*)", text)[-1].strip())
    line.close()


main()
