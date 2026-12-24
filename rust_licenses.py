"""收集 Rust 桌面版實際連結進去的套件與授權。

  python rust_licenses.py           更新 THIRD_PARTY_NOTICES.md 裡的清單
  python rust_licenses.py --check   只確認清單是最新的（CI 使用）

build_rust.py 用同一份資料產生發行包裡的授權全文。出現清單以外的授權時會停止，
先確認它能和 MIT 一起散布、需要附上什麼，再加進 ACCEPTED。
"""
import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent
NOTICES = ROOT / "THIRD_PARTY_NOTICES.md"
RELEASE_TARGET = "x86_64-pc-windows-msvc"
BEGIN, END = "<!-- rust_licenses.py: begin -->", "<!-- rust_licenses.py: end -->"

# 可以選擇時，用排在前面的。沒有 GPL 與 LGPL：只能走那條路的套件不能放進來。
ACCEPTED = ["MIT", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "BSL-1.0", "0BSD", "Apache-2.0", "Unlicense", "CC0-1.0",
            "Unicode-3.0", "MPL-2.0", "OFL-1.1", "Ubuntu-font-1.0"]
# 用固定的句子認出授權檔屬於哪一種。
PHRASES = {
    "MIT": "permission is hereby granted, free of charge, to any person obtaining a copy of this software",
    "BSD-2-Clause": "redistribution and use in source and binary forms",
    "BSD-3-Clause": "to endorse or promote products derived from",
    "ISC": "permission to use, copy, modify, and/or distribute this software for any purpose",
    "Zlib": "altered source versions must be plainly marked",
    "BSL-1.0": "boost software license - version 1.0",
    "Apache-2.0": "terms and conditions for use, reproduction, and distribution",
    "Unlicense": "this is free and unencumbered software",
    "CC0-1.0": "cc0 1.0 universal",
    "Unicode-3.0": "unicode license v3",
    "MPL-2.0": "mozilla public license version 2.0",
    "OFL-1.1": "sil open font license version 1.1",
    "Ubuntu-font-1.0": "ubuntu font licence version 1.0",
    "GPL-2.0-only": "gnu general public license version 2, june 1991",
}
LICENSE_FILE = re.compile(r"licen[cs]e|copying|copyright|notice|authors", re.I)


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def squeeze(text):
    return " ".join(text.split())


def options(expression):
    """SPDX 運算式的每一種選擇，各是一組要同時遵守的授權。舊寫法的斜線等於 OR。"""
    tokens = re.findall(r"[()/]|[^\s()/]+", expression)

    def one():
        token = tokens.pop(0)
        if token != "(":
            return [{token}]
        found = either()
        tokens.pop(0)
        return found

    def both():
        found = one()
        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            found = [first | second for second in one() for first in found]
        return found

    def either():
        found = both()
        while tokens and tokens[0] in ("OR", "/"):
            tokens.pop(0)
            found += both()
        return found

    found = either()
    if tokens:
        sys.exit(f"看不懂的授權寫法：{expression}")
    return found


class Component:
    def __init__(self, package):
        self.name, self.version = package["name"], package["version"]
        self.root = Path(package["manifest_path"]).parent
        self.authors = [author.split(" <")[0] for author in package["authors"]] or [f"the {self.name} contributors"]
        self.url = f"https://crates.io/crates/{self.name}"
        choices = options(package["license"] or "")
        known = [choice for choice in choices if choice <= set(ACCEPTED)]
        if not known:
            sys.exit(f"{self.name} 的授權是 {package['license']}，還沒有確認能不能散布")
        # 選限制最少的；同時適用多種時全部保留。
        self.license = min(known, key=lambda choice: sorted(map(ACCEPTED.index, choice), reverse=True))
        self.unused = set().union(*choices) - self.license

    def label(self):
        return " AND ".join(sorted(self.license, key=ACCEPTED.index))

    def files(self):
        for path in sorted(self.root.rglob("*")):
            folder = path.relative_to(self.root).parts[0]
            if folder == "fonts" and self.name == "epaint_default_fonts":
                wanted = path.suffix == ".txt"  # 內嵌的字型，說明檔以字型命名。
            else:
                wanted = LICENSE_FILE.search(path.name) and folder not in ("tests", "examples", "benches", "fonts")
            if wanted and path.is_file():
                yield path

    def texts(self):
        """套件附上的授權與聲明，去掉沒有選用的那幾種。第二個值是要用標準文本補上的授權。"""
        found, missing = [], set(self.license)
        for path in self.files():
            text = path.read_text("utf-8", errors="replace").strip()
            kinds = {kind for kind, phrase in PHRASES.items() if phrase in squeeze(text).lower()}
            if kinds and kinds <= self.unused:
                continue
            missing -= kinds
            found.append(text)
        # 原始碼開頭提到別人的授權，套件卻沒有附上的，全文另外放在這裡。
        extra = ROOT / "licenses" / "rust" / f"{self.name}.txt"
        if extra.is_file():
            found.append(extra.read_text("utf-8").strip())
        return found, missing


