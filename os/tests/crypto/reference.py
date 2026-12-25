"""То же, что делает драйвер crypto, но на Python и по определению: медленно, зато понятно. С этим сверяются проверки.

  python reference.py > ../modules/cryptocheck/answers.h      сделать ответы для проверки на плате
"""
import os

CURVES = {   # длина числа: p, a, b, начальная точка G, сколько у неё кратных
    32: (0xffffffff00000001000000000000000000000000ffffffffffffffffffffffff, -3, 0x5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b,
         (0x6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296, 0x4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5),
         0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551),
    48: (0xfffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff, -3,
         0xb3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef,
         (0xaa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7,
          0x3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f),
         0xffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973),
}


def multiply(size: int, number: int, point: tuple) -> tuple | None:
    """Точка, взятая number раз: удвоения и сложения."""
    p, a, _, _, _ = CURVES[size]

    def add(u, v):
        if u is None or v is None:
            return u or v
        if u[0] == v[0] and (u[1] + v[1]) % p == 0:
            return None
        slope = (3 * u[0] * u[0] + a) * pow(2 * u[1], -1, p) if u == v else (v[1] - u[1]) * pow(v[0] - u[0], -1, p)
        x = (slope * slope - u[0] - v[0]) % p
        return x, (slope * (u[0] - x) - u[1]) % p
    out = None
    while number:
        if number & 1:
            out = add(out, point)
        point, number = add(point, point), number >> 1
    return out


def on_curve(size: int, point: tuple) -> bool:
    p, a, b, _, _ = CURVES[size]
    return (point[1] ** 2 - point[0] ** 3 - a * point[0] - b) % p == 0


def double(byte: int) -> int:
    return (byte << 1 ^ (0x11b if byte & 0x80 else 0)) & 0xff


def make_box() -> bytes:
    box, p, q = bytearray(256), 1, 1
    while True:
        p ^= double(p)                                                                  # p умножается на 3, q делится на 3
        q ^= q << 1; q ^= q << 2; q ^= q << 4; q &= 0xff
        if q & 0x80:
            q ^= 9
        turned = q
        for shift in range(1, 5):
            turned ^= (q << shift | q >> 8 - shift) & 0xff
        box[p] = turned ^ 0x63
        if p == 1:
            box[0] = 0x63
            return bytes(box)


BOX = make_box()


def expand(key: bytes) -> list:
    words, count, turn = [key[i:i + 4] for i in range(0, len(key), 4)], len(key) // 4, 1
    while len(words) < 4 * (count + 7):
        word = words[-1]
        if len(words) % count == 0:
            word = bytes(BOX[b] for b in word[1:] + word[:1])
            word, turn = bytes((word[0] ^ turn,)) + word[1:], double(turn)
        elif count == 8 and len(words) % 8 == 4:
            word = bytes(BOX[b] for b in word)
        words.append(bytes(a ^ b for a, b in zip(word, words[-count])))
    return [b"".join(words[i:i + 4]) for i in range(0, len(words), 4)]


def block(keys: list, data: bytes) -> bytes:
    state = [a ^ b for a, b in zip(data, keys[0])]
    for number, key in enumerate(keys[1:], 1):
        state = [BOX[state[(i + 4 * (i % 4)) % 16]] for i in range(16)]
        if number < len(keys) - 1:
            for at in range(0, 16, 4):
                column, whole = state[at:at + 4], state[at] ^ state[at + 1] ^ state[at + 2] ^ state[at + 3]
                for i in range(4):
                    state[at + i] = column[i] ^ whole ^ double(column[i] ^ column[(i + 1) % 4])
        state = [a ^ b for a, b in zip(state, key)]
    return bytes(state)


