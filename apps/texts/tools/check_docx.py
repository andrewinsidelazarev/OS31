"""Порядок частей DOCX: LibreOffice прощает любой, а Word требует в точности такой, как в стандарте ECMA-376.

    python tools/check_docx.py <файлы .docx…>

Проверяется то, что программа пишет: порядок свойств абзаца, букв, таблиц стилей и списков, разметка XML каждой части, и что
каждая связь ведёт к файлу, который в пакете есть, а у каждого файла назван вид содержимого.
"""
import posixpath
import sys
import zipfile
from xml.etree import ElementTree as Tree

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
ORDER = {
    "pPr": "pStyle keepNext keepLines pageBreakBefore framePr widowControl numPr suppressLineNumbers pBdr shd tabs suppressAutoHyphens kinsoku wordWrap overflowPunct topLinePunct autoSpaceDE autoSpaceDN bidi adjustRightInd snapToGrid spacing ind contextualSpacing mirrorIndents suppressOverlap jc textDirection textAlignment textboxTightWrap outlineLvl divId cnfStyle rPr sectPr pPrChange",
    "rPr": "rStyle rFonts b bCs i iCs caps smallCaps strike dstrike outline shadow emboss imprint noProof snapToGrid vanish webHidden color spacing w kern position sz szCs highlight u effect bdr shd fitText vertAlign rtl cs em lang eastAsianLayout specVanish oMath",
    "style": "name aliases basedOn next link autoRedefine hidden uiPriority semiHidden unhideWhenUsed qFormat locked personal personalCompose personalReply rsid pPr rPr tblPr trPr tcPr tblStylePr",
    "lvl": "start numFmt lvlRestart pStyle isLgl suff lvlText lvlPicBulletId legacy lvlJc pPr rPr",
    "sectPr": "headerReference footerReference footnotePr endnotePr type pgSz pgMar paperSrc pgBorders lnNumType pgNumType cols formProt vAlign noEndnote titlePg textDirection bidi rtlGutter docGrid printerSettings",
    "numbering": "numPicBullet abstractNum num numIdMacAtCleanup",
    "styles": "docDefaults latentStyles style",
    "tbl": "tblPr tblGrid tr",
    "tr": "tblPrEx trPr tc",
    "tblPr": "tblStyle tblpPr tblOverlap bidiVisual tblStyleRowBandSize tblStyleColBandSize tblW jc tblCellSpacing tblInd tblBorders shd tblLayout tblCellMar tblLook tblCaption tblDescription",
    "tcPr": "cnfStyle tcW gridSpan hMerge vMerge tcBorders shd noWrap tcMar textDirection tcFitText vAlign hideMark",
    "tcBorders": "top start left bottom end right insideH insideV tl2br tr2bl",
    "tcMar": "top start left bottom end right",
    "tblCellMar": "top start left bottom end right",
    "settings": "view zoom mirrorMargins documentProtection defaultTabStop evenAndOddHeaders characterSpacingControl footnotePr endnotePr compat rsids",
    "comment": "p tbl",
}
SHAPES = {  # части рисунка поверх листа: другое пространство имён, порядок так же строг
    "anchor": "simplePos positionH positionV extent effectExtent wrapNone wrapSquare wrapTight wrapThrough wrapTopAndBottom docPr cNvGraphicFramePr graphic",
    "inline": "extent effectExtent docPr cNvGraphicFramePr graphic",
    "wsp": "cNvPr cNvSpPr cNvCnPr spPr style txbx linkedTxbx bodyPr",
    "spPr": "xfrm custGeom prstGeom noFill solidFill gradFill blipFill pattFill grpFill ln",
}


def check(path: str) -> list[str]:
    wrong = []
    with zipfile.ZipFile(path) as pack:
        names, trees = set(pack.namelist()), {}
        for name in names:
            if name.endswith((".xml", ".rels")):
                trees[name] = Tree.fromstring(pack.read(name))
        for name, tree in trees.items():
            for mark in tree.iter():
                short = mark.tag.rsplit("}", 1)[-1]
                order = (ORDER if mark.tag.startswith(W) else SHAPES).get(short, "").split()
                if order:
                    inside = [one.tag.rsplit("}", 1)[-1] for one in mark]
                    places = [order.index(one) if one in order else -1 for one in inside]
                    if -1 in places or places != sorted(places):
                        wrong.append(f"{name}: {short}: {inside}")
                if mark.tag == W + "tc" and (not len(mark) or mark[-1].tag != W + "p"):
                    wrong.append(f"{name}: ячейка кончается не абзацем")                    # Word такой файл открывать отказывается
                if mark.tag == W + "tbl":
                    count = len(mark.find(W + "tblGrid"))
                    for row in mark.findall(W + "tr"):
                        skip = [int(one.get(W + "val")) for one in row.iter(W + "gridBefore")][:1]
                        spans = [int(next((one.get(W + "val") for one in cell.find(W + "tcPr").findall(W + "gridSpan")), 1)) for cell in row.findall(W + "tc")]
                        if sum(skip) + sum(spans) > count:
                            wrong.append(f"{name}: в ряду больше столбцов, чем в таблице")
            if name.endswith(".rels"):
                base = posixpath.dirname(posixpath.dirname(name))
                for link in tree:
                    to = posixpath.normpath(posixpath.join(base, link.get("Target")))
                    if link.get("TargetMode") != "External" and to not in names:
                        wrong.append(f"{name}: нет {to}")
        types = trees["[Content_Types].xml"]
        known = {one.get("Extension", "").lower() for one in types} | {one.get("PartName", "").lstrip("/") for one in types}
        wrong += [f"вид содержимого не назван: {name}" for name in names if name != "[Content_Types].xml" and name not in known and name.rsplit(".", 1)[-1].lower() not in known]
        ids = [mark.get("id") for tree in trees.values() for mark in tree.iter() if mark.tag.endswith("}docPr")]
        if len(ids) != len(set(ids)):
            wrong.append("номера картинок повторяются")
        # Каждая сноска и каждое примечание, на которые ссылается текст, есть в своей части — ровно одна; и наоборот.
        for part, kind, sign in (("footnotes", "footnote", "footnoteReference"), ("endnotes", "endnote", "endnoteReference"), ("comments", "comment", "commentReference")):
            asked = sorted(one.get(W + "id") for one in trees["word/document.xml"].iter(W + sign))
            tree = trees.get(f"word/{part}.xml")
            there = sorted(one.get(W + "id") for one in (() if tree is None else tree) if one.tag == W + kind and one.get(W + "type") is None)
            if asked != there:
                wrong.append(f"{part}: в тексте {asked}, в файле {there}")
    return sorted(set(wrong))


if __name__ == "__main__":
    bad = 0
    for path in sys.argv[1:]:
        wrong = check(path)
        bad += bool(wrong)
        print(path, "верно" if not wrong else wrong[:6])
    sys.exit(bad)
