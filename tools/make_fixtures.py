"""core/tests/fixtures のPDFを作る。 pip install reportlab pypdf pikepdf pymupdf"""
from pathlib import Path

import pikepdf
import pymupdf
from pypdf import PdfReader, PdfWriter
from pypdf.annotations import Highlight
from pypdf.generic import ArrayObject, FloatObject
from reportlab.lib.utils import ImageReader
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.cidfonts import UnicodeCIDFont
from reportlab.pdfgen import canvas
from PIL import Image

OUT = Path(__file__).parent.parent / "core/tests/fixtures"

def paper():
    c = canvas.Canvas(str(OUT / "paper.pdf"), invariant=1)
    c.drawString(72, 760, "Delivery of siRNA conjugates to hepatocytes")
    c.drawString(72, 740, "https://doi.org/10.1234/papermagi.2026.001")
    c.drawString(72, 700, "Published in the Journal of internal examples.")
    c.showPage()
    c.drawString(72, 760, "References: doi:10.9999/other.paper")
    c.showPage()
    c.save()

def scan(name, color):
    img = Image.new("RGB", (40, 40), color)
    c = canvas.Canvas(str(OUT / name), invariant=1)
    c.drawImage(ImageReader(img), 0, 0, 500, 500)
    c.showPage()
    c.save()

def japanese():
    pdfmetrics.registerFont(UnicodeCIDFont("HeiseiMin-W3"))
    c = canvas.Canvas(str(OUT / "japanese.pdf"), invariant=1)
    c.setFont("HeiseiMin-W3", 12)
    c.drawString(72, 760, "遺伝子発現の解析と肝臓への送達")
    c.showPage()
    c.save()

def rotated():
    """回転と切り取り（CropBox）のあるページ。"""
    w = PdfWriter()
    for angle in (0, 90, 180, 270):
        page = w.add_page(PdfReader(OUT / "paper.pdf").pages[0])
        page.cropbox.lower_left, page.cropbox.upper_right = (50, 400), (450, 800)
        page.rotate(angle)
    w.write(OUT / "rotated.pdf")

paper(); japanese(); rotated(); scan("scan_red.pdf", "red"); scan("scan_blue.pdf", "blue")
src = OUT / "paper.pdf"

# 1. pypdf: ハイライトを付けて全体を書き直す
w = PdfWriter(clone_from=PdfReader(src))
w.add_annotation(0, Highlight(rect=(72, 755, 330, 772), quad_points=ArrayObject(
    [FloatObject(v) for v in (72, 772, 330, 772, 72, 755, 330, 755)])))
w.write(OUT / "annotated_pypdf.pdf")

# 2. MuPDF: ハイライトとメモを追記保存する
(OUT / "annotated_mupdf.pdf").write_bytes(src.read_bytes())
d2 = pymupdf.open(OUT / "annotated_mupdf.pdf")
page = d2[0]
a = page.add_highlight_annot(page.search_for("siRNA")); a.set_info(content="重要"); a.update()
d2.saveIncr()

# 3. qpdf: 注釈なしで圧縮形式と構造だけ変える
with pikepdf.open(src) as p:
    p.save(OUT / "resaved_qpdf.pdf", object_stream_mode=pikepdf.ObjectStreamMode.generate, recompress_flate=True)
    p.save(OUT / "owner_locked.pdf", encryption=pikepdf.Encryption(owner="secret", user="", R=6,
        allow=pikepdf.Permissions(modify_annotation=False, modify_other=False)))
    p.save(OUT / "owner_locked_rc4.pdf", encryption=pikepdf.Encryption(owner="secret", user="", R=3, aes=False, metadata=False))
    p.save(OUT / "user_locked.pdf", encryption=pikepdf.Encryption(owner="secret", user="open", R=6))
