"""PDFの表示に使うpdfiumを vendor/pdfium/ に取得する。

使い方: python tools/fetch_pdfium.py
PyPIで配布されているpypdfium2のパッケージから、このOS用の本体だけを取り出す。
"""
import subprocess, sys, tempfile, zipfile
from pathlib import Path

VERSION = "5.16.0"
OUT = Path(__file__).resolve().parent.parent / "vendor" / "pdfium"

with tempfile.TemporaryDirectory() as tmp:
    subprocess.run([sys.executable, "-m", "pip", "download", "--no-deps", "--only-binary=:all:",
                    "-d", tmp, f"pypdfium2=={VERSION}"], check=True)
    wheel = next(Path(tmp).glob("*.whl"))
    OUT.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(wheel) as z:
        for name in z.namelist():
            base = name.rsplit("/", 1)[-1]
            library = name.startswith("pypdfium2_raw/") and base in ("pdfium.dll", "libpdfium.so", "libpdfium.dylib")
            if library or ("/licenses/" in name and base):
                (OUT / base).write_bytes(z.read(name))
                print("取得:", OUT / base)
