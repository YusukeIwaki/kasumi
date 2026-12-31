---
name: fixture
description: fixtures/ 配下のフィクスチャ(Bun で配信するローカルの再現コンテンツ)と Chromium のゴールデンを新規作成・更新するときに使う。ゴールデンが Chromium の更新で変わったときにも使う。
---

# フィクスチャとゴールデン

形式の定義は `docs/golden.md`。ここは作り方と判断基準。

## 作る

```
fixtures/<name>/
  fixture.json      説明、ページ一覧、期待(pass / failing)
  site/             静的ファイル。"/" は site/index.html
  server.ts         任意。動的な応答(cookie, リダイレクト, 認証, API)が要るときだけ
  golden/           bun run golden が書く。手で触らない
```

1. 名前は試す要素技術を表すケバブケース(`flex-row-wrap`, `cookie-session`, `react-counter`)。サイト名は付けない。
2. `fixture.json` の `description` に「何を確かめるフィクスチャか」を1文で書く。新規ページは `a11y` も `image` も `failing` で始める。
3. コンテンツは最小にする。確かめたい技術以外(装飾の CSS、無関係な要素)を入れない。
4. 外部リソースを参照しない。フォント、CDN、画像もフィクスチャ内に置く。ビルドが必要なもの(React など)は**ビルド済みの成果物**を `site/` に置き、ソースと再生成手順を `fixtures/<name>/README.md` に書く。
5. `bun run golden <name>` で採取する。
6. `golden/<page>.a11y.txt` と `golden/<page>.png` を**自分の目で確認する**。意図した要素技術がツリーや画像に現れていなければ、そのフィクスチャは何も試していない。
7. `bun run test` が通る(`failing` のページは失敗している間テストが通る)。

## 良いフィクスチャの条件

- 失敗の原因が1つに絞れる。
- 時刻・乱数・アニメーション・ネットワークの順序に依存しない。採取を2回走らせて同じゴールデンになる。
- 操作を伴うものは、ゴールデン比較ではなく `tests/` に BiDi テストを書き、操作後の a11y ツリーを検証する。
- 時間で内容が変わるページ(タイマー、`fetch` の結果で書き換わるページなど)は、そのページ自体のゴールデンを作らない。書き換わり終えた状態を最初から持つページを別に用意してそのゴールデンを採り、BiDi テストで「ページが用意した Promise を `awaitPromise: true` で待つ → そのゴールデンと比べる」とする(例: `fixtures/js-timers` と `tests/bidi/timers.test.ts`)。採取のときに、Chromium で 2 つのページが同じツリーになることを一度確かめる。

## 更新する

- フィクスチャの内容を変えたら、同じ PR で採取し直す。
- Chromium のバージョン差でゴールデンが変わった場合は、**機能の PR と分けて**ゴールデン更新だけの PR にし、差分の理由を本文に書く。
- 正規化ルール(`tests/support/a11y.ts`)や画像比較(`tests/support/image.ts`)を変えると全フィクスチャに効く。これは `needs-human`。
