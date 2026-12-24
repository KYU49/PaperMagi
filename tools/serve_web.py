"""Web版を、このPCの中だけで開けるように配る。

    python serve_web.py [--no-open]

`tools/build_web.py --out DIR` が、配布用のファイル（`files/`）と一緒に置く。
ブラウザは、選んだフォルダの許可や設定をアドレスごとに覚えるので、番号を変えない。
"""

import sys
import urllib.request
import webbrowser
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

PORT = 38417
URL = f"http://127.0.0.1:{PORT}/"
FILES = Path(__file__).resolve().parent / "files"


class Handler(SimpleHTTPRequestHandler):
    # Windowsでは、レジストリの設定で種類が変わることがある
    extensions_map = {
        ".html": "text/html; charset=utf-8",
        ".js": "text/javascript; charset=utf-8",
        ".css": "text/css; charset=utf-8",
        ".wasm": "application/wasm",
        ".woff2": "font/woff2",
        ".woff": "font/woff",
        "": "application/octet-stream",
    }

    def end_headers(self):
        # `assets/` の名前は中身から付けるので、変わらない
        fixed = self.path.startswith("/assets/")
        self.send_header(
            "Cache-Control", "max-age=31536000, immutable" if fixed else "no-cache"
        )
        self.send_header("X-Content-Type-Options", "nosniff")
        super().end_headers()

    def log_message(self, *args):
        pass


class Server(ThreadingHTTPServer):
    # Windowsでは、使用中の番号でも開けてしまうのを防ぐ
    allow_reuse_address = sys.platform != "win32"
    daemon_threads = True


def running() -> bool:
    """もう1つ起動したとき。"""
    try:
        with urllib.request.urlopen(URL, timeout=2) as r:
            return b"<title>PaperMagi</title>" in r.read()
    except OSError:
        return False


def main():
    show = "--no-open" not in sys.argv
    if not (FILES / "index.html").exists():
        sys.exit(f"{FILES} がありません。tools/build_web.py --out で作ってください。")
    try:
        server = Server(("127.0.0.1", PORT), partial(Handler, directory=str(FILES)))
    except OSError as e:
        if not running():
            sys.exit(f"{URL} を開けません: {e}")
        if show:
            webbrowser.open(URL)
        return
    print(f"PaperMagi: {URL}\nこの画面を閉じると終了します。", flush=True)
    if show:
        webbrowser.open(URL)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
