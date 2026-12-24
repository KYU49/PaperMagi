# 0002: ストレージと同期を抽象化し、最初から非同期にする

**状態:** 採用（2026-12-24）

`StorageBackend`（ファイルI/O）と `SyncCoordinator`（変更検知と取得）をTraitとして分ける。**実装が1つしかなくても、削除・統合しない。**

- 将来のWeb版はFile System Access API、Android版はSAFやクラウドAPIとLRUキャッシュを使う。ファイルが常に手元にあるとは限らない。
- WebのファイルAPIは非同期なので、Traitも最初から非同期にする。同期型で作ると、Web版で呼び出し側まで全面的な書き直しになる。
- `FileMeta::revision` は「変わったかどうか」の比較にだけ使う。ローカルでは更新日時とサイズ、クラウドではETagなどになる。
- PDFを開く前に `ensure_local` を呼ぶ。デスクトップ版では何もしないが、Android版ではここでダウンロードする。

`MemoryBackend` は、業務ロジックがTraitだけに依存していることをテストで確かめるために置いている。
