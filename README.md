# kasumi (霞)

An ultra-lightweight browser engine for AI agents: Rust from scratch, JavaScriptCore, WebDriver BiDi.

AI エージェントが、大量のページを同時に読んで操作するためのブラウザ。

人間が見るための画面は作らない。エージェントに返すのは、**Chromium と同じアクセシビリティツリー**と、**ぼんやりした画面イメージ**だけ。その割り切りで、1 プロセスに 300 ページを開いても数百 MB で収まる軽さにしている。

目指しているのはその先で、ツリーから余計なものを削いで ref を振ったスナップショットを渡し、ref で操作を受ける、というエージェント向けのやり取りを、ブラウザ自身の機能として持つこと(これから作る)。Chromium 互換のツリーと WebDriver BiDi は、そのための土台と今の入口。

## 何が違うか

- **Chromium と同じアクセシビリティツリー。** 独自の要約や Markdown ではなく、Chromium が返すのと同じロール・名前・状態の木を返す。Chromium(Playwright や Puppeteer)向けに書いたエージェントのプロンプトやロケータが、そのまま使える。正しさは仕様ではなく Chromium の実挙動で測り、一致をテストしている。
- **300 コンテキストを 1 プロセスで。** ページを開いた状態で 1 コンテキストあたり約 1 MB。遅いサーバーを待つページが、他のページを止めない。
- **操作は本物。** クリックやキー入力は、Chromium と同じ順序のイベントと既定の動作を起こす。React / Next.js のサイトを、利用者と同じ道で操作する。
- **見た目は「どこに何があるか」まで。** レイアウトはするが、文字は帯として描く。1280x1024 を 320x256 に縮めてぼかした程度の絵が得られる。フォント、アニメーション、GPU、Canvas / WebGL は持たない。
- **小さい。** バイナリは 2 MB 未満。Rust でフルスクラッチし、JavaScriptCore と TLS は OS のものを借りる。CLI にも Android(JNI)にも組み込める大きさを保つ。
- **見られるまで、やらない。** 画像はスクリーンショットを撮られるときまで取得しない(予定)。レイアウトは位置が要るときまで計算しない。iframe は触られるまで読み込まない。
- **プロトコルは差し替えられる。** 今の入口は標準の WebDriver BiDi。エンジンはプロトコルを知らないので、MCP などエージェント向けの入口を足していける。

