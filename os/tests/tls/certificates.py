"""Сертификаты для проверок службы tls: свой центр, а за ним хорошие и негодные сертификаты серверов.

Делает их openssl (идёт вместе с Git) один раз и складывает в кэш: ключей в проекте нет. Имя — good, expired … — это
папка с cert.pem (сам сертификат и промежуточный) и key.pem.
"""
import hashlib
import os
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
CACHE = Path(os.environ.get("OS_BENCH_DIR", r"E:\zx\cache\tmp\s31os\host"))
NOW = 1798000000                                        # «сейчас» в проверках: 23 декабря 2026 года

EC, EC384, RSA, WEAK = ("ec", "-pkeyopt", "ec_paramgen_curve:P-256"), ("ec", "-pkeyopt", "ec_paramgen_curve:P-384"), ("rsa:2048",), ("rsa:1024",)
LEAF = "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\n"
CENTER = "basicConstraints=critical,CA:TRUE\nkeyUsage=keyCertSign,cRLSign\n"
SHOP = "subjectAltName=DNS:shop.org,DNS:*.shop.org,IP:10.0.0.5\n"
LONG = ("20200101000000Z", "20491231000000Z")
KINDS = {                                               # имя: (кто подписал, ключ, имя владельца, расширения, срок, хеш)
    "root": (None, EC, "Test Root", CENTER, LONG, "sha256"),
    "other-root": (None, RSA, "Other Root", CENTER, LONG, "sha256"),
    "middle": ("root", EC384, "Test Middle", CENTER, LONG, "sha384"),
    "good": ("middle", EC, "shop.org", LEAF + SHOP, LONG, "sha384"),
    "rsa": ("other-root", RSA, "shop.org", LEAF + SHOP, LONG, "sha256"),
    "expired": ("middle", EC, "shop.org", LEAF + SHOP, ("20200101000000Z", "20260101000000Z"), "sha256"),
    "early": ("middle", EC, "shop.org", LEAF + SHOP, ("20300101000000Z", "20491231000000Z"), "sha256"),
    "other-name": ("middle", EC, "other.org", LEAF + "subjectAltName=DNS:other.org,IP:10.0.0.6\n", LONG, "sha256"),
    "client-only": ("middle", EC, "shop.org", LEAF.replace("serverAuth", "clientAuth") + SHOP, LONG, "sha256"),
    "weak": ("middle", WEAK, "shop.org", LEAF + SHOP, LONG, "sha256"),
    "old-hash": ("middle", EC, "shop.org", LEAF + SHOP, LONG, "sha1"),
    "from-leaf": ("good", EC, "shop.org", LEAF + SHOP, LONG, "sha256"),          # подписал тот, кому подписывать не разрешено
    "own": (None, EC, "Мой роутер", LEAF, LONG, "sha256"),                        # самодельный, без имени сервера внутри
    "own-expired": (None, EC, "\x1b[31mred", LEAF, ("20200101000000Z", "20210101000000Z"), "sha256"),
}


def tool() -> str:
    for path in (shutil.which("openssl"), r"C:\Program Files\Git\mingw64\bin\openssl.exe"):
        if path and Path(path).is_file():
            return path
    raise RuntimeError("нет openssl: он идёт вместе с Git для Windows")


def folder() -> Path:
    ready = CACHE / "made" / ("certificates_" + hashlib.sha256(Path(__file__).read_bytes()).hexdigest()[:16])
    if ready.is_dir():
        return ready
    stage = ready.with_name(f"{ready.name}_{os.getpid()}")
    stage.mkdir(parents=True)
    (stage / "empty.cnf").write_text("[req]\ndistinguished_name=dn\nutf8=yes\nstring_mask=utf8only\n[dn]\n", encoding="utf-8")

    def openssl(*words: str) -> None:
        run = subprocess.run([tool(), *words], capture_output=True, cwd=stage, env=dict(os.environ, OPENSSL_CONF="empty.cnf"))
        if run.returncode:
            raise RuntimeError(run.stderr.decode("utf-8", "replace"))

    for name, (center, key, owner, extensions, (start, end), digest) in KINDS.items():
        (stage / name).mkdir()
        (stage / name / "own.cnf").write_text(
            f"[req]\ndistinguished_name=dn\nprompt=no\nutf8=yes\nstring_mask=utf8only\n[dn]\nCN={owner}\n[ca]\ndefault_ca=ca_default\n[ca_default]\ndatabase={name}/index\n"
            f"rand_serial=yes\nnew_certs_dir={name}\npolicy=any\nunique_subject=no\nemail_in_dn=no\n[any]\nCN=supplied\n[ext]\n{extensions}", encoding="utf-8", newline="\n")
        (stage / name / "index").write_text("")
        openssl("req", "-new", "-newkey", *key, "-nodes", "-keyout", f"{name}/key.pem", "-out", f"{name}/ask.pem", "-config", f"{name}/own.cnf", "-sha256")
        signer = center or name
        openssl("ca", "-batch", "-notext", "-utf8", "-config", f"{name}/own.cnf", "-extensions", "ext", "-in", f"{name}/ask.pem", "-out", f"{name}/one.pem", "-startdate", start, "-enddate", end,
                "-md", digest, "-keyfile", f"{signer}/key.pem", *(["-cert", f"{center}/one.pem"] if center else ["-selfsign"]))
        chain, up = [], name
        while up:                                       # корень серверы не показывают
            if KINDS[up][0] or up == name:
                chain.append((stage / up / "one.pem").read_text(encoding="utf-8"))
            up = KINDS[up][0]
        (stage / name / "cert.pem").write_text("".join(chain), encoding="utf-8", newline="\n")
    try:
        stage.replace(ready)
    except OSError:                                     # такие же успел сделать соседний процесс
        if not ready.is_dir():
            raise
    return ready


def pem(name: str) -> bytes:
    return (folder() / name / "one.pem").read_bytes().replace(b"\r\n", b"\n")


if __name__ == "__main__":
    print(folder())
