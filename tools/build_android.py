"""Android版をビルドする。

使い方: python tools/build_android.py [--dev] [--install] [--out フォルダ]

Rustの部分、文言、絵柄、書体を android/app/generated に作り、GradleでAPKを作る。
絵柄はWeb版と同じものを使うので、先に web/app で npm ci を実行しておく。
Android SDK（NDKを含む）とJDK 17以降が必要。
--dev は開発用のビルド。模擬のGoogle（tools/fake_google.ts）につなげるのは、こちらだけ。
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
APP = ROOT / "android"
OUT = APP / "app" / "generated"
TARGET = "aarch64-linux-android"
ABI = "arm64-v8a"
# app/build.gradle.kts の minSdk と合わせる
API = 30
WINDOWS = os.name == "nt"
PDFIUM = re.search(r'VERSION = "(.+)"', (ROOT / "tools/fetch_pdfium.py").read_text("utf-8"))[1]

# res/drawable での名前と、Lucideでの名前
ICONS = {
    "area": "square-dashed", "back": "arrow-left", "bookmark": "bookmark", "check": "check",
    "check_square": "square-check", "chevron_down": "chevron-down",
    "chevron_right": "chevron-right", "chevron_up": "chevron-up", "copy": "copy",
    "file": "file-text", "fit": "move-horizontal", "folder": "folder", "info": "info",
    "list": "list", "menu": "menu", "merge": "merge", "more": "ellipsis-vertical", "note": "message-square",
    "notes": "message-square-text", "pencil": "pencil", "plus": "plus", "quote": "quote",
    "refresh": "refresh-cw", "restore": "undo-2", "search": "search", "settings": "settings",
    "sort": "arrow-up-down", "tag": "tag", "translate": "languages", "trash": "trash", "x": "x",
}


def run(*args, env=None, cwd=ROOT):
    print("$", *args, flush=True)
    subprocess.run([str(a) for a in args], check=True, cwd=cwd, env=env)


def sdk() -> Path:
    places = [os.environ.get("ANDROID_HOME"), os.environ.get("ANDROID_SDK_ROOT")]
    places += [Path(os.environ.get("LOCALAPPDATA", "/")) / "Android/Sdk"]
    places += [Path.home() / "Android/Sdk", Path.home() / "Library/Android/sdk"]
    for p in places:
        if p and Path(p, "platform-tools").is_dir():
            return Path(p)
    sys.exit("Android SDKが見つかりません。環境変数 ANDROID_HOME で場所を指定してください。")


def ndk() -> tuple[str, Path]:
    found = [p for p in (sdk() / "ndk").glob("*") if (p / "toolchains/llvm/prebuilt").is_dir()]
    if not found:
        sys.exit("Android NDKが見つかりません。Android StudioのSDK Managerから入れてください。")
    newest = max(found, key=lambda p: [int(n) for n in re.findall(r"\d+", p.name)])
    return newest.name, next((newest / "toolchains/llvm/prebuilt").iterdir()) / "bin"


def java_home() -> str | None:
    """`JAVA_HOME` がなければ、Android Studioに付いているもの。"""
    if os.environ.get("JAVA_HOME"):
        return os.environ["JAVA_HOME"]
    places = [*Path("C:/Program Files/Android").glob("*/jbr")] if WINDOWS else [
        Path("/Applications/Android Studio.app/Contents/jbr/Contents/Home"),
        Path("/opt/android-studio/jbr"),
    ]
    name = "bin/java.exe" if WINDOWS else "bin/java"
    for p in places:
        try:
            if subprocess.run([p / name, "-version"], capture_output=True).returncode == 0:
                return str(p)
        except OSError:
            continue
    return None


def build_rust(release: bool):
    name, tools = ndk()
    clang = tools / f"{TARGET}{API}-clang{'.cmd' if WINDOWS else ''}"
    key = TARGET.replace("-", "_")
    env = os.environ | {
        "CARGO_TARGET_DIR": str(ROOT / "target" / "android"),
        f"CC_{key}": str(clang),
        f"AR_{key}": str(tools / f"llvm-ar{'.exe' if WINDOWS else ''}"),
        f"CARGO_TARGET_{key.upper()}_LINKER": str(clang),
        # 呼び出し口を作るのに記号の名前を使う。APKに入れるときに取り除かれる
        "CARGO_PROFILE_RELEASE_STRIP": "none",
        "CARGO_PROFILE_DEV_DEBUG": "0",
    }
    build = ["cargo", "build", "-p", "papermagi-android", "--lib", "--target", TARGET]
    bindgen = ["cargo", "build", "-p", "papermagi-android", "--bin", "uniffi-bindgen",
               "--features", "bindgen"]
    host = env | {"CARGO_TARGET_DIR": str(ROOT / "target" / "android-tools")}
    # 互いに関係がないので、同時に進める
    tool = subprocess.Popen(bindgen, cwd=ROOT, env=host)
    run(*build, *(["--release"] if release else []), env=env)
    if tool.wait():
        sys.exit("呼び出し口を作る道具をビルドできませんでした。")
    kind = "release" if release else "debug"
    library = ROOT / "target/android" / TARGET / kind / "libpapermagi_android.so"
    libs = OUT / "jniLibs" / ABI
    libs.mkdir(parents=True, exist_ok=True)
    shutil.copy(library, libs)
    exe = "uniffi-bindgen.exe" if WINDOWS else "uniffi-bindgen"
    run(ROOT / "target/android-tools/debug" / exe, "generate", library, "--language", "kotlin",
        "--no-format", "--out-dir", OUT / "kotlin")
    return name


def fetch_pdfium():
    library = OUT / "jniLibs" / ABI / "libpdfium.so"
    mark = OUT / "pdfium.txt"
    if library.exists() and mark.exists() and mark.read_text() == PDFIUM:
        return
    wheels = OUT / "download"
    run(sys.executable, "-m", "pip", "download", "--no-deps", "--only-binary=:all:",
        "--platform", "android_23_arm64_v8a", "-d", wheels, f"pypdfium2=={PDFIUM}")
    library.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(next(wheels.glob(f"pypdfium2-{PDFIUM}-*android*.whl"))) as z:
        library.write_bytes(z.read("pypdfium2_raw/libpdfium.so"))
    mark.write_text(PDFIUM)


# ---- 絵柄 ----

def number(e, key, default=0.0) -> float:
    return float(e.get(key, default))


def shape(e) -> str | None:
    """SVGの図形を、線の指定（pathの `d`）にする。"""
    tag = e.tag.rsplit("}", 1)[-1]
    if tag == "path":
        return e.get("d")
    if tag == "line":
        return f"M{e.get('x1')} {e.get('y1')}L{e.get('x2')} {e.get('y2')}"
    if tag in ("polyline", "polygon"):
        return "M" + e.get("points").strip() + ("z" if tag == "polygon" else "")
    if tag == "circle":
        x, y, r = number(e, "cx"), number(e, "cy"), number(e, "r")
        return f"M{x - r} {y}a{r} {r} 0 1 0 {2 * r} 0a{r} {r} 0 1 0 {-2 * r} 0z"
    if tag == "rect":
        x, y, w, h = (number(e, k) for k in ("x", "y", "width", "height"))
        r = number(e, "rx", e.get("ry", 0))
        a = f"a{r} {r} 0 0 1"
        return (f"M{x + r} {y}h{w - 2 * r}{a} {r} {r}v{h - 2 * r}{a} {-r} {r}"
                f"h{2 * r - w}{a} {-r} {-r}v{2 * r - h}{a} {r} {-r}z")
    return None


def drawable(svg: Path, to: Path):
    root = ET.parse(svg).getroot()
    _, _, width, height = root.get("viewBox").split()
    lines = root.get("stroke") is not None
    paths = []
    for e in root.iter():
        d = shape(e)
        if d is None:
            continue
        stroke = root.get("stroke-width") if lines else e.get("stroke-width")
        fill = not lines and e.get("fill") != "none"
        look = f' android:fillColor="#FF000000"' if fill else ""
        if stroke:
            look += (f' android:strokeColor="#FF000000" android:strokeWidth="{stroke}"'
                     ' android:strokeLineCap="round" android:strokeLineJoin="round"')
        if e.get("fill-rule") == "evenodd":
            look += ' android:fillType="evenOdd"'
        paths.append(f'    <path android:pathData="{d}"{look} />\n')
    to.write_text(
        '<vector xmlns:android="http://schemas.android.com/apk/res/android"'
        f' android:width="24dp" android:height="24dp"'
        f' android:viewportWidth="{width}" android:viewportHeight="{height}">\n'
        + "".join(paths) + "</vector>\n", "utf-8")


def build_resources():
    drawables = OUT / "res" / "drawable"
    fonts = OUT / "res" / "font"
    texts = OUT / "assets" / "locales"
    for d in (drawables, fonts, texts):
        shutil.rmtree(d, ignore_errors=True)
        d.mkdir(parents=True)
    lucide = ROOT / "web/app/node_modules/lucide-static/icons"
    if not lucide.is_dir():
        sys.exit("絵柄がありません。web/app で npm ci を実行してください。")
    for name, source in ICONS.items():
        drawable(lucide / f"{source}.svg", drawables / f"ic_{name}.xml")
    for f in (ROOT / "desktop/assets/marks").glob("*.svg"):
        drawable(f, drawables / f"mark_{f.stem}.xml")
    for weight in ("Regular", "Medium", "Bold"):
        source = ROOT / f"desktop/assets/fonts/ZenKakuGothicNew-{weight}.ttf"
        shutil.copy(source, fonts / f"zen_{weight.lower()}.ttf")
    for f in (ROOT / "locales").glob("*.toml"):
        text = json.dumps(tomllib.loads(f.read_text("utf-8")), ensure_ascii=False)
        (texts / f"{f.stem}.json").write_text(text, "utf-8")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dev", action="store_true")
    parser.add_argument("--install", action="store_true")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    build_resources()
    fetch_pdfium()
    ndk_version = build_rust(release=not args.dev)
    env = os.environ | {"ANDROID_HOME": str(sdk())}
    if home := java_home():
        env["JAVA_HOME"] = home
    kind = "debug" if args.dev else "release"
    gradle = APP / ("gradlew.bat" if WINDOWS else "gradlew")
    run(gradle, f"assemble{kind.capitalize()}", f"-Pndk={ndk_version}", "-q", cwd=APP, env=env)
    apk = APP / f"app/build/outputs/apk/{kind}/app-{kind}.apk"
    print("完成:", apk, f"{apk.stat().st_size / 1e6:.1f} MB")
    if args.out:
        args.out.mkdir(parents=True, exist_ok=True)
        shutil.copy(apk, args.out / "PaperMagi.apk")
    if args.install:
        run(sdk() / "platform-tools" / "adb", "install", "-r", apk)


if __name__ == "__main__":
    main()
