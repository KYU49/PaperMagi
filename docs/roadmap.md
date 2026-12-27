# 進み具合

## Phase 1: Core & Storage

- [x] `StorageBackend` / `SyncCoordinator`
- [x] JSONの読み書きと、SQLiteキャッシュ（FTS5）
- [x] 競合コピーの統合
- [x] PDFの取り込み、DOI / PMIDの検出、重複検知、統合
- [x] 書誌情報の取得（Crossref / PubMed / Semantic Scholar）
- [x] 撤回された論文の通知と、公開版のPDFの取得（`decisions/0023-retraction-and-open-pdf.md`）
- [x] 重複の一覧と統合、PDFの横に出す論文全体へのコメント（`decisions/0024-merging-duplicates.md`）
- [x] PDFの名前の書式（プリセットと自作の書式）
- [x] `AGENTS.md` の自動生成
- [x] 動作確認用CLI
- [x] 実際のAPIとの通信確認（`10.1038/nature12373`。CLIと画面の両方。保存した応答でのテストは `core/tests/crossref_real.rs`）
- [x] wasm32でのビルド確認
- [ ] macOSでのテスト（WindowsとLinuxは成功）
- [ ] 実際の論文と同期フォルダでの確認

## Phase 2: 画面とPDF

- [x] pdfiumでの表示とテキスト抽出（日本語PDFの問題も解消）
- [x] 標準フォルダ、階層ラベル、ドラッグでのラベル付け
- [x] 一覧（並べ替え、検索、複数選択、複数のマーク、あとで読む、最近追加した）とゴミ箱
- [x] デザイン（論文リストの固定タブ、アコーディオン、注釈の引き出し線）
- [x] 日本語と英語の表示
- [x] 中国語（簡体字）と韓国語の表示
- [ ] 中国語と韓国語の文言を、母語話者に確認してもらう
- [x] 暗い配色、面の色分け、2行の題名と最後の著者、列の幅の変更、取り込めなかったファイルの一覧（`decisions/0027-appearance.md`）
- [x] 論文のタブ、連続スクロール、拡大縮小、目次、本文と補足の切り替え
- [x] PDFを1つずつゴミ箱に移動、既定のアプリやフォルダで開く（`decisions/0012-trash-one-pdf.md`）
- [x] 読んでいた位置の保存と復元
- [x] 開いていたタブと分類の復元、引用文献の一覧、移動した先の点滅、押した注釈の強調、本文と補足の入れ替え（`decisions/0028-reading.md`）
- [x] 引用文献を押すと文献情報を出し、アプリ内かブラウザで開く。抄録は翻訳できる（`decisions/0028-reading.md`）
- [x] 起動してすぐに一覧を出し、保存先は裏で調べる（`decisions/0029-startup.md`）
- [x] 論文の右クリックメニュー（まとめて開く、表示中のラベルを外すなど）、ラベルの並べ替え、分類の折り畳み
- [ ] 引用文献の一覧の確認: いろいろな雑誌（5誌では、全件を読み取れた）
- [x] PDF内検索（強調、Enterで移動、大文字小文字、正規表現、履歴）
- [x] PDFの名前の設定、DOI / PMIDからの追加、重複の選択
- [x] 変換している文節の強調（`desktop/src/ime.rs`）。LinuxのX11だけは、GPUIが文節の情報を捨てているので出せない
- [ ] 文節の強調の確認: macOSと、LinuxのWayland
- [ ] **macOSでの起動確認**（LinuxとWindowsは起動を確認）
- [x] テキスト選択、ハイライト、囲み、ピン、メモ、PDFへの書き込み、他のアプリの注釈の取り込み（`decisions/0009-annotations.md`）
- [ ] 書き込んだ注釈を、Adobe AcrobatやmacOSのプレビュー、スマホのアプリで確認（Firefoxでは確認済み）
- [x] 開いている間に他のアプリで変わったPDFの読み直し（30秒ごとと、ウィンドウに戻ったとき）
- [x] 書誌情報の手直し、DOI / PMIDからの自動入力
- [x] 左の欄からのラベルの追加と削除
- [x] ラベルの並べ替えと名前の変更（`decisions/0013-moving-labels.md`）
- [x] コマンドパレット（Ctrl+K）、見開き表示
- [x] フォルダの変更監視（約1秒で反映。知らせが届かないフォルダのために、30秒ごとと、ウィンドウに戻ったときにも確認）

