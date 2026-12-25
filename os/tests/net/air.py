"""Плата в настоящей сети Wi-Fi: скорость и точность TCP в обе стороны, выход в интернет.

На плате — обычная ОС с программой netspeed (папка air). Плата уже должна знать сеть (консоль, wifi join):
  build.ps1 -Extra <копия папки air в пути без пробелов> -Flash
  python air.py <адрес платы> [МБ] [сколько раз]
"""
import socket
import statistics
import struct
import sys
import time

BASE = bytes((i * 7 + (i >> 8) * 13) & 255 for i in range(65536))


def pattern(size: int) -> bytes:
    parts = (BASE.translate(bytes((c + k) & 255 for c in range(256))) for k in range((size + 65535) // 65536))
    return b"".join(parts)[:size]


def talk(board: str, letter: bytes, size: int, data: bytes = b"") -> tuple[bytes, float]:
    with socket.create_connection((board, 5001), 10) as link:
        link.settimeout(30)
        start = time.perf_counter()
        link.sendall(letter + struct.pack("<I", size) + data)
        came = bytearray()
        while part := link.recv(262144):
            came += part
        return bytes(came), time.perf_counter() - start


def main() -> int:
    board, size, turns = sys.argv[1], int(sys.argv[2] if len(sys.argv) > 2 else 4) << 20, int(sys.argv[3] if len(sys.argv) > 3 else 3)
    data, wrong, speed = pattern(size), 0, {b"R": [], b"W": []}
    for turn in range(turns):
        for letter, expected in ((b"R", f"принято {size}, неверных 0".encode()), (b"W", data + "готово".encode())):
            answer, took = talk(board, letter, size, data if letter == b"R" else b"")
            wrong += answer != expected
            speed[letter].append(size / took / 1024)
    for letter, name in ((b"R", "ПК → плата"), (b"W", "плата → ПК")):
        print(f"{name}: {statistics.median(speed[letter]):.0f} КБ/с (от {min(speed[letter]):.0f} до {max(speed[letter]):.0f})")
    answer, _ = talk(board, b"O", 0)
    print("интернет:", answer.decode())
    print("ошибок:", wrong)
    return int(bool(wrong) or "200" not in answer.decode())


if __name__ == "__main__":
    sys.exit(main())
