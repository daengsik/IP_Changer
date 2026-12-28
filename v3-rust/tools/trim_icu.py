"""ICU 줄바꿈 데이터에서 중국어·일본어·태국어·라오어·크메르어·미얀마어 사전을 뺀다.

EXE에서 3MB를 차지하지만 한국어와 영어 화면에는 쓰이지 않는다. 사전이 없으면 이 언어들은
단어 경계를 모른 채 줄을 바꿀 뿐 글자는 그대로 나온다. Cargo.toml의 [patch.crates-io]가 결과 폴더를
가리킨다. icu_segmenter의 버전을 올리면 다시 만든다.

사용법: python3 trim_icu.py <icu_segmenter_data 소스 폴더> <출력 폴더>
"""
import pathlib
import re
import shutil
import sys

EMPTIED = ("dictionary_auto", "dictionary_extended", "lstm_auto")
STRING = re.compile(r'b"(?:[^"\\]|\\.)*"', re.S)


def empty(text):
    text = STRING.sub('b""', text)
    start = text.index("[", text.index("=", text.index("const VALUES")))
    depth, end = 0, start
    while True:
        depth += {"[": 1, "]": -1}.get(text[end], 0)
        end += 1
        if depth == 0:
            return text[:start] + "[]" + text[end:]


def main():
    source, out = map(pathlib.Path, sys.argv[1:])
    for name in ("Cargo.toml", "LICENSE", "README.md", "build.rs", "src/lib.rs"):
        (out / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / name, out / name)
    (out / "data").mkdir(exist_ok=True)
    for path in sorted((source / "data").iterdir()):
        text = path.read_text("utf-8")
        if any(name in path.name for name in EMPTIED):
            text = empty(text)
        (out / "data" / path.name).write_text(text, "utf-8", newline="\n")


main()
