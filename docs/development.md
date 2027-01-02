# 開発の手引き

kasumi を直す・足す人(とエージェント)のための手順。ルールは [AGENTS.md](../AGENTS.md)、何を作るかは [features.md](features.md)、仕組みは、エンジンの外が [protocol.md](protocol.md)、エンジンの中が [engine.md](engine.md)。

## 準備

- Rust(stable)、[Bun](https://bun.sh/)
- Linux: `libjavascriptcoregtk-4.1-dev`、`libssl-dev`、`pkg-config`。テストは `openssl` コマンドで証明書を作る
- macOS: 追加のパッケージは要らない(JavaScriptCore と TLS は OS のもの)。ビルドのあとに署名が要る(下の「macOS での署名」)
- ゴールデンの採取にだけ Chromium が要る(`KASUMI_CHROME` でパスを指定。無ければ `/usr/bin/google-chrome`)

```sh
bun install
cargo build            # target/debug/kasumi
cargo build --release  # target/release/kasumi
```

### macOS での署名

macOS の JavaScriptCore は、`com.apple.security.cs.allow-jit` の entitlement を持つプロセスでしか JIT を使わない。`cargo build` が作ったままのバイナリはリンカーの署名だけなので、スクリプトがすべてインタープリタで動く(単純なループで約 50 倍遅い。[計測](profiling_notes.md#jit))。ビルドのたびに、entitlement(`crates/kasumi/macos.entitlements`)を付けてアドホック署名し直す。証明書は要らない。

```sh
cargo build --release && sh tools/sign-macos.sh target/release/kasumi
```

- `bun run test` は、debug ビルドを署名してからテストする。`cargo build` と `bun test` を別々に走らせるときは、間に `sh tools/sign-macos.sh target/debug/kasumi` を入れる(入れなくてもテストは通るが、配るものと違う動き方になる)。
- cargo はリンクし直すたびに署名を付け直すので、署名はビルドのたびに消える。スクリプトは、署名済みなら何もしない。macOS 以外でも何もしない。
- 時間やメモリを測るときは、署名したかどうかを記録に書く。`bun tools/jit-check.ts [binary]` で JIT が効いているかが分かる。
- JIT を切って比べるには `JSC_useJIT=false` を環境変数に渡す。

## コマンド

```sh
bun run test                        # cargo build して(macOS では署名もして)から全テスト
bun test tests/bidi/script.test.ts  # 1 ファイルだけ(先に cargo build)
bun run golden <fixture>            # Chromium からゴールデンを採取
bun run typecheck
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

push の前に、テスト・clippy・fmt・typecheck をすべて通す。

## 進め方

1. 人間が「◯◯みたいなサイトを見れるようにして」と頼む。
2. エージェントが要素技術に分解し、ローカルで再現する**フィクスチャ**を作る。
3. 同じフィクスチャを Chromium で開いて**ゴールデン**(a11y ツリーと縮小画像)を採る。
4. kasumi の結果がゴールデンに一致するまで、機能を 1 issue ずつ実装する。
5. issue を閉じるコミットで、[features.md](features.md) からその番号を消し、行の記号を直す。

実装の前に、触る側のアーキテクチャ文書([protocol.md](protocol.md) か [engine.md](engine.md))の該当する節を読む。実装で仕組みが変わったら、同じコミットでその節を直す。この 2 つは「あるべき形」を書く文書で、コードがまだそうなっていないところは「未実装」と書いてある。あるべき形に近づけたら、その「未実装」を消す。

作業の型は `.claude/skills/` にある(`site-goal`、`fixture`、`implement-capability`、`bidi-command`、`web-api`)。

## テスト

テストはすべて Bun で書く。Bun がフィクスチャを配信し、BiDi クライアント(`tests/support/bidi.ts`)で kasumi を操作する。外部のネットワークには出ない。

| 場所 | 何を確かめるか |
| --- | --- |
| `tests/bidi/` | BiDi コマンド・イベント単体の振る舞い |
| `tests/golden/` | 各フィクスチャを開いた直後の a11y ツリー、スナップショット、画像が Chromium(スナップショットは Playwright)と一致するか |
| `tests/scenarios/` | エージェントの一連の操作(開く → 探す → クリック → 遷移先を見る)が通るか |
| `tests/support/*.test.ts` | 比較ロジック自体 |

どのテストも、配る release ビルドでも通るように書く(nightly がそうして走らせる)。debug ビルドでしか成り立たないものは、下の「計測ログを読むテスト」の形だけ。

ゴールデンの形式と比較の方法は [golden.md](golden.md)。

### 計測ログを読むテスト

スタイルやレイアウトを「何回したか」は、ページからは見えない。そこで、計測ビルド(debug ビルドか、`kasumi-engine` の `style-trace` フィーチャー付きのビルド)は、`KASUMI_STYLE_TRACE` を渡すと標準エラーに `style compute …`、`style layout …`、`layout lookups …` などの行を出す。これを数えるテストは、配る release ビルドでは成り立たない(行が出ない)。nightly は release ビルドに対して全テストを走らせるので、次の形で書く。

```ts
import { launchTraced, traceTest } from "../support/trace";

traceTest("the sheet is parsed once", async () => {
  const app = await launchTraced();          // KASUMI_STYLE_TRACE=on で起動する
  // …
  await app.waitForStderr(/^style drop /);
  expect(app.stderrLines().filter(line => line.startsWith("style parse "))).toHaveLength(1);
});
```

- この行を読むテストは、`test` ではなく `traceTest` で書き、`launchTraced(mode)` で起動する(`tests/support/trace.ts`)。`launchWithSession` に `KASUMI_STYLE_TRACE` を直接渡さない。同じファイルの、行を読まないテストは `test` のままにする(release ビルドでも走る)。
- ページから見える結果を確かめるテストが、ついでに回数も 1 つ確かめるだけなら、テストは `test` のままにして、その 1 行だけを `if (TRACES) expect(…)` にする。
- `traceTest` は、テストを走らせる側が `KASUMI_NO_TRACE=1` を渡したときだけ skip する。渡すのは nightly(`nightly.yml` と `.github/scripts/test-linux.sh`)だけで、`bun run test` と CI では必ず走る。skip した件数は `bun test` の最後の `n skip` に出る。
- バイナリを調べて自動で skip することはしない。計測ビルドが行を出さなくなったときに、テストが黙って消えるため。代わりに `tests/bidi/trace_build.test.ts` が、`KASUMI_NO_TRACE` の有無とバイナリの実際(行を出すか)が合っていることをどのビルドでも確かめる。
- 計測ビルドに `KASUMI_STYLE_CHECK=<ファイル>`(または `stderr`)を渡すと、DOM の変更のあとのスタイルの部分計算を、そのたびに全体の計算と比べて `style check same` / `style check differs …` を書く。スタイルの部分計算に触ったら、`KASUMI_STYLE_CHECK=/path/to/log bun test` で全テストを走らせ、`differs` が無いことを確かめる([engine.md](engine.md) の「DOM の変更とスタイルの部分計算」)。
- 同じく `KASUMI_LAYOUT_CHECK=<ファイル>`(または `stderr`)を渡すと、DOM の変更のあとに前のレイアウトを使い続けるたび、また前のレイアウトの箱を使い回してレイアウトするたびに、何も使い回さずに全体をレイアウトして比べ、`layout check same` / `layout check differs …` を書く。変更の記録(`dom::Change`)、`style::Damage` の判定、レイアウトが読む属性(`dom::SHOWN_ATTRIBUTES`)、変わったノードの一覧(`Window::stale`)、箱の使い回しの条件(`layout.rs` の `layout_block`)に触ったら、`KASUMI_LAYOUT_CHECK=/path/to/log bun test` で全テストを走らせ、`differs` が無いことを確かめる。
- 手元で release ビルドをテストするとき:

  ```sh
  cargo build --release && sh tools/sign-macos.sh target/release/kasumi
  KASUMI_NO_TRACE=1 KASUMI_BIN=$PWD/target/release/kasumi bun test
  ```

Chromium の実挙動を記録して比べるテスト(`*.cases.ts` と `*.chromium.json`)は、`tools/*-capture.ts` で記録を採り直す。

## 道具

| コマンド | 用途 |
| --- | --- |
| `bun tools/many-contexts.ts [n] [fixture] [path]` | n 個のコンテキストを開いて、メモリと時間を測る |
| `bun tools/jit-check.ts [binary]` | JavaScriptCore の JIT が効いているかを、ループの時間で確かめる |
| `sh tools/sign-macos.sh <binary>...` | macOS で、JIT の entitlement を付けて署名する |
| `bun tools/idle-contexts.ts` | ポーリングするページを多数開いて、CPU を測る |
| `bun tools/image-scores.ts [fixture...]` | 画像のスコアを出し、`*.actual.png` を残す |
| `bun tools/dom-diff.ts <fixture>` | パースした DOM を Chromium と比べる |
| `bun tools/style-time.ts` | スタイル計算の時間を測る |
| `bun tools/layout-time.ts [binary] [fixture] [path] [rounds]` | レイアウト 1 回の時間と、箱を配置した回数を測る(`style-trace` のビルドで) |
| `bun tools/restyle-time.ts [binary] [cards] [rounds]` | DOM を少し変えて寸法を読む 1 回の時間と、計算し直した要素の数を測る(`style-trace` のビルドで) |
| `bun tools/psl-update.ts` | Public Suffix List の表を作り直す(外部に取りに行く) |

## 文書

| 文書 | 内容 | いつ直すか |
| --- | --- | --- |
| [README.md](../README.md) | 何であるか、他との違い、最初の一歩 | 立ち位置か最初の手順が変わったとき。機能の細部は書かない |
| [features.md](features.md) | 機能一覧と状態 | issue を閉じるたび・作るたび |
| [protocol.md](protocol.md) | エンジンの外のアーキテクチャ: トランスポート、BiDi の翻訳、`Engine` との境界、コマンドごとの細部 | `kasumi` / `kasumi-bidi` と、`Engine` の公開メソッド・`Event` を変えるたび。同じコミットで |
| [engine.md](engine.md) | エンジンの中のアーキテクチャ: 言葉、持ち物の関係、イベントループ、各モジュールの仕組み、Chromium や仕様との細かい違い | `kasumi-engine` / `kasumi-js` / `kasumi-tls` の仕組みを変えるたび。同じコミットで |
| [profiling_notes.md](profiling_notes.md) | 性能調査の条件、再現手順、計測結果と考察 | 調査ごとにこのファイルへ追記し、設計や機能の説明から該当する節にリンクする |
| [golden.md](golden.md) | ゴールデンの形式 | 形式を変えたとき(`needs-human`) |
| [chromium-a11y.md](chromium-a11y.md) | Chromium の a11y ツリーについて分かった規則 | 新しい規則が分かったとき |
| [install.md](install.md) | 配布物と入れ方 | 配布の形が変わったとき |
