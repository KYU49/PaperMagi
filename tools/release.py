"""公開用のファイルを作る（Windowsで実行する）。

    python tools/release.py [--out DIR]    # 初めは out/release

次の3つを作る。

    PaperMagi-<版>.zip                   デスクトップ版とMCPサーバー。VC++のランタイムを含む
    PaperMagi-<版>-needs-vcredist.zip    同じもので、VC++のランタイムを含まない
    PaperMagi-web-<版>.zip               Web版

普通にビルドすると、実行ファイルにこのPCのユーザー名を含むパスが入る。それを置き換え、残っていれば止める。
理由は docs/decisions/0030-release.md。
"""

import argparse
import getpass
import json
import os
import shutil
import subprocess
import sys
import tomllib
import zipfile
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
APP = ROOT / "web" / "app"
PDFIUM = ROOT / "vendor" / "pdfium"
WINDOWS = "x86_64-pc-windows-msvc"
WASM = "wasm32-unknown-unknown"
SOURCE = "https://github.com/KYU49/PaperMagi"


def output(*args) -> str:
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, encoding="utf-8").stdout


def flags(target: Path, *more: str) -> dict:
    """ソースのパスを、どのPCでも同じ名前に置き換える。後に書いたものが優先される。"""
    home = Path.home()
    cargo = Path(os.environ.get("CARGO_HOME", home / ".cargo"))
    names = [(home, "~"), (target, "target"), (cargo, "cargo"), (ROOT, "papermagi")]
    remap = [f"--remap-path-prefix={path}={name}" for path, name in names]
    return os.environ | {"CARGO_ENCODED_RUSTFLAGS": "\x1f".join([*remap, *more])}


def build_desktop(runtime: bool) -> Path:
    """`runtime` なら、VC++のランタイムを含める。"""
    name = "public" if runtime else "public-needs-vcredist"
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / name
    more = [f"-Ctarget-feature={'+' if runtime else '-'}crt-static", "-Clink-arg=/PDBALTPATH:%_PDB%"]
    env = flags(target, *more) | {"CARGO_TARGET_DIR": str(target)}
    packages = ["-p", "papermagi-desktop", "-p", "papermagi-mcp"]
    subprocess.run(["cargo", "build", "--release", "--locked", "--target", WINDOWS, *packages],
                   cwd=ROOT, check=True, env=env)
    return target / WINDOWS / "release"


def build_web():
    subprocess.run([sys.executable, ROOT / "tools" / "build_web.py"], check=True,
                   env=flags(ROOT / "target" / "wasm"))


# ---- 第三者のライセンス ----

def texts(folder: Path) -> list[str]:
    names = ("licen", "copying", "copyright", "notice", "unlicense")
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(names)]
    return [f.read_text("utf-8", "replace").replace("\r\n", "\n").strip() for f in files]


