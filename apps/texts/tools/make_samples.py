"""Образцы RTF и DOCX для проверки: делает их LibreOffice, а не наша программа.

Один и тот же документ LibreOffice записывает в RTF, DOCX и TXT. Наш читатель должен увидеть в них то, что в них есть.
Запуск — своим Python от LibreOffice: "C:\\Program Files\\LibreOffice\\program\\python.exe" tools/make_samples.py <папка>
"""
import os
import subprocess
import sys
import time
from pathlib import Path

import uno
from com.sun.star.awt import Size
from com.sun.star.awt.FontSlant import ITALIC
from com.sun.star.beans import PropertyValue
from com.sun.star.style.BreakType import PAGE_BEFORE
from com.sun.star.style.ParagraphAdjust import BLOCK, CENTER, RIGHT
from com.sun.star.text.ControlCharacter import LINE_BREAK, PARAGRAPH_BREAK
from com.sun.star.text.TextContentAnchorType import AS_CHARACTER

OUT = Path(sys.argv[1]).resolve()
PIPE = "office_samples"


def prop(name, value):
    it = PropertyValue()
    it.Name, it.Value = name, value
    return it


def office():
    """Своя копия LibreOffice, со своей папкой настроек: открытые окна пользователя она не трогает."""
    home = (OUT / "profile").as_uri()
    process = subprocess.Popen([r"C:\Program Files\LibreOffice\program\soffice.exe", "--headless", "--norestore", "--nologo", f"-env:UserInstallation={home}", f"--accept=pipe,name={PIPE};urp;"])
    local = uno.getComponentContext()
    resolver = local.ServiceManager.createInstanceWithContext("com.sun.star.bridge.UnoUrlResolver", local)
    for _ in range(100):
        try:
            context = resolver.resolve(f"uno:pipe,name={PIPE};urp;StarOffice.ComponentContext")
            return process, context.ServiceManager.createInstanceWithContext("com.sun.star.frame.Desktop", context)
        except Exception:
            time.sleep(0.3)
    raise SystemExit("LibreOffice не отозвался")


def fill(doc, picture: Path):
    text = doc.Text
    cursor = text.createTextCursor()

    def write(words, **how):
        for name in ("CharFontName", "CharHeight", "CharWeight", "CharPosture", "CharUnderline", "CharStrikeout", "CharColor", "CharBackColor", "CharEscapement", "CharEscapementHeight"):
            cursor.setPropertyToDefault(name)
        for name, value in how.items():
            cursor.setPropertyValue(name, value)
        text.insertString(cursor, words, False)

    def end(**how):
        for name, value in how.items():
            cursor.setPropertyValue(name, value)
        text.insertControlCharacter(cursor, PARAGRAPH_BREAK, False)
        for name in ("ParaAdjust", "ParaLeftMargin", "ParaRightMargin", "ParaFirstLineIndent", "ParaTopMargin", "ParaBottomMargin", "ParaLineSpacing", "NumberingRules", "BreakType"):
            cursor.setPropertyToDefault(name)
        cursor.setPropertyValue("ParaStyleName", "Standard")

    write("Отчёт о поездке", CharHeight=20.0, CharWeight=150.0, CharFontName="Liberation Sans", CharColor=0x1F3864)
    end(ParaStyleName="Heading 1", ParaAdjust=CENTER, ParaBottomMargin=400)
    write("Обычный текст, ")
    write("жирный", CharWeight=150.0)
    write(" и ")
    write("курсив", CharPosture=ITALIC)
    write(", ")
    write("подчёркнутый", CharUnderline=1)
    write(", ")
    write("вычеркнутый", CharStrikeout=1)
    write(", H")
    write("2", CharEscapement=-33, CharEscapementHeight=58)
    write("O и м")
    write("2", CharEscapement=33, CharEscapementHeight=58)
    write(". ")
    write("Красный", CharColor=0xC00000)
    write(" и ")
    write("маркером", CharBackColor=0xFFFF00)
    write(". ")
    write("Ссылка")
    write(" в конце.")
    end(ParaAdjust=BLOCK, ParaFirstLineIndent=1250)
    write("Ελληνικά, čeština, français, 中文, 😀 — «кавычки» и тире.")
    end(ParaLeftMargin=1000, ParaRightMargin=500, ParaTopMargin=200)
    write("Табуляция:\tпосле неё, а здесь")
    text.insertControlCharacter(cursor, LINE_BREAK, False)
    write("новая строка.")
    end(ParaAdjust=RIGHT)
    rules = doc.createInstance("com.sun.star.text.NumberingRules")
    for level, (kind, suffix) in enumerate([(4, "."), (1, ")"), (2, ".")]):
        uno.invoke(rules, "replaceByIndex", (level, uno.Any("[]com.sun.star.beans.PropertyValue", tuple(prop(*pair) for pair in [
            ("NumberingType", kind), ("Suffix", suffix), ("Prefix", ""), ("StartWith", 1), ("PositionAndSpaceMode", 1), ("IndentAt", 1270 * (level + 1)), ("FirstLineIndent", -635), ("LabelFollowedBy", 0), ("ListtabStopPosition", 1270 * (level + 1))]))))
    for words, level in [("Первый пункт", 0), ("вложенный", 1), ("ещё вложенный", 1), ("Второй пункт", 0)]:
        write(words)
        cursor.setPropertyValue("NumberingRules", rules)
        cursor.setPropertyValue("NumberingLevel", level)
        end()
    write("")
    shape = doc.createInstance("com.sun.star.text.TextGraphicObject")
    shape.GraphicURL = picture.as_uri()
    shape.AnchorType = AS_CHARACTER
    shape.setSize(Size(3000, 2000))
    text.insertTextContent(cursor, shape, False)
    end(ParaAdjust=CENTER)
    write("Новая страница")
    cursor.setPropertyValue("BreakType", PAGE_BEFORE)
    end()
    table = doc.createInstance("com.sun.star.text.TextTable")
    table.initialize(2, 2)
    text.insertTextContent(cursor, table, False)
    for name in ("A1", "B1", "A2", "B2"):
        table.getCellByName(name).setString(f"ячейка {name}")
    write("После таблицы.")
    search = doc.createSearchDescriptor()                                               # ссылку ставим на готовый текст
    search.SearchString = "Ссылка"
    doc.findFirst(search).HyperLinkURL = "https://zx-evolution.com/"


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    import struct
    import zlib
    rows = b"".join(b"\0" + bytes([40 * y, 90, 200 - 30 * x][k] for x in range(6) for k in range(3)) for y in range(4))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))  # noqa: E731
    picture = OUT / "picture.png"
    picture.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 6, 4, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
    process, desktop = office()
    try:
        for source in sys.argv[2:]:
            # Обратная дорога: файл, который написали мы, LibreOffice открывает и пересказывает.
            path = Path(source).resolve()
            doc = desktop.loadComponentFromURL(path.as_uri(), "_blank", 0, (prop("Hidden", True),))
            print("== " + path.name)
            tell(doc)
            sys.argv[1:] and os.environ.get("PDF") and doc.storeToURL((OUT / (path.name + ".pdf")).as_uri(), (prop("FilterName", "writer_pdf_Export"),))
            doc.close(True)
        if len(sys.argv) == 2:
            doc = desktop.loadComponentFromURL("private:factory/swriter", "_blank", 0, (prop("Hidden", True),))
            fill(doc, picture)
            for name, kind in [("lo.rtf", "Rich Text Format"), ("lo.docx", "MS Word 2007 XML"), ("lo.pdf", "writer_pdf_Export")]:
                doc.storeToURL((OUT / name).as_uri(), (prop("FilterName", kind),))
            print("== образец")
            tell(doc)
            doc.close(True)
    finally:
        try:
            desktop.terminate()
        except Exception:
            pass
        process.wait(20)


