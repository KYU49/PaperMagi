"""Web版をCloudflareに公開する（設定は web/wrangler.jsonc）。

    python tools/deploy_web.py [--dry-run]

先に `npx wrangler login` でログインしておく。ほかの場所にあるwranglerを使うときは、
環境変数 PAPERMAGI_WRANGLER に `wrangler.js` の場所を入れる。
"""

import os
import shutil
import subprocess
import sys

from release import APP, ROOT, SOURCE, WASM, build_web, crates, modules, notices, private

SITE = ROOT / "target" / "site"


def main():
    build_web()
    shutil.rmtree(SITE, ignore_errors=True)
    shutil.copytree(APP / "dist", SITE)
    shutil.copy(ROOT / "web" / "_headers", SITE)
    licenses = SITE / "licenses"
    licenses.mkdir()
    shutil.copy(ROOT / "LICENSE", licenses / "LICENSE.txt")
    (licenses / "source.txt").write_text(f"ソースコード: {SOURCE}\n", "utf-8")
    text = notices(crates(WASM, "papermagi-web") + modules())
    (licenses / "third-party.txt").write_text(text, "utf-8")
    if found := [f.name for f in SITE.rglob("*") if f.is_file() and private(f)]:
        sys.exit(f"ユーザー名が入っているので、止めました: {', '.join(found)}")

    if path := os.environ.get("PAPERMAGI_WRANGLER"):
        tool = [shutil.which("node"), path]
    else:
        tool = [shutil.which("npx"), "wrangler"]
    subprocess.run([*tool, "deploy", *sys.argv[1:]], cwd=ROOT / "web", check=True)


if __name__ == "__main__":
    main()
