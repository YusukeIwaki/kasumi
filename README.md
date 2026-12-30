# kasumi (霞)

An ultra-lightweight browser engine for AI agents: Rust from scratch, JavaScriptCore, WebDriver BiDi.

AI エージェントが使うための超軽量ブラウザエンジン。

人間が見るための画面は作らない。エージェントに必要なのは、**Chromium と同じアクセシビリティツリー**と、**ぼんやりした画面イメージ**(1280x1024 を 320x256 に縮めた程度)だけ、という割り切りで、CLI や Android (JNI) に組み込める小さなコアを目指す。

- Rust でフルスクラッチ。JS エンジンは JavaScriptCore
- 操作は WebDriver BiDi(サブセット)。プロトコル層は差し替え可能
- 60fps、GPU、ピクセル精度のレイアウト、地図やゲームは対象外
- 普通の React / Next.js のサイトを普通に操作できることがゴール
- 1 つの BiDi セッションで 300 の BrowsingContext を並列に動かせることを目標にする

## 状態

開発の初期。静的なページと、スクリプトが DOM を組み立てるページなら、開いて a11y ツリーと画面イメージを取れる。

- できること: `http:` / `https:`(TLS は今のところ Linux だけ)のページを開く。HTML のパース、CSS のカスケード、外部スクリプトとタイマーの実行、DOM API の基本。a11y ツリー(`kasumi:accessibility.getTree`)とスクリーンショット。`script.evaluate` / `script.callFunction`。
- まだできないこと: クリックやキー入力(`input.performActions`)、リンクやフォームによる遷移とリダイレクト、cookie、`fetch` / XMLHttpRequest、ES modules、WebSocket、画像のデコード(灰色の箱になる)、UTF-8 以外の文字コード。

そのため、React / Next.js のサイトはまだ操作できない。対応している BiDi のコマンドと細かい制限は [docs/architecture.md](docs/architecture.md) の「現在の実装範囲」。

## 300 コンテキスト並列

1 プロセスの中で 300 のページを同時に開いて操作できる軽さを、製品としての価値に据えている。現状の実測(Linux x86_64、release ビルド、`bun tools/many-contexts.ts`):

| | メモリ (RSS) |
| --- | --- |
| 起動直後 | 約 11 MB |
| 空のコンテキスト 300 個 | 約 166 MB |
| 300 個すべてでポータル風のページを開いた状態 | 約 265 MB |

ナビゲーションを繰り返しても増え続けない。通信はノンブロッキングなので、応答の遅いサーバーを待っているコンテキストが他を止めることはない。まだ足りないのは、エンジンスレッドの複数化(今は全コンテキストのスクリプトとレイアウトが 1 スレッドで順に動く)。設計は [docs/architecture.md](docs/architecture.md) の「並列と I/O」。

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

Linux では `libjavascriptcoregtk-4.1-dev`、`libssl-dev`、`pkg-config` が必要。テストは `openssl` コマンドで証明書を作る。

## ドキュメント

- [AGENTS.md](AGENTS.md) — エージェント向けのルール
- [docs/architecture.md](docs/architecture.md) — 層と設計
- [docs/golden.md](docs/golden.md) — ゴールデンの形式
- `.claude/skills/` — 作業の型

## ライセンス

[MIT](LICENSE)。JavaScriptCore は別ライセンス(LGPL)で、kasumi には含めず動的リンクする。
