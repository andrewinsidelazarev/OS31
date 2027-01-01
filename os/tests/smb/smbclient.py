"""Клиент SMB 2.0.2–3.1.1 для проверок. Написан по описаниям Microsoft (MS-SMB2, MS-NLMP), кода у службы не берёт."""
import hashlib
import hmac
import os
import socket
import struct
import sys
import time
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parents[1] / "crypto"))
import reference                                                                        # noqa: E402

NEGOTIATE, SETUP, LOGOFF, TREE, UNTREE, CREATE, CLOSE, FLUSH, READ, WRITE, LOCK, IOCTL, CANCEL, ECHO, LIST, NOTIFY, QUERY, SET = range(18)
PENDING, MORE = 0x103, 0xC0000016
SAME = b"\xFF" * 16
OPEN, NEW, OPEN_IF, OVERWRITE, OVERWRITE_IF = 1, 2, 3, 4, 5
R, W, RW, ALL = 0x120089, 0x120116, 0x12019F, 0x1F01FF
FOLDER, FILE, DELETE_ON_CLOSE = 1, 0x40, 0x1000
NTLM_OID, SPNEGO_OID = bytes.fromhex("060a2b06010401823702020a"), bytes.fromhex("06062b0601050502")
KERBEROS_OID = bytes.fromhex("06092a864886f712010202")


class Status(Exception):
    def __init__(self, code: int, body: bytes = b"") -> None:
        super().__init__(f"{code:08X}")
        self.code, self.body = code, body