def tell(doc):
    """Пересказ документа строками: такие же печатает наш `probe tell`. Длины — в твипах."""
    twips = lambda value: round(value * 1440 / 2540)  # noqa: E731
    paras = doc.Text.createEnumeration()
    while paras.hasMoreElements():
        para = paras.nextElement()
        if not para.supportsService("com.sun.star.text.Paragraph"):
            print("ТАБЛИЦА")
            continue
        adjust = para.ParaAdjust
        align = ["left", "right", "justify", "center", "justify", "left"][adjust if isinstance(adjust, int) else ["LEFT", "RIGHT", "BLOCK", "CENTER", "STRETCH"].index(adjust.value)]
        spacing = para.ParaLineSpacing
        broken = para.BreakType.value == "PAGE_BEFORE" or bool(para.PageDescName)
        print(f"P {align} left={twips(para.ParaLeftMargin)} right={twips(para.ParaRightMargin)} first={twips(para.ParaFirstLineIndent)} before={twips(para.ParaTopMargin)} after={twips(para.ParaBottomMargin)}"
              f" line={spacing.Height if spacing.Mode == 0 else -twips(spacing.Height)} label={para.ListLabelString!r} page={int(broken)}")
        parts = para.createEnumeration()
        while parts.hasMoreElements():
            part = parts.nextElement()
            if part.TextPortionType == "Frame" or part.TextPortionType == "Text" and not part.String:
                pictures = part.createContentEnumeration("com.sun.star.text.TextContent")
                while pictures.hasMoreElements():
                    size = pictures.nextElement().Size
                    print(f"  картинка {twips(size.Width)}x{twips(size.Height)}")
                continue
            if part.TextPortionType not in ("Text", "LineBreak"):
                continue
            marks = "".join(sign for sign, on in [("b", part.CharWeight > 120), ("i", part.CharPosture.value == "ITALIC"), ("u", part.CharUnderline not in (0,) and not part.HyperLinkURL), ("s", part.CharStrikeout != 0), ("^", part.CharEscapement > 0), ("v", part.CharEscapement < 0)] if on)
            color = f"{part.CharColor & 0xFFFFFF:06X}" if part.CharColor != -1 else "auto"
            back = f"{part.CharBackColor & 0xFFFFFF:06X}" if part.CharBackColor != -1 else "auto"
            print(f"  {part.CharFontName} {part.CharHeight:g} [{marks}] {color} {back} {part.HyperLinkURL!r} {part.String!r}")


main()
