# ZoteroとMendeleyとの比較

2026-12-25に、公式ページの内容と比べた。Zoteroは11.0（2026-12-21）。残りのどれを作るかは、まだ決めていない。

## 追加したほうがよい機能

### 優先度: 高

毎日の作業が減るか、間違いを防げるもの。

| 機能 | どう便利か | ほかのソフト | 作るときの見通し |
| --- | --- | --- | --- |
| **ブラウザからの取り込み** | 論文のページを開いてボタンを押すだけで、書誌情報とPDFが入る。今はPDFを保存してから入れ直すか、DOIをコピーする必要がある | [Zotero Connector][z-start]、[Mendeley Web Importer][m-ref] | ChromeとEdge、Firefoxの拡張機能を作る。ページに書かれたDOIを読み、デスクトップ版に渡す |
| **Mendeleyからの、注釈つきの引っ越し** | ハイライトとコメントを、位置、色、日付のまま移せる。今は書誌情報とPDFだけ | [Zotero][z-mendeley] | 位置つきのデータを読む方法が2つある。Mendeley Desktop（旧版）の手元のデータベースを読むか、ログインして[公式のAPI][m-api]で読む |

### 優先度: 中

使い方によっては大きく効くもの。

| 機能 | どう便利か | ほかのソフト | 作るときの見通し |
| --- | --- | --- | --- |
| **監視フォルダ** | 「ダウンロード」などに保存したPDFが、自動で入る | [Mendeley][m-ref] | フォルダの監視はすでにある。取り込み前に確認するかどうかを決める |
| **条件での検索と、その保存** | 「2020年以降で、著者がA、ハイライトあり」のような一覧を、左の欄に残せる | [Zotero][z-search] | 検索の条件を組み立てる画面と、`library.json` などへの保存 |
| **注釈の書き出し** | ハイライトとメモを、引用つきでまとめてMarkdownやWordに出す。総説やゼミの準備に使える | [Zotero][z-notes]（注釈からノートを作る） | 注釈と引用の処理はすでにある。小さい |
| **固定の引用キー** | LaTeXで書くときに、書き出し直しても `\cite{}` のキーが変わらない。`.bib` を自動で更新することもできる | Zoteroの[Better BibTeX][plugins]（追加機能） | 今は書き出すたびに作るので、同じキーの論文があると変わることがある。キーを論文ごとに保存する |
| **ISBNとarXivの番号での追加** | 書籍と、DOIを使わない分野の論文を番号だけで登録できる | [Zotero][z-add] | 問い合わせ先を2つ足す。小さい |
| **ライブラリ全体への質問** | 「この手法を使った論文はどれ？」のように、論文を選ばずに聞ける | [Mendeley][m-ask] | 今のAIチャットは論文ごと。Claude CodeなどからMCPサーバーを使えば、今でもできる |
| **関連する論文のリンク** | 続報や元の論文どうしを行き来できる | [Zotero][z-related] | 論文のJSONに項目を1つ足す |
| **暗い画面** | 夜に読むときにまぶしくない | [Zotero][z-8]（読書モードとテーマ） | 色は1か所で決めているが、3つの版すべてで直す |

### 優先度: 低

作るのに手間がかかるか、このソフトの目的から離れるもの。必要になってからでよい。

- **macOS版のWord、LibreOffice、Google Docsでの引用**: Zoteroは対応している。使う人が決まってから、1つずつ作る
- **複数の人での共有**: Zoteroの[グループ][z-groups]、Mendeleyのグループ。今も、同期フォルダを共有すれば同じライブラリを使えるが、ハイライトを誰が付けたかは区別できない
- **論文誌の新着（RSS）**: [Zotero][z-feeds]
- **EPUBとWebページの保存と注釈**: [Zotero][z-8]
- **本文の読み上げ**、独立したノート、一覧の印刷用レポート

## 今のPaperMagiにあって、比べたソフトの標準機能にないもの

- 本文の翻訳と、PDFの上での原文との切り替え（Zoteroでは[追加機能][plugins]が要る）
- 手元のAIへの質問（インターネットに論文を送らない）。MendeleyにもAIへの質問はあるが、手元のモデルで動かせるという記載は見つからなかった
- データを自分の同期フォルダやGoogle Driveだけに置くこと。Mendeleyの無料の容量は2GBまで
- 競合コピー（同じファイルを2台で変えたとき）の自動での統合

## おすすめの順番

1. Mendeleyからの、注釈つきの引っ越し。Mendeleyを使っているなら、先に要る
2. ブラウザからの取り込み。いちばん効果が大きいが、拡張機能を別に作って配る必要がある

## この比較から追加したもの

- [公開版のPDFの取得][z-oa]と、[撤回された論文の通知][z-retract]（2026-12-25、`docs/decisions/0023-retraction-and-open-pdf.md`）
- [重複の一覧と統合][z-dup]（2026-12-25、`docs/decisions/0024-merging-duplicates.md`）

## 確認できていないこと

ほかのソフトを実際に動かして比べたのではなく、公式ページと紹介記事を読んで比べた。PaperMagi側の見通しは、今のコードを見た見積もり。

[z-start]: https://www.zotero.org/support/quick_start_guide
[z-add]: https://www.zotero.org/support/adding_items_to_zotero
[z-search]: https://www.zotero.org/support/searching
[z-mendeley]: https://www.zotero.org/support/kb/mendeley_import
[m-api]: https://dev.mendeley.com/methods/
[z-dup]: https://www.zotero.org/support/duplicate_detection
[z-related]: https://www.zotero.org/support/related
[z-notes]: https://www.zotero.org/support/notes
[z-feeds]: https://www.zotero.org/support/feeds
[z-groups]: https://www.zotero.org/support/groups
[z-8]: https://www.zotero.org/blog/zotero-8/
[z-oa]: https://www.zotero.org/blog/improved-pdf-retrieval-with-unpaywall-integration/
[z-retract]: https://www.zotero.org/blog/retracted-item-notifications/
[m-ref]: https://www.mendeley.com/reference-management/reference-manager
[m-ask]: https://www.elsevier.support/mendeley/answer/mendeley-ai-ask-my-library-frequently-asked-questions-
[plugins]: https://effortlessacademic.com/the-best-zotero-plugins-for-2026/