def md4(data: bytes) -> bytes:
    """MD4 (RFC 1320): в нынешнем OpenSSL его больше нет."""
    rol = lambda x, n: ((x << n) | (x & 0xFFFFFFFF) >> (32 - n)) & 0xFFFFFFFF            # noqa: E731
    text = data + b"\x80" + bytes((55 - len(data)) % 64) + struct.pack("<Q", len(data) * 8)
    a, b, c, d = 0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476
    for at in range(0, len(text), 64):
        x, old = struct.unpack_from("<16I", text, at), (a, b, c, d)
        for f, k, order, turns in ((lambda b, c, d: b & c | ~b & d, 0, range(16), (3, 7, 11, 19)),
                                   (lambda b, c, d: b & c | b & d | c & d, 0x5A827999, [i // 4 + i % 4 * 4 for i in range(16)], (3, 5, 9, 13)),
                                   (lambda b, c, d: b ^ c ^ d, 0x6ED9EBA1, (0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15), (3, 9, 11, 15))):
            for i, k_ in enumerate(order):
                a, b, c, d = d, rol((a + f(b, c, d) + x[k_] + k) & 0xFFFFFFFF, turns[i % 4]), b, c
        a, b, c, d = ((p + q) & 0xFFFFFFFF for p, q in zip(old, (a, b, c, d)))
    return struct.pack("<4I", a, b, c, d)


assert md4(b"message digest").hex() == "d9130a8164549fe818874806e1c7014b"


def rc4(key: bytes, data: bytes) -> bytes:
    s, j, out = list(range(256)), 0, bytearray()
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) & 255
        s[i], s[j] = s[j], s[i]
    i = j = 0
    for byte in data:
        i = i + 1 & 255
        j = j + s[i] & 255
        s[i], s[j] = s[j], s[i]
        out.append(byte ^ s[s[i] + s[j] & 255])
    return bytes(out)


def cmac(key: bytes, data: bytes) -> bytes:
    keys = reference.expand(key)
    twice = lambda v: (v << 1 ^ (0x87 if v >> 127 else 0)) & (1 << 128) - 1             # noqa: E731
    one = twice(int.from_bytes(reference.block(keys, bytes(16)), "big"))
    count = max(1, (len(data) + 15) // 16)
    last = data[16 * (count - 1):]
    last = int.from_bytes(last, "big") ^ one if len(last) == 16 else int.from_bytes((last + b"\x80").ljust(16, b"\0"), "big") ^ twice(one)
    state = bytes(16)
    for i in range(count - 1):
        state = reference.block(keys, bytes(p ^ q for p, q in zip(state, data[16 * i:])))
    return reference.block(keys, bytes(p ^ q for p, q in zip(state, last.to_bytes(16, "big"))))


assert cmac(bytes.fromhex("2b7e151628aed2a6abf7158809cf4f3c"), bytes.fromhex("6bc1bee22e409f96e93d7e117393172a")).hex() == "070a16b46b4d4144f79bdd9dd04a287c"


def hm(key: bytes, *data: bytes, how: str = "md5") -> bytes:
    return hmac.new(key, b"".join(data), how).digest()


def der(kind: int, *parts: bytes) -> bytes:
    body = b"".join(parts)
    size = bytes((len(body),)) if len(body) < 128 else bytes((0x81, len(body))) if len(body) < 256 else b"\x82" + struct.pack(">H", len(body))
    return bytes((kind,)) + size + body


def fields(data: bytes) -> dict:
    out, at = {}, 0
    while at < len(data):
        kind, size = data[at], data[at + 1]
        at += 2
        if size > 128:
            count = size - 128
            size, at = int.from_bytes(data[at:at + count], "big"), at + count
        out[kind], at = data[at:at + size], at + size
    return out


def wide(text: str) -> bytes:
    return text.encode("utf-16-le", "surrogatepass")


class Smb:
    """Одно соединение. signed: None — подписывать, что положено; True — всё; "require" — всё и требовать того же."""

    def __init__(self, port: int, user: str = "", password: str = "", dialects: tuple = (0x0202, 0x0210, 0x0300, 0x0302, 0x0311), signing: tuple = (0, 1), signed=None,
                 login: bool = True, wrapped: bool = True, domain: str = "ПК", previous: int = 0, exchange: bool = True, kerberos: bool = False, old_hello: bytes | None = None, address: str = "127.0.0.1") -> None:
        self.socket = socket.create_connection((address, port), timeout=30)
        self.user, self.password, self.domain, self.wrapped, self.exchange, self.kerberos = user, password, domain, wrapped, exchange, kerberos
        self.message, self.session, self.tree_id, self.key, self.signed, self.hash = 0, 0, 0, None, signed, bytes(64)
        self.dialects, self.guid, self.credits, self.late, self.answers = dialects, os.urandom(16), 1, {}, []
        self.negotiate(signing, old_hello)
        self.first_hash = self.hash
        if login:
            self.login(previous)

    def close(self) -> None:
        self.socket.close()

    # ---- Сообщения ----

    def raw(self, data: bytes) -> None:
        self.socket.sendall(struct.pack(">I", len(data)) + data)

    def get(self) -> bytes:
        head = self.exactly(4)
        return self.exactly(struct.unpack(">I", head)[0])

    def exactly(self, size: int) -> bytes:
        out = b""
        while len(out) < size:
            part = self.socket.recv(size - len(out))
            if not part:
                raise ConnectionResetError("сервер закрыл соединение")
            out += part
        return out

    def head(self, command: int, flags: int = 0, charge: int = 1, after: int = 0, message: int | None = None, session: int | None = None, tree: int | None = None, credits: int = 64) -> bytes:
        if message is None:
            message, self.message = self.message, self.message + max(charge, 1)
        self.number = message
        return struct.pack("<4sHHIHHIIQIIQ16s", b"\xFESMB", 64, charge, 0, command, credits, flags, after, message, 0xFEFF, self.tree_id if tree is None else tree,
                           self.session if session is None else session, bytes(16))

    def sum(self, data: bytes) -> bytes:
        clean = data[:48] + bytes(16) + data[64:]
        return cmac(self.key, clean) if self.aes else hm(self.key, clean, how="sha256")[:16]

    def seal(self, data: bytes) -> bytes:
        data = data[:16] + struct.pack("<I", struct.unpack_from("<I", data, 16)[0] | 8) + data[20:]
        return data[:48] + self.sum(data) + data[64:]

    def send(self, command: int, body: bytes, sign: bool = False, **more) -> int:
        """Отправить и не ждать; вернёт номер вопроса."""
        data = self.head(command, **more) + body
        self.raw(self.seal(data) if self.key and (self.signed or sign) else data)
        return self.number

    def parse(self, data: bytes) -> tuple:
        status, command, credits, flags, after, message = struct.unpack_from("<IHHIIQ", data, 8)
        assert data[:6] == b"\xFESMB\x40\0" and flags & 1, data[:64].hex()
        self.credits += credits
        this = data[:after] if after else data
        if flags & 8:
            assert self.key and self.sum(this) == this[48:64], "подпись сервера неверна"
        elif self.key and self.signed == "require" and status not in (MORE, 0xC0000203):
            raise AssertionError(f"ответ на команду {command} без подписи")
        return status, command, flags, message, this, data[after:] if after else b""

    def wait(self, message: int) -> tuple[int, bytes]:
        """Ответ на этот вопрос: код и всё сообщение. Обещания пропускаем, чужие ответы откладываем."""
        while message not in self.late:
            rest = self.get()
            while rest:
                status, _, flags, number, this, rest = self.parse(rest)
                if status == PENDING and flags & 2:
                    self.promised = struct.unpack_from("<Q", this, 32)[0]
                    continue
                self.late[number] = status, this
        return self.late.pop(message)

    def ask(self, command: int, body: bytes, good: tuple = (0,), **more) -> bytes:
        """Вопрос и ответ. Вернёт сообщение целиком: смещения в нём — от заголовка."""
        status, data = self.wait(self.send(command, body, **more))
        self.status = status
        if status not in good:
            raise Status(status, data)
        return data

    # ---- Знакомство и вход ----

    def negotiate(self, signing: tuple, old_hello: bytes | None) -> None:
        if old_hello is not None:
            self.raw(b"\xFFSMB\x72" + bytes(27) + b"\0" + struct.pack("<H", len(old_hello)) + old_hello)
            answer = self.get()
            assert answer[:4] == b"\xFESMB"
            self.dialect = struct.unpack_from("<H", answer, 68)[0]
            if self.dialect != 0x02FF:
                self.aes = False
                self.message = 1
                return
            self.message = 1
        body = struct.pack("<HHHHI16s", 36, len(self.dialects), 1, 0, 0x7F, self.guid)
        versions = struct.pack(f"<{len(self.dialects)}H", *self.dialects)
        contexts = []
        if 0x0311 in self.dialects:
            contexts = [(1, struct.pack("<HHH", 1, 32, 1) + os.urandom(32)), (2, struct.pack("<HHH", 2, 2, 1)), (5, wide("os31"))]
            if signing:
                contexts.append((8, struct.pack(f"<H{len(signing)}H", len(signing), *signing)))
            at = (64 + 36 + len(versions) + 7) // 8 * 8
            tail = b""
            for kind, data in contexts:
                tail = tail.ljust((len(tail) + 7) // 8 * 8, b"\0") + struct.pack("<HHI", kind, len(data), 0) + data
            body += struct.pack("<IHH", at, len(contexts), 0) + versions
            body = body.ljust(at - 64, b"\0") + tail
        else:
            body += bytes(8) + versions
        sent = self.head(NEGOTIATE) + body
        self.raw(sent)
        answer = self.get()
        status, *_ = self.parse(answer)
        if status:
            raise Status(status)
        b = answer[64:]
        self.mode, self.dialect, count = struct.unpack_from("<HHH", b, 2)
        self.server, self.abilities, self.most, self.max_read, self.max_write, self.time = struct.unpack_from("<16sIIIIQ", b, 8)
        self.aes = self.dialect >= 0x0300
        at, size = struct.unpack_from("<HH", b, 56)
        assert SPNEGO_OID in answer[at:at + size] and NTLM_OID in answer[at:at + size]
        self.contexts = {}
        if self.dialect == 0x0311:
            at = struct.unpack_from("<I", b, 60)[0]
            for _ in range(count):
                assert at % 8 == 0
                kind, size = struct.unpack_from("<HH", answer, at)
                self.contexts[kind] = answer[at + 8:at + 8 + size]
                at = (at + 8 + size + 7) // 8 * 8
            assert self.contexts[1][:6] == struct.pack("<HHH", 1, 32, 1)
            if 8 in self.contexts:
                self.aes = self.contexts[8] == b"\1\0\1\0"
            for part in (sent, answer):
                self.hash = hashlib.sha512(self.hash + part).digest()

    def setup(self, token: bytes, previous: int = 0) -> tuple[int, bytes]:
        body = struct.pack("<HBBIIHHQ", 25, 0, 3 if self.signed == "require" else 1, 0, 0, 88, len(token), previous) + token
        sent = self.head(SETUP) + body
        fresh = self.key is None
        if fresh and self.dialect == 0x0311:
            self.hash = hashlib.sha512(self.hash + sent).digest()
        self.raw(sent if fresh or not self.signed else self.seal(sent))
        answer = self.get()
        status, session = struct.unpack_from("<I", answer, 8)[0], struct.unpack_from("<Q", answer, 40)[0]
        self.session = session
        if fresh and self.dialect == 0x0311 and status == MORE:
            self.hash = hashlib.sha512(self.hash + answer).digest()
        at, size = struct.unpack_from("<HH", answer, 68)
        self.last_answer = answer
        return status, answer[at:at + size] if status in (0, MORE) else b""

    def login(self, previous: int = 0, spoil: str = "") -> None:
        if self.key is None:
            self.session, self.hash = 0, self.first_hash                                # каждая попытка — новый сеанс
        ways = der(0x30, *([KERBEROS_OID] if self.kerberos else []), NTLM_OID)
        flags = 0x62898235 | (0x40000000 if self.exchange else 0)
        flags = flags if self.exchange else flags & ~0x40000000
        first = b"NTLMSSP\0" + struct.pack("<II", 1, flags) + bytes(16) + b"\x0A\0\0\0\0\0\0\x0F"
        if self.kerberos:
            status, answer = self.setup(der(0x60, SPNEGO_OID, der(0xA0, der(0x30, der(0xA0, ways), der(0xA2, der(4, b"not for you"))))))
            assert status == MORE and 0xA2 not in fields(fields(fields(answer)[0xA1])[0x30])
            token = der(0xA1, der(0x30, der(0xA2, der(4, first))))
        else:
            token = der(0x60, SPNEGO_OID, der(0xA0, der(0x30, der(0xA0, ways), der(0xA2, der(4, first))))) if self.wrapped else first
        status, answer = self.setup(token)
        if status != MORE:
            raise Status(status)
        second = fields(fields(fields(fields(answer)[0xA1])[0x30])[0xA2])[4] if self.wrapped else answer
        assert second[:12] == b"NTLMSSP\0\2\0\0\0"
        challenge = second[24:32]
        size, _, at = struct.unpack_from("<HHI", second, 40)
        about, info = second[at:at + size], b""
        stamp = struct.pack("<Q", int(time.time() + 11644473600) * 10**7)
        has_time = False
        while about[:2] != b"\0\0":
            kind, size = struct.unpack_from("<HH", about)
            has_time |= kind == 7
            if kind == 7:
                stamp = about[4:12]
            info += about[:4 + size]
            about = about[4 + size:]
        self.about = info
        signed = has_time and spoil != "no mic"
        info += (struct.pack("<HHI", 6, 4, 2) if signed else b"") + bytes(4)
        secret = hm(md4(wide(self.password)), wide(self.user.upper()), wide(self.domain))
        blob = b"\1\1" + bytes(6) + stamp + os.urandom(8) + bytes(4) + info + bytes(4)
        proof = hm(secret, challenge, blob)
        key = hm(secret, proof)
        fresh = os.urandom(16)
        secret_key = rc4(key, fresh) if self.exchange else b""
        parts = [bytes(24), proof + blob, wide(self.domain), wide(self.user), wide("ПК"), secret_key]
        third, at = b"NTLMSSP\0" + struct.pack("<I", 3), 88
        for part in parts:
            third += struct.pack("<HHI", len(part), len(part), at)
            at += len(part)
        third += struct.pack("<I", flags) + b"\x0A\0\0\0\0\0\0\x0F" + bytes(16) + b"".join(parts)
        session_key = fresh if self.exchange else key
        if signed:
            third = third[:72] + hm(session_key, first, second, third) + third[88:]
        if spoil == "mic":
            third = third[:72] + bytes(16) + third[88:]
        if spoil == "proof":
            at = struct.unpack_from("<I", third, 24)[0]
            third = third[:at] + bytes((third[at] ^ 1,)) + third[at + 1:]
        if spoil == "v1":
            third = third[:20] + struct.pack("<HHI", 24, 24, struct.unpack_from("<I", third, 24)[0]) + third[28:]
        mic = lambda way: self.list_mic(session_key, flags, ways, way)                  # noqa: E731
        ours = mic("client-to-server") if spoil != "list" else bytes(16)
        token = der(0xA1, der(0x30, der(0xA0, b"\x0A\1\1"), der(0xA2, der(4, third)), der(0xA3, der(4, ours)))) if self.wrapped else third
        old_key = self.key
        status, answer = self.setup(token, previous)
        if status:
            raise Status(status)
        if self.wrapped:
            last = fields(fields(fields(answer)[0xA1])[0x30])
            assert last[0xA0] == b"\x0A\1\0" and fields(last[0xA3])[4] == mic("server-to-client")
        if old_key is None:
            derive = lambda label, context: hm(session_key, b"\0\0\0\1" + label + b"\0" + context + b"\0\0\0\x80", how="sha256")[:16]   # noqa: E731
            self.key = session_key if self.dialect <= 0x0210 else derive(b"SMBSigningKey\0", self.hash) if self.dialect == 0x0311 else derive(b"SMB2AESCMAC\0", b"SmbSign\0")
        final_signed = struct.unpack_from("<I", self.last_answer, 16)[0] & 8
        if final_signed:
            assert self.sum(self.last_answer) == self.last_answer[48:64], "последний ответ входа подписан неверно"
        assert final_signed or self.dialect < 0x0300 and self.signed != "require"

    @staticmethod
    def list_mic(key: bytes, flags: int, ways: bytes, way: str) -> bytes:
        magic = lambda what: hashlib.md5(key + f"session key to {way} {what} key magic constant\0".encode()).digest()   # noqa: E731
        sum_ = hm(magic("signing"), bytes(4), ways)[:8]
        return b"\1\0\0\0" + (rc4(magic("sealing"), sum_) if flags & 0x40000000 else sum_) + bytes(4)

    # ---- Команды ----

    def tree(self, share: str) -> "Smb":
        path = wide(rf"\\127.0.0.1\{share}")
        answer = self.ask(TREE, struct.pack("<HHHH", 9, 0, 72, len(path)) + path, tree=0)
        self.tree_id = struct.unpack_from("<I", answer, 36)[0]
        self.kind, _, self.tree_access = answer[66], None, struct.unpack_from("<I", answer, 76)[0]
        return self

    @staticmethod
    def create_body(name: str, access: int = R, disposition: int = OPEN, options: int = 0, share: int = 7, attributes: int = 0, contexts: tuple = ()) -> bytes:
        name = wide(name)
        tail = name.ljust((len(name) + 7) // 8 * 8, b"\0") if contexts else name or b"\0"
        blob = b""
        for i, (kind, data) in enumerate(contexts):
            one = struct.pack("<HHHHI4s4x", 16, 4, 0, 24, len(data), kind) + data
            step = 0 if i == len(contexts) - 1 else (4 + len(one) + 7) // 8 * 8
            blob += (struct.pack("<I", step) + one).ljust(step, b"\0")
        return struct.pack("<HBBIQQIIIIIHHII", 57, 0, 0, 2, 0, 0, access, attributes, share, disposition, options, 120, len(name),
                           120 + len(tail) if contexts else 0, len(blob)) + tail + blob

    def create(self, name: str, *args, **more) -> bytes:
        """Открыть; вернёт номер файла. Остальное — в self.made."""
        answer = self.ask(CREATE, self.create_body(name, *args, **more))
        action, created, _, written, _, room, size, attributes = struct.unpack_from("<IQQQQQQI", answer, 68)
        at, length = struct.unpack_from("<II", answer, 64 + 80)
        self.made = {"action": action, "size": size, "room": room, "attributes": attributes, "written": written // 10**7 - 11644473600}
        self.extra, blob = {}, answer[at:at + length] if at else b""
        while blob:
            step, name_at, _, _, data_at, data_size = struct.unpack_from("<IHHHHI", blob)
            self.extra[blob[name_at:name_at + 4]] = blob[data_at:data_at + data_size]
            blob = blob[step:] if step else b""
        return answer[64 + 64:64 + 80]

    def end(self, file: bytes, flags: int = 0) -> dict:
        answer = self.ask(CLOSE, struct.pack("<HHI16s", 24, flags, 0, file))
        _, _, written, _, room, size, attributes = struct.unpack_from("<QQQQQQI", answer, 72)
        return {"size": size, "room": room, "attributes": attributes, "written": written // 10**7 - 11644473600}

    def read(self, file: bytes, at: int, size: int, least: int = 0, **more) -> bytes:
        answer = self.ask(READ, struct.pack("<HBBIQ16sIIIHHB", 49, 0x50, 0, size, at, file, least, 0, 0, 0, 0, 0), good=(0, 0x80000005), charge=max(1, (size + 65535) // 65536), **more)
        start, length = answer[66], struct.unpack_from("<I", answer, 68)[0]
        assert len(answer) - start >= length
        return answer[start:start + length]

    def write(self, file: bytes, at: int, data: bytes, **more) -> None:
        answer = self.ask(WRITE, struct.pack("<HHIQ16sIIHHI", 49, 112, len(data), at, file, 0, 0, 0, 0, 0) + data, charge=max(1, (len(data) + 65535) // 65536), **more)
        assert struct.unpack_from("<I", answer, 68)[0] == len(data)

    def flush(self, file: bytes) -> None:
        self.ask(FLUSH, struct.pack("<HHI16s", 24, 0, 0, file))

    def query(self, file: bytes, kind: int, class_: int, room: int = 65536, good: tuple = (0,)) -> bytes:
        answer = self.ask(QUERY, struct.pack("<HBBIHHIII16s", 41, kind, class_, room, 0, 0, 0, 0, 0, file) + b"\0", good=good)
        at, size = struct.unpack_from("<HI", answer, 66)
        return answer[at:at + size]

    def set(self, file: bytes, class_: int, data: bytes, kind: int = 1) -> None:
        self.ask(SET, struct.pack("<HBBIHHI16s", 33, kind, class_, len(data), 96, 0, 0, file) + data)

    def rename(self, file: bytes, name: str, replace: bool = False) -> None:
        self.set(file, 10, struct.pack("<B7xQI", replace, 0, len(wide(name))) + wide(name))

    def list_some(self, file: bytes, mask: str = "*", class_: int = 37, flags: int = 0, room: int = 65536) -> list:
        name = wide(mask)
        answer = self.ask(LIST, struct.pack("<HBBI16sHHI", 33, class_, flags, 0, file, 96, len(name), room) + (name or b"\0"), charge=max(1, (room + 65535) // 65536))
        at, size = struct.unpack_from("<HI", answer, 66)
        data, out = answer[at:at + size], []
        assert size <= room
        name_at, number_at = {1: (64, 0), 2: (68, 0), 3: (94, 0), 12: (12, 0), 37: (104, 96), 38: (80, 72)}[class_]
        while True:
            step = struct.unpack_from("<I", data)[0]
            length = struct.unpack_from("<I", data, 8 if class_ == 12 else 60)[0]
            entry = {"name": data[name_at:name_at + length].decode("utf-16-le")}
            if class_ != 12:
                _, _, written, _, size, room_, attributes = struct.unpack_from("<QQQQQQI", data, 8)
                entry |= {"size": size, "attributes": attributes, "written": written // 10**7 - 11644473600, "room": room_}
            if number_at:
                entry["number"] = struct.unpack_from("<Q", data, number_at)[0]
            out.append(entry)
            if not step:
                return out
            assert step % 8 == 0
            data = data[step:]

    def list(self, folder: str, mask: str = "*", class_: int = 37, room: int = 65536) -> dict:
        file, out = self.create(folder, R, OPEN, FOLDER), []
        try:
            while True:
                out += self.list_some(file, mask, class_, room=room)
        except Status as status:
            if status.code != (0x80000006 if out else 0xC000000F):
                raise
        finally:
            self.end(file)
        return {entry["name"]: entry for entry in out if entry["name"] not in (".", "..")}

    def get_file(self, name: str, step: int = 262144) -> bytes:
        file = self.create(name, R, OPEN, FILE)
        out = b""
        while len(out) < self.made["size"]:
            out += self.read(file, len(out), step)
        self.end(file)
        return out

    def put_file(self, name: str, data: bytes, step: int = 262144, disposition: int = OVERWRITE_IF, announce: bool = False) -> None:
        file = self.create(name, RW, disposition, FILE)
        if announce:
            self.set(file, 20, struct.pack("<Q", len(data)))
        for at in range(0, len(data), step):
            self.write(file, at, data[at:at + step])
        self.end(file)

    def remove(self, name: str, options: int = 0) -> None:
        file = self.create(name, 0x110080, OPEN, options)
        try:
            self.set(file, 13, b"\1")
        finally:
            self.end(file)

    def ioctl(self, code: int, data: bytes = b"", file: bytes = SAME, room: int = 65536, **more) -> bytes:
        answer = self.ask(IOCTL, struct.pack("<HHI16sIIIIIIII", 57, 0, code, file, 120, len(data), 0, 0, 0, room, 1, 0) + (data or b"\0"), **more)
        at, size = struct.unpack_from("<II", answer, 64 + 32)
        return answer[at:at + size]

    def notify(self, file: bytes, deep: bool = False, room: int = 4096, filter_: int = 0x17) -> int:
        """Спросить о переменах; ответ — через events(номер)."""
        number = self.send(NOTIFY, struct.pack("<HHI16sII", 32, deep, room, file, filter_, 0))
        return number

    def events(self, number: int) -> list:
        status, answer = self.wait(number)
        if status:
            raise Status(status)
        at, size = struct.unpack_from("<HI", answer, 66)
        data, out = answer[at:at + size], []
        while True:
            step, action, length = struct.unpack_from("<III", data)
            out.append((action, data[12:12 + length].decode("utf-16-le")))
            if not step:
                return out
            data = data[step:]

    def lock(self, file: bytes, *places: tuple, **more) -> int:
        body = struct.pack("<HHI16s", 48, len(places), 0, file) + b"".join(struct.pack("<QQII", *place, 0) for place in places)
        return self.send(LOCK, body, **more)

    def compound(self, *commands: tuple, related: bool = True, sign: bool = False) -> list:
        """Пачка: (команда, тело) …; вернёт ответы (код, сообщение) по порядку."""
        whole, numbers = b"", []
        for i, (command, body) in enumerate(commands):
            size = (64 + len(body) + 7) // 8 * 8
            last = i == len(commands) - 1
            head = self.head(command, flags=4 if related and i else 0, after=0 if last else size, **({"session": 2**64 - 1, "tree": 2**32 - 1} if related and i else {}))
            one = (head + body).ljust(0 if last else size, b"\0")
            whole += self.seal(one) if sign or self.signed else one
            numbers.append(self.number)
        self.raw(whole)
        return [self.wait(number) for number in numbers]
