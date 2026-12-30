# kasumi (霞)

An ultra-lightweight browser engine for AI agents: Rust from scratch, JavaScriptCore, WebDriver BiDi.

AI エージェントが使うための超軽量ブラウザエンジン。

人間が見るための画面は作らない。エージェントに必要なのは、**Chromium と同じアクセシビリティツリー**と、**ぼんやりした画面イメージ**(1280x1024 を 320x256 に縮めた程度)だけ、という割り切りで、CLI や Android (JNI) に組み込める小さなコアを目指す。

- Rust でフルスクラッチ。JS エンジンは JavaScriptCore
- 操作は WebDriver BiDi(サブセット)。プロトコル層は差し替え可能
- 60fps、GPU、ピクセル精度のレイアウト、地図やゲームは対象外
- 普通の React / Next.js のサイトを普通に操作できることがゴール

## 状態

土台だけ。BiDi で接続してタブを作り、JavaScriptCore で式を評価できる。ページの読み込みはまだできない。

## 開発の進め方

1. 人間が「◯◯みたいなサイトを見れるようにして」と頼む。
2. エージェントが要素技術に分解し、ローカルで再現する**フィクスチャ**を作る。
3. 同じフィクスチャを Chromium で開いて**ゴールデン**(a11y ツリーと縮小画像)を採る。
4. kasumi の結果がゴールデンに一致するまで、機能を 1 issue ずつ実装する。

テストはすべて Bun で書く。Bun がフィクスチャを配信し、BiDi クライアントで kasumi を操作する。

```sh
bun install
bun run test
```

Linux では `libjavascriptcoregtk-4.1-dev` と `pkg-config` が必要。

## ドキュメント

- [AGENTS.md](AGENTS.md) — エージェント向けのルール
- [docs/architecture.md](docs/architecture.md) — 層と設計
- [docs/golden.md](docs/golden.md) — ゴールデンの形式
- `.claude/skills/` — 作業の型

## ライセンス

[MIT](LICENSE)。JavaScriptCore は別ライセンス(LGPL)で、kasumi には含めず動的リンクする。