def crates(target: str, *packages: str) -> list[tuple[str, str, Path]]:
    tree = ["cargo", "tree", "--locked", "--target", target, "-e", "normal", "--prefix", "none", "-f", "{p}"]
    used = set()
    for p in packages:
        used |= {tuple(line.split()[:2]) for line in output(*tree, "-p", p).splitlines() if line.strip()}
    found = []
    for p in json.loads(output("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]:
        if p["source"] and (p["name"], f"v{p['version']}") in used:
            about = f"{p['license'] or '同梱の文を参照'}  {p['repository'] or ''}  {', '.join(p['authors'])}"
            found.append((f"{p['name']} {p['version']}", about, Path(p["manifest_path"]).parent))
    return found


def modules() -> list[tuple[str, str, Path]]:
    lock = json.loads((APP / "package-lock.json").read_text("utf-8"))["packages"]
    return [(f"{path.removeprefix('node_modules/')} {p['version']}", p.get("license", ""), APP / path)
            for path, p in lock.items() if path and not p.get("dev")]


def notices(parts: list[tuple[str, str, Path]]) -> str:
    """部品の一覧と、同じ文を1つにまとめたライセンスの全文。"""
    users = defaultdict(list)
    for name, _, folder in parts:
        for text in texts(folder):
            users[text].append(name)
    # ライセンスの文を同梱していない部品もあるので、標準の文も入れる
    rust = Path(output("rustc", "--print", "sysroot").strip()) / "share/doc/rust/licenses"
    standard = {name: rust / f"{name}.txt" for name in ("Apache-2.0", "MIT", "Unicode-3.0")}
    for name, file in (standard | {"BSL-1.0": PDFIUM / "dragonbox-Boost.txt"}).items():
        users[file.read_text("utf-8").strip()].append(f"{name}の標準の文（Rustの標準ライブラリと、文を同梱していない部品）")
    csl = (ROOT / "core/assets/csl/README.md").read_text("utf-8")
    line = "\n" + "=" * 78 + "\n"
    rows = "\n".join(f"- {name}  {about}".rstrip() for name, about, _ in sorted(parts))
    head = ("PaperMagiに含まれる、第三者のソフトウェアとデータのライセンス\n\n"
            "MPL-2.0の部品は改変していない。ソースは、それぞれの配布元（crates.io）から入手できる。\n\n")
    full = [f"{', '.join(sorted(set(n)))}\n\n{t}" for t, n in sorted(users.items(), key=lambda x: sorted(x[1]))]
    return head + rows + line + csl + line + line.join(full) + "\n"


# ---- まとめる ----

def private(path: Path) -> bool:
    data = path.read_bytes().lower()
    words = {getpass.getuser(), Path.home().name}
    return any(w.lower().encode(e) in data for w in words for e in ("utf-8", "utf-16-le"))


def pack(folder: Path, to: Path):
    found = [str(f.relative_to(folder)) for f in folder.rglob("*") if f.is_file() and private(f)]
    if found:
        sys.exit(f"ユーザー名が入っているので、止めました: {', '.join(found)}")
    with zipfile.ZipFile(to, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for f in sorted(folder.rglob("*")):
            if f.is_file():
                z.write(f, f.relative_to(folder.parent))
    print(f"完成: {to}  {to.stat().st_size / 1e6:.1f} MB")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=ROOT / "out" / "release")
    out = parser.parse_args().out
    version = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    # 互いに関係がないので、同時に進める
    with ThreadPoolExecutor() as pool:
        full, small, web_build = pool.submit(build_desktop, True), pool.submit(build_desktop, False), pool.submit(build_web)
    builds = {f"PaperMagi-{version}": full.result(), f"PaperMagi-{version}-needs-vcredist": small.result()}
    web_build.result()

    def start(folder: Path) -> Path:
        shutil.rmtree(folder, ignore_errors=True)
        (folder / "licenses").mkdir(parents=True)
        shutil.copy(ROOT / "LICENSE", folder)
        (folder / "SOURCE.txt").write_text(f"ソースコード: {SOURCE}/tree/v{version}\n", "utf-8")
        return folder

    text = notices(crates(WINDOWS, "papermagi-desktop", "papermagi-mcp"))
    for name, built in builds.items():
        desktop = start(out / name / "PaperMagi")
        shutil.copy(built / "papermagi-desktop.exe", desktop / "PaperMagi.exe")
        shutil.copy(built / "papermagi-mcp.exe", desktop)
        for f in PDFIUM.iterdir():
            shutil.copy(f, desktop if f.suffix == ".dll" else desktop / "licenses")
        (desktop / "licenses" / "third-party.txt").write_text(text, "utf-8")
        pack(desktop, out / f"{name}.zip")

    web = start(out / f"PaperMagi-web-{version}" / "PaperMagi-web")
    shutil.copytree(APP / "dist", web / "files")
    shutil.copy(ROOT / "tools" / "serve_web.py", web)
    parts = crates(WASM, "papermagi-web") + modules()
    (web / "licenses" / "third-party.txt").write_text(notices(parts), "utf-8")

    pack(web, out / f"PaperMagi-web-{version}.zip")


if __name__ == "__main__":
    main()
