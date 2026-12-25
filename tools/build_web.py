"""Web版をビルドする。

    python tools/build_web.py              # 配布用（web/app/dist）
    python tools/build_web.py --dev        # Rustの部分だけ、開発用に作る
    python tools/build_web.py --out DIR    # 配布用を作り、起動用のファイルと一緒に DIR に置く
    python tools/build_web.py --artifact   # ClaudeのArtifact用（web/app/dist-artifact）

SQLiteはCで書かれているので、wasm32に対応したclangを使う。次の順に探す。
環境変数 PAPERMAGI_CLANG、Android NDK、PATHのclang。
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WEB = ROOT / "web"
APP = WEB / "app"
TARGET = "wasm32-unknown-unknown"
EXE = ".exe" if os.name == "nt" else ""


def run(*args, **kwargs):
    print("$", *args, flush=True)
    subprocess.run([str(a) for a in args], check=True, **kwargs)


def works(clang: Path) -> bool:
    """Appleのclangなど、wasm32に対応していないものがある。"""
    try:
        out = subprocess.run([str(clang), "--print-targets"], capture_output=True, text=True)
    except OSError:
        return False
    return "wasm32" in out.stdout


def find_clang() -> Path:
    found = []
    if path := os.environ.get("PAPERMAGI_CLANG"):
        found.append(Path(path))
    sdks = [
        os.environ.get("ANDROID_HOME"),
        os.path.join(os.environ.get("LOCALAPPDATA", ""), "Android", "Sdk"),
        os.path.expanduser("~/Library/Android/sdk"),
        os.path.expanduser("~/Android/Sdk"),
    ]
    for sdk in filter(None, sdks):
        clangs = Path(sdk).glob(f"ndk/*/toolchains/llvm/prebuilt/*/bin/clang{EXE}")
        found.extend(sorted(clangs, reverse=True))
    if path := shutil.which("clang"):
        found.append(Path(path))
    for clang in found:
        if works(clang):
            return clang
    sys.exit("wasm32に対応したclangが見つかりません。LLVMかAndroid NDKを入れてください。")


def wasm_bindgen() -> Path:
    """`web/Cargo.toml` と同じ版の `wasm-bindgen` を `target/tools` に用意する。"""
    manifest = (WEB / "Cargo.toml").read_text(encoding="utf-8")
    version = re.search(r'wasm-bindgen = "=([\d.]+)"', manifest)[1]
    root = ROOT / "target" / "tools"
    tool = root / "bin" / f"wasm-bindgen{EXE}"
    if tool.exists():
        out = subprocess.run([str(tool), "--version"], capture_output=True, text=True).stdout
        if out.split()[-1] == version:
            return tool
    env = os.environ | {"CARGO_TARGET_DIR": str(ROOT / "target" / "tools-build")}
    install = ["cargo", "install", "wasm-bindgen-cli", "--locked", "--force"]
    run(*install, "--version", version, "--root", root, env=env)
    return tool


def build_rust(release: bool):
    clang = find_clang()
    ar = clang.with_name(f"llvm-ar{EXE}")
    target = ROOT / "target" / "wasm"
    env = os.environ | {"CARGO_TARGET_DIR": str(target)}
    env[f"CC_{TARGET.replace('-', '_')}"] = str(clang)
    if ar.exists():
        env[f"AR_{TARGET.replace('-', '_')}"] = str(ar)
    if release:
        env |= {"CARGO_PROFILE_RELEASE_OPT_LEVEL": "s", "CARGO_PROFILE_RELEASE_LTO": "true"}
    build = ["cargo", "build", "-p", "papermagi-web", "--target", TARGET]
    run(*build, *(["--release"] if release else []), cwd=ROOT, env=env)
    wasm = target / TARGET / ("release" if release else "debug") / "papermagi_web.wasm"
    out = APP / "src" / "worker" / "pkg"
    run(wasm_bindgen(), wasm, "--target", "web", "--out-dir", out)


def npm(*args):
    tool = shutil.which("npm")
    if not tool:
        sys.exit("npmが見つかりません。Node.jsを入れてください。")
    run(tool, *args, cwd=APP)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dev", action="store_true")
    parser.add_argument("--artifact", action="store_true")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    build_rust(release=not args.dev)
    if not (APP / "node_modules").exists():
        npm("ci")
    if args.dev:
        return
    if args.artifact:
        npm("run", "build:artifact")
        return
    npm("run", "build")
    if args.out:
        files = args.out / "files"
        if files.exists():
            shutil.rmtree(files)
        shutil.copytree(APP / "dist", files)
        shutil.copy(ROOT / "tools" / "serve_web.py", args.out)


if __name__ == "__main__":
    main()
