---
name: bidi-command
description: WebDriver BiDi のコマンドやイベント、または kasumi: 拡張コマンドを追加・変更するときに使う。
---

# BiDi コマンド・イベントを追加する

BiDi は kasumi の第一プロトコルだが、唯一とは限らない。**BiDi 層は翻訳だけ**をし、ブラウザの振る舞いは `kasumi-engine` に置く。

仕組みは `docs/protocol.md`。始める前に読み、終わるときに直す。

## 手順

1. 仕様(https://w3c.github.io/webdriver-bidi/)の該当コマンドを読む。パラメータ、戻り値、エラーコード、発火するイベントを把握する。
2. `tests/bidi/<module>.test.ts` にテストを書く。正常系と、仕様が定めるエラー(`invalid argument`, `no such frame` など)を含める。
3. エンジンに必要な操作が無ければ、`kasumi_engine::Engine` にメソッドを足す。引数と戻り値は Rust の型で、BiDi の名前や JSON を使わない。「別のプロトコルからも同じメソッドを呼べるか」で判断する。
4. `crates/kasumi-bidi/src/modules/<module>.rs` の `dispatch` に分岐を足し、パラメータの検証(`params.rs`)、エンジン呼び出し、結果の JSON 化だけを書く。
5. イベントは `kasumi_engine::Event` に足し、`events.rs` の `EVENTS` と `to_bidi` に対応を書く。

## ルール

- サブセット実装でよいが、**実装した範囲は仕様どおり**にする。未対応のパラメータを黙って無視しない。意味が変わるものは `invalid argument` か `unsupported operation` を返す。
- 未実装のコマンドは `unknown command`。
- 標準に無い機能は `kasumi:` プレフィックスの拡張モジュールにする(例: `kasumi:accessibility.getTree`)。標準モジュールに独自コマンドやフィールドを足さない。拡張を足したら `docs/protocol.md` の一覧に追記する。
- コマンドやイベントを足したら、`docs/features.md` の「WebDriver BiDi」の表を更新する。
- 同じコミットで `docs/protocol.md` を直す: 「エンジンとの境界」の対応表(`Engine` のメソッドや `Event` を足したとき)、「コマンドごとの細部」(Chromium や仕様との違い、未対応のパラメータ)、解消した「未実装」。エンジンの中の仕組みを変えたなら `docs/engine.md` も。
- 新しいトランスポートやプロトコルを足すときも、`Session` の形(`handle_message` はテキスト、`handle_notice` はエンジンからの通知を受けて、送るテキストを返す)を保つ。
- 通信を待つコマンドは、セッションのスレッドで待たない。`browsingContext.navigate` のように、エンジンのコールバックから `Session::answer_later` で後から応答する。
