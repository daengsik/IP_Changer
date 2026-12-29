"""Pretendard에서 앱에 넣을 글꼴을 만든다.

- KS X 1001 한글 2,350자와 라틴 문자만 남겨 용량을 줄인다. 빠진 글자는 Windows 글꼴이 대신 그린다.
- 숫자를 고정폭으로 바꿔 IP 주소의 자릿수가 세로로 맞게 한다.
- OFL의 예약 이름 조항에 따라 글꼴 이름을 바꾼다.

사용법: python3 build_fonts.py <Pretendard TTF 폴더> <출력 폴더>
"""

import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

FAMILY = "IPChanger Sans"


def charset() -> set[int]:
    codes = set(range(0x20, 0x7F)) | set(range(0xA0, 0x100)) | set(range(0x3131, 0x3164))
    codes |= {ord(c) for c in "–—‘’“”…·•→←↑↓×−"}
    for lead in range(0xB0, 0xC9):
        for trail in range(0xA1, 0xFF):
            codes.add(ord(bytes([lead, trail]).decode("euc-kr")))
    return codes


def tabular_digits(font: TTFont) -> dict[str, str]:
    gsub = font["GSUB"].table
    for record in gsub.FeatureList.FeatureRecord:
        if record.FeatureTag != "tnum":
            continue
        for index in record.Feature.LookupListIndex:
            for table in gsub.LookupList.Lookup[index].SubTable:
                table = getattr(table, "ExtSubTable", table)
                if hasattr(table, "mapping"):
                    return table.mapping
    raise SystemExit("tnum 기능을 찾을 수 없음")


def build(source: Path, target: Path, style: str) -> None:
    font = TTFont(source)
    mapping = tabular_digits(font)
    for table in font["cmap"].tables:
        for code in range(ord("0"), ord("9") + 1):
            if code in table.cmap:
                # 여러 cmap 표가 같은 사전을 공유할 수 있어 이미 바뀐 글자는 그대로 둔다.
                name = table.cmap[code]
                table.cmap[code] = mapping.get(name, name)

    options = subset.Options()
    options.layout_features = ["kern", "ccmp", "mark", "mkmk"]
    options.hinting = False
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=charset())
    subsetter.subset(font)

    # 굵기는 OS/2 표로 구분하고 패밀리 이름은 하나로 묶는다.
    names = {1: FAMILY, 2: style, 3: f"{FAMILY} {style}", 4: f"{FAMILY} {style}",
             6: f"{FAMILY.replace(' ', '')}-{style}"}
    table = font["name"]
    table.names = [n for n in table.names if n.nameID in (0, 5, 13, 14)]
    for name_id, text in names.items():
        table.setName(text, name_id, 3, 1, 0x409)
    widths = {font["hmtx"][font.getBestCmap()[ord(d)]][0] for d in "0123456789"}
    assert len(widths) == 1, f"숫자 폭이 다름: {widths}"
    font.save(target)
    print(f"{target.name}: {target.stat().st_size // 1024} KB, 글자 {len(font.getBestCmap())}개")


if __name__ == "__main__":
    src, out = Path(sys.argv[1]), Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for weight in ("Regular", "SemiBold"):
        build(src / f"Pretendard-{weight}.ttf", out / f"IPChangerSans-{weight}.ttf", weight)
