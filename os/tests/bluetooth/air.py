"""Плата в эфире: приказы программе hcitest. air.py <адрес платы> <буква>[число] …  Буквы — в hcitest/src/lib.rs."""
import socket
import struct
import sys


def ask(board: str, order: str, patience: float = 120) -> str:
    with socket.create_connection((board, 5002), 10) as link:
        link.settimeout(patience)
        link.sendall(order[:1].encode() + struct.pack("<I", int(order[1:] or 0)))
        came = b""
        while part := link.recv(65536):
            came += part
    return came.decode("utf-8", "replace")


if __name__ == "__main__":
    for one in sys.argv[2:]:
        print(f"[{one}] {ask(sys.argv[1], one)}", flush=True)