def gcm(seal: bool, key: bytes, nonce: bytes, aad: bytes, data: bytes) -> tuple[bytes, bytes]:
    """Итог и подпись. Подпись считается по шифру, поэтому при расшифровке — по входу."""
    keys = expand(key)
    stream = b"".join(block(keys, nonce + n.to_bytes(4, "big")) for n in range(2, 2 + (len(data) + 15) // 16))
    out = bytes(a ^ b for a, b in zip(data, stream))
    factor = int.from_bytes(block(keys, bytes(16)), "big")
    table = [factor]
    for _ in range(127):
        table.append(table[-1] >> 1 ^ (0xe1 << 120 if table[-1] & 1 else 0))
    total, cipher = 0, out if seal else data
    signed = aad + bytes(-len(aad) % 16) + cipher + bytes(-len(cipher) % 16) + (8 * len(aad)).to_bytes(8, "big") + (8 * len(cipher)).to_bytes(8, "big")
    for at in range(0, len(signed), 16):
        total ^= int.from_bytes(signed[at:at + 16], "big")
        product = 0
        for bit in range(128):
            if total >> 127 - bit & 1:
                product ^= table[bit]
        total = product
    tag = total ^ int.from_bytes(block(keys, nonce + b"\0\0\0\1"), "big")
    return out, tag.to_bytes(16, "big")


def little(size: int, *numbers: int) -> bytes:
    return b"".join(n.to_bytes(size, "little") for n in numbers)


def main() -> None:
    row = lambda data: "{" + ",".join(str(b) for b in data) + "}"  # noqa: E731
    print("// Сделано программой tests/crypto/reference.py. Руками не править.")
    print("struct PointAnswer { unsigned size; unsigned char in[144], out[96]; };\nstatic const PointAnswer points[] = {")
    for size, (_, _, _, start, order) in CURVES.items():
        for number, point in ((1, start), (2, start), (order - 1, start), (int.from_bytes(os.urandom(size), "big") % order, start),
                              (int.from_bytes(os.urandom(size), "big") % order, multiply(size, 0xC0DE, start))):
            print(f"  {{{size}, {row(little(size, number, *point))}, {row(little(size, *multiply(size, number, point)))}}},")
    print("};\nstruct InverseAnswer { unsigned size, prime; unsigned char in[48], out[48]; };\nstatic const InverseAnswer inverses[] = {")
    for size, (prime, _, _, _, order) in CURVES.items():
        for by_prime, modulus in ((1, prime), (0, order)):
            for number in (1, 2, modulus - 1, int.from_bytes(os.urandom(size), "big") % modulus):
                print(f"  {{{size}, {by_prime}, {row(little(size, number))}, {row(little(size, pow(number, -1, modulus)))}}},")
    print("};\nstruct PowerAnswer { unsigned size, exponent; unsigned char in[1024], out[512]; };\nstatic const PowerAnswer powers[] = {")
    for size, exponent in ((128, 3), (256, 65537), (384, 65537), (512, 65537)):
        modulus = int.from_bytes(os.urandom(size), "big") | 1 << 8 * size - 1 | 1
        number = int.from_bytes(os.urandom(size), "big") % modulus
        print(f"  {{{size}, {exponent}, {row(little(size, number, modulus))}, {row(little(size, pow(number, exponent, modulus)))}}},")
    print("};\nstruct RecordAnswer { unsigned key_size, aad_size, size; unsigned char key[32], nonce[12], aad[16], data[80], cipher[80], tag[16]; };\nstatic const RecordAnswer records[] = {")
    for key_size, aad_size, size in ((16, 0, 16), (16, 13, 1), (16, 5, 64), (32, 5, 17), (32, 13, 80), (32, 16, 33)):
        key, nonce, aad, data = (os.urandom(n) for n in (key_size, 12, aad_size, size))
        cipher, tag = gcm(True, key, nonce, aad, data)
        print(f"  {{{key_size}, {aad_size}, {size}, {row(key)}, {row(nonce)}, {row(aad) if aad else '{}'}, {row(data)}, {row(cipher)}, {row(tag)}}},")
    print("};")


if __name__ == "__main__":
    main()
