# ゴールデン

kasumi の正しさは「同じページを Chromium で開いたときと同じか」で測る。その記録がゴールデン。

## 何を比べるか

| | ファイル | 一致の基準 |
| --- | --- | --- |
| アクセシビリティツリー | `golden/<page>.a11y.txt` | 正規化後のテキストが**完全一致** |
| エージェント向けスナップショット | `golden/<page>.snapshot.yml` | テキストが**完全一致** |
| 見た目 | `golden/<page>.png` (320x256) | ぼかした上での差が `imageThreshold` 以下 |

## fixture.json

```json
{
  "description": "何を確かめるフィクスチャか",
  "pages": [
    { "name": "index", "path": "/", "a11y": "failing", "image": "failing", "snapshot": "failing", "imageThreshold": 0.3 }
  ]
}
```

- `a11y` / `image` / `snapshot`: `pass` は一致が必須。`failing` はまだ一致しないことが分かっている状態で、**一致するとテストが失敗する**(`pass` に書き換える合図)。
- `imageThreshold`: 省略時は `tests/support/image.ts` の `DEFAULT_THRESHOLD`。

## アクセシビリティツリーの形式

1 行 1 ノード、子は 2 スペースのインデント。

```
RootWebArea "Hello static" focused
  heading "Hello, kasumi" level=1
    StaticText "Hello, kasumi"
  button "Press me"
    StaticText "Press me"
```

`ロール "名前" value="値" プロパティ…`。名前と値は空なら省略。プロパティは決まった一覧(`tests/support/a11y.ts` の `PROPERTIES`)だけを、真なら名前だけ、値があれば `名前=値` で出す。偽は出さない。

Chromium 側は CDP の `Accessibility.getFullAXTree`、kasumi 側は `kasumi:accessibility.getTree` から作り、どちらも同じ正規化を通す。

### 正規化

Chromium のツリーをそのまま要求すると、kasumi が保証しない細部まで一致させることになる。次の2点だけ緩めている。

1. `InlineTextBox` と `LineBreak` は捨てる。行の折り返し位置に依存するため。
2. 名前の無い `generic` / `none` は取り除き、子を親に繋ぐ。Chromium がどの `div` を無視するかの細かい規則を、当面は追わないため。

緩めた分だけ Chromium との差を見逃す。厳しくする方向の変更は歓迎だが、全フィクスチャに影響するので人間の判断を仰ぐ。

## エージェント向けスナップショットの形式

`kasumi:agent.snapshot` が返す YAML。正解は Playwright の `page.ariaSnapshot({ mode: "ai" })` を Chromium で取ったもの(#175 の決定)。正規化はしない。

```
- generic [active] [ref=e1]:
  - heading "Example" [level=1] [ref=e2]
  - link "More" [ref=e3] [cursor=pointer]:
    - /url: /more
```

Playwright のバージョンで出力が変わるので、`package.json` の `playwright-core` は版を固定してある。上げるときは、ゴールデン更新だけの PR にする。

## 画像の比較

1. kasumi のスクリーンショット(1280x1024)を 320x256 に平均縮小する。
2. 両方をグレースケールにして強くぼかす。
3. スコア = 差の総和 ÷ 両画像の「インク量」の総和。インク量は、ゴールデンの背景色(中央値)からの距離。

0 は同一、1 はまったく重ならない(中身のあるページに対して白紙を返すと 1)。内容の量に対する相対値なので、ほとんど白いページでも白紙では通らない。文字の形は見ておらず、「どこに何がどのくらいの濃さであるか」だけを見ている。

## 採取

```sh
bun run golden <fixture>...
bun run golden --all
bun run golden --snapshot --all   # スナップショットだけを取り直す(ツリーと画像は触らない)
```

Chromium は `KASUMI_CHROME`、無ければ `/usr/bin/google-chrome`。フォントや Chromium のバージョンで画像は少し変わるが、比較が粗いので通常は問題にならない。a11y ツリーが変わった場合は、機能の変更と分けてゴールデン更新だけの PR にする。
