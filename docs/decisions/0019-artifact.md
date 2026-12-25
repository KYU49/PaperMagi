# 0019: ClaudeのArtifactで動かすWeb版

**状態:** 試作（2026-12-25）。`web/app/src/artifact.ts`、`web/app/src/zip.ts`、`python tools/build_web.py --artifact`

Web版を、claude.aiのArtifactとしても開けるようにする。サイトを用意しなくても使える。

- **論文は、ブラウザの中（OPFS）に保存する。** Artifactの中では、外部との通信と、手元のフォルダを開くことが禁止されている。このため、Google Driveや同期フォルダにはつなげない。`StorageBackend` は、手元のフォルダのときと同じものを使う。
- **手元のライブラリの読み込みと、ZIPでの書き出しを付ける。** 中に入れた論文を取り出せるようにするため。読み込むときは、同じファイルがあれば新しい方を残す。
- **使えない機能は出さない。** Google Driveへの接続、DOI・PMIDでの追加、書誌情報の自動入力。PDFを追加すると、題名はファイル名になる。
- **claude.aiのGoogle Driveコネクタは使わない。** ファイルの中身を上書きできず、ほかで作ったファイルの変更を断られることがあるため。
- **フォントはGoogle Fontsから読む。** 300個以上に分かれているので、一緒に載せると手間がかかる。
- 保存（ZIP、BibTeXなど）はArtifactの `downloads` を通す。使えない拡張子（`.bib` など）には、`.txt` を付ける。