| | kasumi | [Lightpanda](https://github.com/lightpanda-io/browser) | [Servo](https://servo.org/) | ヘッドレス Chromium |
| --- | --- | --- | --- | --- |
| 誰のためか | AI エージェント | AI エージェント、スクレイピング | 人間 | 人間 |
| アクセシビリティツリー | Chromium と同じ木 | 独自の意味ツリー、Markdown | 実装中 | 基準そのもの |
| 見た目 | ぼんやりした画面 | 簡易レイアウト | 正確に描く | 正確に描く |
| 多数のページを同時に | 1 プロセスに 300 | 軽いプロセス | 重い | 重い |

Lightpanda は「描画を捨てて速く軽く」、Servo は「人間のための Web を正しく安全に」。kasumi は「エージェントが Chromium で見るはずだったものを、桁違いに少ないメモリで」。どこまで作るかの線引きは [docs/features.md](docs/features.md) にある。

開発の初期で、まだ動かないサイトが多い(ES modules で読み込まれる SPA など)。いま何が出来て何が出来ないかも [docs/features.md](docs/features.md)。

## Getting Started

ページを開いて、その内容についての質問に AI が答える、という最小の例。

**1. kasumi を起動する**(macOS の例。Linux と Docker は [docs/install.md](docs/install.md))

```sh
curl -fsSL https://github.com/YusukeIwaki/kasumi/releases/download/nightly/kasumi-macos-arm64.tar.gz | tar -xz
./kasumi --port 9222
```

**2. スクリプトを書く**(`read.ts`)

```ts
import Anthropic from "@anthropic-ai/sdk";

const [url, question] = process.argv.slice(2);

// 1. Connect to kasumi over WebDriver BiDi.
const socket = new WebSocket("ws://127.0.0.1:9222/session");
await new Promise((resolve) => socket.addEventListener("open", resolve));
let id = 0;
const replies = new Map<number, (message: any) => void>();
socket.addEventListener("message", (event) => {
  const message = JSON.parse(String(event.data));
  replies.get(message.id)?.(message);
});
const send = (method: string, params = {}) =>
  new Promise<any>((resolve, reject) => {
    replies.set(++id, (m) => (m.type === "success" ? resolve(m.result) : reject(new Error(m.message))));
    socket.send(JSON.stringify({ id, method, params }));
  });

// 2. Open the page and take its accessibility tree: the same tree Chromium gives.
await send("session.new", { capabilities: {} });
const { context } = await send("browsingContext.create", { type: "tab" });
await send("browsingContext.navigate", { context, url, wait: "complete" });
const { root } = await send("kasumi:accessibility.getTree", { context });
socket.close();

// 3. Write the tree as indented text and let the model read it.
const outline = (node: any, depth = 0): string =>
  `${"  ".repeat(depth)}${node.role}${node.name ? ` "${node.name}"` : ""}\n` +
  (node.children ?? []).map((child: any) => outline(child, depth + 1)).join("");

const reply = await new Anthropic().messages.create({
  model: "claude-opus-5-6",
  max_tokens: 16000,
  messages: [{ role: "user", content: `${question}\n\n<page url="${url}">\n${outline(root)}</page>` }],
});
for (const block of reply.content) if (block.type === "text") console.log(block.text);
```

**3. 動かす**

```sh
bun add @anthropic-ai/sdk
ant auth login   # or set ANTHROPIC_API_KEY, ant CLI: https://platform.claude.com/docs/en/cli-sdks-libraries/cli/quickstart
bun read.ts https://news.ycombinator.com/ "いま一番上にある話題を 3 つ教えて"
```

モデルが読んでいるのは、次のようなテキスト。

```
RootWebArea "Hacker News"
  ...
    link "Hacker News"
      StaticText "Hacker News"
    link "new"
      StaticText "new"
    StaticText " | "
    link "past"
      StaticText "past"
  ...
```

ここから先(リンクをクリックする、フォームに入力する、スクリーンショットを撮る、300 ページを同時に開く)も、同じ `send` で WebDriver BiDi のコマンドを送るだけでよい。使えるコマンドは [docs/features.md](docs/features.md) の「WebDriver BiDi」。

## ドキュメント

- [docs/features.md](docs/features.md) — 機能一覧。何を作る範囲とし、いまどこまで出来ているか
- [docs/install.md](docs/install.md) — nightly ビルド、Docker、起動のオプション
- [docs/development.md](docs/development.md) — ビルド、テスト、開発の進め方
- [docs/protocol.md](docs/protocol.md) — プロトコルのアーキテクチャ(エンジンの外: トランスポート、BiDi の翻訳、エンジンとの境界)
- [docs/engine.md](docs/engine.md) — エンジンのアーキテクチャ(エンジンの中: イベントループ、ナビゲーション、スクリプト、スタイル、レイアウト、メモリの計測)
- [docs/golden.md](docs/golden.md) — Chromium と比べる方法(ゴールデンの形式)
- [docs/chromium-a11y.md](docs/chromium-a11y.md) — Chromium の a11y ツリーについて分かった規則
- [AGENTS.md](AGENTS.md) — エージェント向けのルール

## ライセンス

[MIT](LICENSE)。JavaScriptCore は別ライセンス(LGPL)で、kasumi には含めず動的リンクする。

バイナリには [Public Suffix List](https://publicsuffix.org/) を変換した表が入っている。この表は Mozilla Public License 2.0 で提供される([crates/kasumi-engine/src/net/public_suffix_list.md](crates/kasumi-engine/src/net/public_suffix_list.md))。
