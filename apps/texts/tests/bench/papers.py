"""Документы для проверок: маленькие RTF, DOCX и картинки, собранные здесь же — видно, что в них есть."""
import html
import io
import re
import struct
import zipfile
import zlib

W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
LINKS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PICTURE = f'''<w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
<wp:extent cx="4572000" cy="2286000"/><wp:docPr id="1" name="1"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
<a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
<pic:nvPicPr><pic:cNvPr id="1" name="1"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId9" xmlns:r="{LINKS}"/></pic:blipFill>
<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="4572000" cy="2286000"/></a:xfrm></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>'''


def rtf(body: str) -> bytes:
    """RTF с одним шрифтом; русские буквы — кодами \\u, как их пишет Word."""
    signs = "".join(sign if ord(sign) < 128 else f"\\u{ord(sign)}?" for sign in body)
    return ("{\\rtf1\\ansi\\ansicpg1251{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\froman Georgia;}}\\f0\\fs24 " + signs + "}").encode()


def png(wide: int, high: int, color: tuple[int, int, int]) -> bytes:
    """Одноцветная картинка."""
    def part(name: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))
    rows = (b"\0" + bytes(color) * wide) * high
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", wide, high, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b"")


def docx(body: str, header: str = "", picture: tuple[str, bytes] | None = None) -> bytes:
    """DOCX: header — слова над каждой страницей, picture — имя и байты картинки для PICTURE."""
    links, types, more = "", "", {}
    if header:
        links += f'<Relationship Id="rId8" Type="{LINKS}/header" Target="header1.xml"/>'
        types += '<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>'
        more["word/header1.xml"] = f"<w:hdr {W}><w:p><w:r><w:t>{header}</w:t></w:r></w:p></w:hdr>"
        body += f'<w:sectPr><w:headerReference w:type="default" r:id="rId8" xmlns:r="{LINKS}"/></w:sectPr>'
    if picture:
        links += f'<Relationship Id="rId9" Type="{LINKS}/image" Target="media/{picture[0]}"/>'
        more[f"word/media/{picture[0]}"] = picture[1]
    kinds = "".join(f'<Default Extension="{tail}" ContentType="{kind}"/>' for tail, kind in (("rels", "application/vnd.openxmlformats-package.relationships+xml"), ("xml", "application/xml"), ("png", "image/png"), ("wmf", "image/x-wmf")))
    parts = {
        "[Content_Types].xml": f'<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">{kinds}<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>{types}</Types>',
        "_rels/.rels": f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{LINKS}/officeDocument" Target="word/document.xml"/></Relationships>',
        "word/document.xml": f"<w:document {W}><w:body>{body}</w:body></w:document>",
        "word/_rels/document.xml.rels": f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{links}</Relationships>',
        **more,
    }
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as pack:
        for name, data in parts.items():
            pack.writestr(name, data)
    return out.getvalue()


def sheet(text: str) -> bytes:
    """Документ с обычными словами, без оформления: Liberation Serif, 12 пунктов, лист A4 с полями по 2,5 см."""
    look = '<w:rPr><w:rFonts w:ascii="Liberation Serif" w:hAnsi="Liberation Serif" w:cs="Liberation Serif"/><w:sz w:val="24"/></w:rPr>'
    safe = lambda line: line.replace("&", "&amp;").replace("<", "&lt;")                 # noqa: E731
    lines = (f'<w:p><w:pPr>{look}</w:pPr>' + (f'<w:r>{look}<w:t xml:space="preserve">{safe(line)}</w:t></w:r>' if line else "") + "</w:p>" for line in text.split("\n"))
    page = '<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1417" w:right="1417" w:bottom="1417" w:left="1417" w:header="708" w:footer="708"/></w:sectPr>'
    return docx("".join(lines) + page)


def lines(data: bytes) -> str:
    """Слова документа DOCX: абзац — строка."""
    body = re.sub(r"<w:p(?: [^>]*)?/>", "<w:p></w:p>", text(data))
    found = ("".join(re.findall(r"<w:t(?: [^>]*)?>([^<]*)</w:t>", part)) for part in re.findall(r"<w:p(?: [^>]*)?>(.*?)</w:p>", body, re.S))
    return html.unescape("\n".join(found))


def unpack(data: bytes) -> zipfile.ZipFile:
    pack = zipfile.ZipFile(io.BytesIO(data))
    assert pack.testzip() is None
    return pack


def text(data: bytes) -> str:
    """Главная часть DOCX, как она записана."""
    return unpack(data).read("word/document.xml").decode()


def compound(name: str) -> bytes:
    """Начало старого файла Office (.doc или закрытый паролем .docx): заголовок и каталог с одним именем."""
    head = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + bytes(16) + struct.pack("<HHHHH", 0x3E, 3, 0xFFFE, 9, 6) + bytes(6) + struct.pack("<IIIIIIIII", 0, 1, 1, 0, 4096, 0xFFFFFFFE, 0, 0xFFFFFFFE, 0) + struct.pack("<I", 0) + b"\xff" * 432
    table = struct.pack("<II", 0xFFFFFFFD, 0xFFFFFFFE) + b"\xff" * 504
    def entry(title: str, kind: int) -> bytes:
        wide = title.encode("utf-16le") + b"\0\0"
        return wide.ljust(64, b"\0") + struct.pack("<HBB", len(wide), kind, 1) + b"\xff" * 12 + bytes(48)
    return head + table + entry("Root Entry", 5) + entry(name, 2) + bytes(256)
