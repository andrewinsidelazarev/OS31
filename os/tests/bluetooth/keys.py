"""Счёт при сопряжении LE — по определениям стандарта (Core Specification, том 3, часть H). Проверяется его же примерами.

Числа здесь — как в стандарте: старшим байтом вперёд. В эфир они уходят младшим вперёд; переворачивает тот, кто посылает.
"""
import sys
from pathlib import Path

sys.path[:0] = [str(Path(__file__).resolve().parents[1] / "crypto"), str(Path(__file__).resolve().parents[1] / "smb")]
import reference                                                                        # noqa: E402
from smbclient import cmac                                                              # noqa: E402

H = bytes.fromhex


def cipher(key: bytes, data: bytes) -> bytes:
    return reference.block(reference.expand(key), data)


def mix(a: bytes, b: bytes) -> bytes:
    return bytes(x ^ y for x, y in zip(a, b))


def c1(key: bytes, number: bytes, request: bytes, response: bytes, iat: int, rat: int, ia: bytes, ra: bytes) -> bytes:
    return cipher(key, mix(cipher(key, mix(number, response + request + bytes((rat, iat)))), bytes(4) + ia + ra))


def s1(key: bytes, first: bytes, second: bytes) -> bytes:
    return cipher(key, first[8:] + second[8:])


def ah(key: bytes, number: bytes) -> bytes:
    return cipher(key, bytes(13) + number)[13:]


def f4(u: bytes, v: bytes, x: bytes, z: int) -> bytes:
    return cmac(x, u + v + bytes((z,)))


def f5(shared: bytes, n1: bytes, n2: bytes, a1: bytes, a2: bytes) -> tuple[bytes, bytes]:
    root = cmac(H("6C888391AAF5A53860370BDB5A6083BE"), shared)
    return tuple(cmac(root, bytes((i,)) + b"btle" + n1 + n2 + a1 + a2 + b"\1\0") for i in (0, 1))


def f6(key: bytes, n1: bytes, n2: bytes, r: bytes, able: bytes, a1: bytes, a2: bytes) -> bytes:
    return cmac(key, n1 + n2 + r + able + a1 + a2)


def g2(u: bytes, v: bytes, x: bytes, y: bytes) -> int:
    return int.from_bytes(cmac(x, u + v + y)[12:], "big")


# Примеры из стандарта: 2.2.3, 2.2.4 и приложение D.
U, V = H("20b003d2f297be2c5e2c83a7e9f9a5b9eff49111acf4fddbcc0301480e359de6"), H("55188b3d32f6bb9a900afcfbeed4e72a59cb9ac2f19d7cfb6b4fdd49f47fc5fd")
N1, N2, A1, A2 = H("d5cb8454d177733effffb2ec712baeab"), H("a6e8e7cc25a75f6e216583f7ff3dc4cf"), H("00561237" "37bfce"), H("00a713702dcfc1")
W = H("ec0234a357c8ad05341010a60a397d9b99796b13b4f866f1868d34f373bfa698")
assert c1(bytes(16), H("5783D52156AD6F0E6388274EC6702EE0"), H("07071000000101"), H("05000800000302"), 1, 0, H("A1A2A3A4A5A6"), H("B1B2B3B4B5B6")).hex() == "1e1e3fef878988ead2a74dc5bef13b86"
assert s1(bytes(16), H("000F0E0D0C0B0A091122334455667788"), H("010203040506070899AABBCCDDEEFF00")).hex() == "9a1fe1f0e8b0f49b5b4216ae796da062"
assert f4(U, V, N1, 0).hex() == "f2c916f107a9bd1cf1eda1bea974872d"
assert [one.hex() for one in f5(W, N1, N2, A1, A2)] == ["2965f176a1084a02fd3f6a20ce636e20", "6986791169d7cd23980522b594750a38"]
assert f6(H("2965f176a1084a02fd3f6a20ce636e20"), N1, N2, H("12a3343bb453bb5408da42d20c2d0fc8"), H("010102"), A1, A2).hex() == "e3c473989cd0e8c5d26c0b09da958f61"
assert g2(U, V, N1, N2) == 0x2f9ed5ba
assert ah(H("ec0234a357c8ad05341010a60a397d9b"), H("708194")).hex() == "0dfbaa"
