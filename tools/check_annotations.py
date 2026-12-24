"""書き込んだ注釈を、ほかのPDFソフトの部品で読めるか確かめる。

    PAPERMAGI_TEST_OUT=/tmp/out cargo test -p papermagi-core --test annotations
    python tools/check_annotations.py /tmp/out

pip install pymupdf pypdf pikepdf pypdfium2 と、qpdf が必要。
"""
import subprocess
import sys
from pathlib import Path

import pikepdf
import pymupdf
import pypdfium2
from pypdf import PdfReader

failed = False
for path in sorted(Path(sys.argv[1]).glob("*.pdf")):
    result = {}
    q = subprocess.run(["qpdf", "--check", path], capture_output=True, text=True)
    result["qpdf"] = "ok" if q.returncode == 0 else (q.stdout + q.stderr).strip()[-300:]
    with pymupdf.open(path) as d:
        result["mupdf"] = "repaired" if d.is_repaired else sorted((a.type[1], a.info["content"]) for a in d[0].annots())
        d[0].get_pixmap()
    r = PdfReader(path)
    if r.is_encrypted:
        r.decrypt("")
    result["pypdf"] = sorted((a.get_object()["/Subtype"][1:], a.get_object().get("/Contents", "")) for a in r.pages[0]["/Annots"])
    with pikepdf.open(path) as p:
        result["pikepdf"] = sorted((str(a.Subtype)[1:], str(a.get("/Contents", ""))) for a in p.pages[0].Annots)
        encrypted = p.is_encrypted
    d = pypdfium2.PdfDocument(path)
    d[0].render(scale=1)
    lists = [result[k] for k in ("mupdf", "pypdf", "pikepdf")]
    ok = result["qpdf"] == "ok" and all(x == lists[0] for x in lists)
    failed |= not ok
    print("OK" if ok else "NG", path.name, "暗号化" if encrypted else "", f"{len(lists[0])}件", "" if ok else result)
sys.exit(failed)