def components(target):
    """會連結進桌面版的套件；不含建置工具、測試與只在編譯時使用的巨集。"""
    common = ["--locked", "--manifest-path", str(ROOT / "Cargo.toml")]
    tree = run("cargo", "tree", *common, "-p", "mirrorbeat-desktop", "--target", target,
               "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
    linked = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    metadata = json.loads(run("cargo", "metadata", *common, "--format-version", "1", "--filter-platform", target))
    packages = [package for package in metadata["packages"]
                if package["source"] and (package["name"], "v" + package["version"]) in linked]
    return sorted(map(Component, packages), key=lambda item: (item.name, item.version))


def standard_text(kind, authors):
    """標準文本先用 Rust 工具鏈附的，它沒有的放在 licenses/rust。"""
    toolchain = Path(run("rustc", "--print", "sysroot").strip()) / "share" / "doc" / "rust" / "licenses"
    for folder in (toolchain, ROOT / "licenses" / "rust"):
        path = folder / f"{kind}.txt"
        if path.is_file():
            return path.read_text("utf-8").strip().replace("<year> <copyright holders>", ", ".join(authors))
    sys.exit(f"沒有 {kind} 的標準文本，請放到 licenses/rust/{kind}.txt")


def full_text(target):
    """發行包裡的授權全文：先列出每個元件，再列出全文。相同的全文只印一次。"""
    items = components(target)
    texts, filled = {}, []
    for item in items:
        found, missing = item.texts()
        if missing:
            filled.append(f"{item.name} {item.version}")
            found += [standard_text(kind, item.authors) for kind in sorted(missing)]
        for text in found:
            texts.setdefault(squeeze(text), (text, []))[1].append(f"{item.name} {item.version}")
    line = "=" * 78
    parts = ["MirrorBeat 內含的第三方元件與授權全文\nThird-party components in MirrorBeat and their license texts", line,
             "每一行的連結都有該版本的原始碼。\nThe source code of each version is available at its link.\n",
             *(f"{item.name} {item.version}　{item.label()}　{item.url}/{item.version}" for item in items)]
    if filled:
        parts.append("\n下列套件沒有附上授權檔，用標準文本補上。\n"
                     "These packages ship no license file, so the standard text is used:\n" + ", ".join(filled))
    for text, users in texts.values():
        parts += [f"\n{line}\n適用於 / Applies to: {', '.join(users)}\n{line}\n", text]
    return "\n".join(parts) + "\n", filled


def table():
    groups = defaultdict(set)
    for item in components(RELEASE_TARGET):
        groups[item.label()].add((item.name, item.url))
    rows = [f"| {label} | {len(items)} | {', '.join(f'[{name}]({url})' for name, url in sorted(items))} |"
            for label, items in sorted(groups.items(), key=lambda group: (-len(group[1]), group[0]))]
    return "\n".join([BEGIN, "| License / 授權 | Count / 數量 | Components / 元件 |", "|---|---|---|", *rows, END])


def main():
    old = NOTICES.read_text("utf-8")
    before, _, rest = old.partition(BEGIN)
    new = before + table() + rest.partition(END)[2]
    if new == old:
        return print("授權清單是最新的")
    if "--check" in sys.argv:
        sys.exit("THIRD_PARTY_NOTICES.md 的 Rust 清單過期了，請執行 python rust_licenses.py")
    NOTICES.write_text(new, "utf-8", newline="\n")
    print("已更新 THIRD_PARTY_NOTICES.md")


if __name__ == "__main__":
    main()
