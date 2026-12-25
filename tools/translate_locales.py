#!/usr/bin/env python3
"""画面の文言を、手元で動かすPLaMo 3 Translateで翻訳する。

`locales/ja.toml` にあって、対象の言語のファイルにない項目だけを訳す。手で直した訳は変えない。
通信する相手は、手元のllama-serverだけ。Pythonの標準ライブラリだけで動く（3.11以降）。

準備（8Bは約5.3GB。軽くしたければ2Bや0.8Bでもよい）:
    pip install -U huggingface_hub
    hf download pfnet/plamo-3-translate-8b-GGUF plamo-3-translate-8b-Q4_K_M.gguf --local-dir plamo
    llama-server -m plamo/plamo-3-translate-8b-Q4_K_M.gguf -c 16384 --port 8000 \\
        --alias plamo-3-translate --jinja --no-prefill-assistant

使い方:
    python tools/translate_locales.py zh-CN ko
    cargo test -p papermagi-core --test locales

訳し直したい項目は、対象のファイルからその行を消して、もう一度実行する。
モデルの利用条件（PLaMoコミュニティライセンス）は、使う前に確認すること。
"""

import argparse
import json
import re
import sys
import tomllib
import urllib.request
from pathlib import Path

LOCALES = Path(__file__).resolve().parent.parent / "locales"

# ファイル名 → (PLaMoの言語コード、その言語での名前)
TARGETS = {
    "zh-CN": ("zh-hans", "简体中文"),
    "zh-TW": ("zh-hant", "繁體中文"),
    "ko": ("ko", "한국어"),
}
# 訳さずに決めておく項目（日付の並び）
FIXED = {
    "zh-CN": {"date.this_year": "%-m/%-d", "date.other_year": "%Y/%-m/%-d"},
    "zh-TW": {"date.this_year": "%-m/%-d", "date.other_year": "%Y/%-m/%-d"},
    "ko": {"date.this_year": "%-m/%-d", "date.other_year": "%Y/%-m/%-d"},
}
# 値に置き換わる部分と、ファイル名の書式の部分。訳文にもそのまま残っている必要がある
KEEP = re.compile(r"%?\{[^}]*\}+")


def load(name):
    path = LOCALES / f"{name}.toml"
    if not path.exists():
        return {}
    table = tomllib.loads(path.read_text(encoding="utf-8"))
    return {f"{s}.{k}": v for s, m in table.items() for k, v in m.items()}


def translate(server, text, english, lang):
    body = {
        "model": "plamo-3-translate",
        "messages": [{"role": "user", "content": text}],
        "temperature": 0,
        "max_tokens": 512,
        "stop": ["<|plamo:tag|>", "<|plamo:bos|>"],
        "chat_template_kwargs": {
            "source_lang": "ja",
            "target_lang": lang,
            # 短い文言は意味が決まりにくいので、英語の文言も渡す
            "context": f"論文管理ソフトの画面に出す文言。英語版では「{english}」",
        },
    }
    request = urllib.request.Request(
        f"{server}/v1/chat/completions",
        json.dumps(body).encode(),
        {"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=300) as r:
        return json.load(r)["choices"][0]["message"]["content"].strip()


def save(name, messages, order):
    out = [f"# {TARGETS[name][1]}。訳のない項目は tools/translate_locales.py で足せる。手で直してよい。"]
    section = None
    for key in order:
        if key not in messages:
            continue
        s, k = key.split(".")
        if s != section:
            out += ["", f"[{s}]"]
            section = s
        out.append(f"{k} = {json.dumps(messages[key], ensure_ascii=False)}")
    (LOCALES / f"{name}.toml").write_text("\n".join(out) + "\n", encoding="utf-8")


def main():
    p = argparse.ArgumentParser(description="画面の文言をPLaMoで翻訳する")
    p.add_argument("languages", nargs="+", choices=sorted(TARGETS))
    p.add_argument("--server", default="http://127.0.0.1:8000")
    args = p.parse_args()
    ja, en = load("ja"), load("en")
    problems = 0
    for name in args.languages:
        code, native = TARGETS[name]
        messages = load(name)
        messages.setdefault("language.name", native)
        for key, text in FIXED[name].items():
            messages.setdefault(key, text)
        todo = [k for k in ja if k not in messages]
        print(f"{name}: {len(todo)}件を翻訳します")
        for key in todo:
            result = translate(args.server, ja[key], en[key], code)
            if not result or sorted(KEEP.findall(result)) != sorted(KEEP.findall(ja[key])):
                # 抜けている項目は、画面では英語で出る
                print(f"  飛ばしました {key}: {ja[key]!r} -> {result!r}", file=sys.stderr)
                problems += 1
                continue
            messages[key] = result
            print(f"  {key}: {result}")
            # 途中で止めても続きから再開できるように、1件ごとに書く
            save(name, messages, ja)
        save(name, messages, ja)
    if problems:
        print(f"{problems}件は、手で訳してください", file=sys.stderr)


if __name__ == "__main__":
    main()
