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

開発の初期。サーバーが HTML を返し、クラシックスクリプト(ES modules ではないもの)で動くページなら、開いて a11y ツリーと画面イメージを取り、クリックやキー入力で操作できる。

できること:

- **読み込み**: `http:` / `https:`(TLS は Linux と macOS)、リダイレクト、gzip / deflate、cookie。iframe は子コンテキストになり、中身は必要になるまで読み込まない
- **HTML と CSS**: HTML のパース(`document.write` を含む)、カスケード、カスタムプロパティ(`var()`)、`@media` / `@supports` / `@layer` / `@container`、入れ子、`:has()`、`::before` / `::after` の生成内容
- **レイアウトと描画**: ブロック、インライン、float、flex、grid、表、位置指定と `z-index`。文字はグリフではなく帯として描く
- **スクリプト**: インライン、外部、`defer`、`async`、スクリプトが挿入したスクリプトとスタイルシート。タイマー、Promise、`fetch`(CORS、ストリーミング)、XMLHttpRequest、履歴(`pushState`)
- **DOM**: ノードの操作、イベント(`onclick="..."` を含む)、フォームと `select` の状態、`MutationObserver`、`IntersectionObserver`、`localStorage` / `sessionStorage`(メモリ上だけ)、`getBoundingClientRect` / `getComputedStyle`
- **BiDi**: `kasumi:accessibility.getTree`、`browsingContext.captureScreenshot`(範囲指定つき)、`script.evaluate` / `script.callFunction`、`browsingContext.locateNodes`、`input.performActions`(クリックとキー入力)、`navigate` / `reload` / `traverseHistory`、`storage`

まだできないこと:

- ES modules(`<script type="module">`、`import`)、WebSocket
- 画像のデコード(大きさだけ確保して灰色の箱になる)、Canvas / WebGL
- UTF-8 以外の文字コード
- `ResizeObserver`
- 箱ごとのスクロール(`overflow`)、スムーズスクロール(文書全体のスクロールは、スクリプトからもホイールでもできる。ビューポートの外もスクロールせずにクリックできる)

Vite でビルドした React の SPA は、ES modules で読み込まれるのでまだ動かない(#22)。Next.js は、Pages Router でビルドした記事サイトの検索・クライアント遷移・操作が通る(`fixtures/next-pages-router`、#109)。App Router(#28)は、まだ通しで確かめていない。対応している BiDi のコマンドと細かい制限は [docs/architecture.md](docs/architecture.md) の「現在の実装範囲」。

## nightly ビルド

1 日 1 回(日本時間の早朝)、main が変わっていれば release ビルドを作り、[`nightly` プレリリース](https://github.com/YusukeIwaki/kasumi/releases/tag/nightly)を置き換えている(`.github/workflows/nightly.yml`)。その環境で全テストを通したものだけを置く。例外は `kasumi-macos-arm64` で、Intel のランナーでクロスコンパイルしており、実行しての確認はしていない(同じソースの `amd64` 版でテストしている)。macOS でテストが落ちた日は、Linux のものだけになる。すぐに欲しいときは、ワークフローを手で実行する。

| ファイル | 動く環境 | 実行時に必要なパッケージ |
| --- | --- | --- |
| `kasumi-linux-{amd64,arm64}-gnu.tar.gz` | Debian 12 以降、Ubuntu 24.04 以降 | `libjavascriptcoregtk-4.1-0`、`ca-certificates` |
| `kasumi-linux-{amd64,arm64}-musl.tar.gz` | Alpine 3.22 以降 | `webkit2gtk-4.1` |
| `kasumi-macos-{arm64,amd64}.tar.gz` | macOS(Apple シリコン、Intel) | なし |

中身は `kasumi` というバイナリ 1 つ。どのコミットのビルドかは `kasumi --version` で分かる。JavaScriptCore と TLS は OS のものを使うので、Linux ではパッケージが要る。`arm64` は、Apple シリコンの Mac の Docker で Rosetta を使わずに動く。

```dockerfile
FROM debian:bookworm-slim
ARG TARGETARCH
RUN apt-get update \
 && apt-get install -y --no-install-recommends libjavascriptcoregtk-4.1-0 ca-certificates \
 && rm -rf /var/lib/apt/lists/*
ADD https://github.com/YusukeIwaki/kasumi/releases/download/nightly/kasumi-linux-${TARGETARCH}-gnu.tar.gz /tmp/kasumi.tar.gz
RUN tar -xzf /tmp/kasumi.tar.gz -C /usr/local/bin && rm /tmp/kasumi.tar.gz
EXPOSE 9222
CMD ["kasumi", "--host", "0.0.0.0", "--port", "9222"]
```

Alpine なら、`FROM alpine:3.22`、`RUN apk add --no-cache webkit2gtk-4.1`、ファイル名の `gnu` を `musl` に替える。macOS では次のとおり。

```sh
curl -fsSL https://github.com/YusukeIwaki/kasumi/releases/download/nightly/kasumi-macos-arm64.tar.gz | tar -xz
./kasumi --port 9222   # BiDi listening on ws://127.0.0.1:9222/session
```

## 300 コンテキスト並列

1 プロセスの中で 300 のページを同時に開いて操作できる軽さを、製品としての価値に据えている。現状の実測(Linux x86_64、release ビルド、`bun tools/many-contexts.ts 300`、2026-12-31):

| | メモリ (RSS) |
| --- | --- |
| 起動直後 | 約 13 MB |
| 空のコンテキスト 300 個 | 約 142 MB |
| 300 個すべてでポータル風のページを開いた状態 | 約 255〜285 MB |
| その 300 個の a11y ツリーを取ったあと | 約 311 MB |

1 コンテキストあたり、空で約 0.43 MB、ページを開いて約 0.9 MB。機能を足すたびに少しずつ増えている(2026-12-30 の時点では、空の 300 個で約 117 MB だった)。

同じコンテキストでナビゲーションを繰り返しても、2 巡目以降は増えない。通信はノンブロッキングなので、応答の遅いサーバーを待っているコンテキストが他を止めることはない。まだ足りないのは、エンジンスレッドの複数化(今は全コンテキストのスクリプトとレイアウトが 1 スレッドで順に動く)。設計は [docs/architecture.md](docs/architecture.md) の「並列と I/O」。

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

Linux では `libjavascriptcoregtk-4.1-dev`、`libssl-dev`、`pkg-config` が必要。テストは `openssl` コマンドで証明書を作る。ゴールデンの採取(`bun run golden <fixture>`)にだけ Chromium が要る(`KASUMI_CHROME` でパスを指定)。

## ドキュメント

- [AGENTS.md](AGENTS.md) — エージェント向けのルール
- [docs/architecture.md](docs/architecture.md) — 層と設計
- [docs/golden.md](docs/golden.md) — ゴールデンの形式
- [docs/chromium-a11y.md](docs/chromium-a11y.md) — Chromium の a11y ツリーについて、ゴールデンから分かった規則
- `.claude/skills/` — 作業の型

## ライセンス

[MIT](LICENSE)。JavaScriptCore は別ライセンス(LGPL)で、kasumi には含めず動的リンクする。

バイナリには [Public Suffix List](https://publicsuffix.org/) を変換した表が入っている。この表は Mozilla Public License 2.0 で提供される([crates/kasumi-engine/src/net/public_suffix_list.md](crates/kasumi-engine/src/net/public_suffix_list.md))。
