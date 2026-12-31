---
name: web-api
description: スクリプトから見える Web API(DOM のメソッドやプロパティ、イベント、window のグローバルなど)を追加・修正するときに使う。
---

# Web API を追加する

仕組みは `docs/engine.md` の「スクリプトと DOM」。始める前に読む。API の形は `crates/kasumi-engine/src/js/prelude.js`、木の読み書きは `crates/kasumi-engine/src/js/mod.rs`。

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
- 仕組みに関わること(ホスト操作の決まり、最初に使われたときに作るものとその増分、Chromium と違う点)を変えたら、同じコミットで `docs/engine.md` を直す。
- API を足したら、`docs/features.md` の「DOM と Web API」(または該当する節)の行を更新する。行が無い API、「対象外」の API は足さずに `needs-human`。
- 未実装の API を、黙って何もしない関数として置かない。置くなら、理由をコメントに書く。
- プレリュードの中でノードの列が要るときは、配列を返す `childrenOf` / `elementsOf` / `queryAll` を使う。`children` や `querySelectorAll` はスクリプト向けの `HTMLCollection` / `NodeList` で、配列のメソッドを持たない。
- 木や属性を変えるときは、ホスト操作を直接呼ばず `insert` / `detach` / `replaceAll` / `setData` / `setAttribute` を通す(`MutationObserver` への記録がここに掛かっている)。
- プレリュードの一番外側に書いたものは、全コンテキストがメモリを払う。使わない文書が多いものは、最初に使われたときに作る関数の中に置く(`makeObservers`、`makeControl` など)。足したら `bun tools/many-contexts.ts` で 1 コンテキストあたりの増分を測る。
