---
name: web-api
description: スクリプトから見える Web API(DOM のメソッドやプロパティ、イベント、window のグローバルなど)を追加・修正するときに使う。
---

# Web API を追加する

仕組みは `docs/architecture.md` の「スクリプトと DOM」。API の形は `crates/kasumi-engine/src/js/prelude.js`、木の読み書きは `crates/kasumi-engine/src/js/mod.rs`。

## 手順

1. **フィクスチャで定義する。** `fixtures/js-dom` のように、ページ内のスクリプトが API の結果を `log(label, value)` でリストに書き出すページを作り、`bun run golden` で Chromium の結果を採る。期待値を手で書かない。
2. **ゴールデンを読む。** スクリプトが Chromium で最後まで走ったかを確かめる(途中で例外が出ると、以降の行が無いゴールデンができる)。kasumi でしか動かない書き方(配列メソッドを `children` に直接使う、など)をしていないかもここで分かる。
3. **JS だけで書けるなら prelude.js に書く。** 既存のホスト操作の組み合わせで済むものは Rust を触らない。
4. **木やエンジンの状態に触るならホスト操作を足す。** `js/mod.rs` の `call` に分岐を足す。引数と戻り値はプリミティブ(数値、文字列、真偽値、null)だけ。ノードは id、ノードの列は `node_list` の文字列。
5. 仕様が定める例外は、ホスト側で `"NotFoundError: ..."` のように名前を前置きした文字列で返すと、プレリュードが `DOMException` にして投げる。

## ルール

- ページのスクリプトにホスト関数を見せない。プレリュードの外から呼べるのは `__kasumi` の関数だけで、ここには権限の要る操作を置かない。
- ホスト操作の中からスクリプトを評価しない(再入できない)。
- 属性を映すだけのプロパティは `reflect` に 1 行足す。属性と別に状態を持つもの(`input.value` など)は `stateful`。
- 未実装の API を、黙って何もしない関数として置かない。置くなら、レイアウトの結果がスクリプトに届くまでの `getBoundingClientRect` のように理由をコメントに書く。
- コレクション(`children`、`querySelectorAll` の結果)は今は静的な配列。ライブなコレクションに依存するコードは動かない。