## Phase 3: 引用とAI

- [x] 引用のコピー（CSL、13種類の書式と `.csl` の追加）、BibTeX / RIS / CSL-JSONの書き出し（`decisions/0010-citation.md`）
- [x] BibTeX / RIS / CSL-JSONの取り込み（`decisions/0011-reference-import.md`）
- [x] Mendeley Desktopからの、PDFと注釈つきの取り込み（`decisions/0025-mendeley.md`）
- [x] PDFのない注釈の保留と、PDFを追加したときの付け直し、PDF以外のファイル（`decisions/0026-attachments.md`）
- [ ] 取り込みの確認: Zotero、Mendeley、EndNoteから実際に書き出したファイル
- [x] 文献ファイルに書かれたPDFと、Mendeley・JabRefのコレクションの取り込み
- [x] 論文全体のメモと、文献ファイルのキーワードとメモの取り込み
- [x] MCPサーバー（`decisions/0014-mcp-server.md`）
- [x] 論文ごとのAIチャット（`decisions/0015-ai-chat.md`）
- [x] AIに頼んで、本文にハイライトとコメントを付ける
- [ ] AIチャットの確認: LM Studio、Ollama、OpenAIとの接続（llama-serverとGemma 4 E4Bでは確認済み）
- [x] MCPサーバーの確認: 手元のモデル（Gemma 4 E4B）が、自分で検索と本文の読み取りを選んで答えた
- [ ] MCPサーバーの確認: Claude Codeでの会話（接続と、4つの道具の認識は確認済み）
- [x] 本文の翻訳、翻訳モデルのダウンロード、llama-serverの起動（`decisions/0016-translation.md`）
- [ ] 翻訳の確認: いろいろな雑誌の論文での段落の切り出し、macOSとLinux、2Bと8Bのモデル
- [x] 題名と抄録の翻訳（`decisions/0016-translation.md`）
- [x] AIチャットに使うモデルのダウンロードと起動
- [x] プロキシと、OSに登録された証明書（`decisions/0020-proxy.md`）。模擬のプロキシで確認済み
- [ ] プロキシの確認: 実際の大学や会社のネットワーク

## Phase 4: Web版

- [x] PC版のChromeとEdgeで動くWeb版（`decisions/0017-web.md`）。論文の整理、検索、PDFの表示、注釈、引用、取り込み、訳文の表示
- [x] Edgeでの確認（取り込み、表示、注釈の書き込み）
- [x] Chromeに内蔵された翻訳での、本文・題名・抄録の翻訳（`decisions/0032-browser-translation.md`）
- [ ] Edgeでの翻訳の確認
- [x] https://papermagi.ejapon.icu での公開（`decisions/0031-web-site.md`）
- [ ] Web版の確認: 実際の同期フォルダ、macOSのChrome
- [x] Google Drive APIでの接続（`decisions/0018-google-drive.md`）。Web版とデスクトップ版。模擬のGoogleで確認済み
- [x] Firefoxでの確認（模擬のGoogleへのログイン、表示、注釈）
- [ ] Google Driveの確認: 本物のGoogle Cloud、Safari
- [x] ClaudeのArtifactで動くWeb版の試作（`decisions/0019-artifact.md`）。論文はブラウザの中に保存する
- [x] Android版（`decisions/0022-android.md`）。仮想の端末で確認済み
- [ ] Android版の確認: 実際のスマホ、本物のGoogle Drive

## Phase 5: Wordとの連携

EndNoteのように、Wordの中で文献を引用できるようにする（`decisions/0021-word.md`）。Windowsのデスクトップ版だけ。

- [x] 文章の任意の場所に、引用番号を入れる
- [x] 同じ場所に複数の文献を入れる
- [x] 連番を `1–3` のようにまとめる。まとめるかどうかは手動で設定できる
- [x] 指定した場所に、引用した文献の一覧を、選んだ論文誌の書式で自動で作る
- [x] 引用の追加、削除、順番の変更に合わせて、番号と一覧を付け直す
- [ ] 実際に書いている長い論文での確認
- [ ] macOS版のWord（Office.jsのアドインが必要）

## 次の候補

ZoteroとMendeleyとの比較から選んだ機能の一覧は、[comparison.md](comparison.md) にある。どれを作るかは未定。
