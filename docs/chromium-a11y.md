# Chromium の a11y ツリーについて分かったこと

仕様(HTML-AAM, ARIA, AccName)からは読み取れず、ゴールデンや Chromium での実験から分かった規則。実装は `crates/kasumi-engine/src/a11y/`。新しく分かったことはここに足す。

## ノードが出るかどうか

- `p` は、**直下にインラインの内容が並んでいるブロック**のときだけ `paragraph` になる。空の `p`、ブロックの子を持つ `p`、`display: inline` の `p` は出ない(中身だけが出る)。`display: inline-block` の `p` は出る。`display: flex` の `p` は出ない。
- `tbody` は出ない(行が `table` の直下に並ぶ)。ただし **`id` を持つ `tbody` は `rowgroup` として出る**。`thead` と `tfoot` は常に `rowgroup`。
- `alt=""` の `img` は出ない。`alt` 属性が無い `img` は名前なしの `image` として出る。
- 名前の無い `section` と `role="region"` はランドマークにならない。名前の無い `form` は `form` として出る。
- `visibility: hidden` の要素は出ないが、子孫が `visible` に戻していればその部分は出る。
- チェックボックスやラジオボタンに結び付いた `label` は、**ラベル自身もその中のテキストも出ない**(コントロールの名前と重複するため)。テキスト入力などに結び付いた `label` は `LabelText` として出る。
- インラインブロックの箱(ボタン、入力欄など)や `svg` に隣り合う**空白だけのテキスト**は出ない。リンクや画像(`img`)に隣り合う空白は `StaticText " "` として出る。
- インラインの `svg` は、中に出すものが無ければ名前なしの `image`、あれば `SvgRoot`(`role` があればそのロール)。中で出るのは `text` の文字(`StaticText`)と `foreignObject` の中の HTML だけで、図形、`title`、`desc`、`text` の外の文字は出ない。
- `br` は `LineBreak`、行ボックスは `InlineTextBox` になるが、どちらも正規化で落としている。

## ロール

- `header` / `footer` は、`article` `aside` `main` `nav` `section` の中では `sectionheader` / `sectionfooter`。外では `banner` / `contentinfo`。
- `th` は、`scope` があればそれに従う。無ければ、`thead` の中か、行のセルがすべて `th` なら `columnheader`、それ以外は `rowheader`。
- `caption` `thead` `tfoot` `th` などを持たない表は**レイアウト用の表**とみなされ、`LayoutTable` / `LayoutTableRow` / `LayoutTableCell` になる。`aria-label` を付けても変わらない。それらが無くても、セルの半数以上に枠線があるか、表と違う背景色が付いていればデータ用の表になる(セルが 1 つだけの表を除く)。
- `display: list-item` の要素は、タグに関係なく `listitem` になる。
- リストマーカーは、持ち主が `listitem` のときだけ `ListMarker`。`role` で別のロールになった `li` では、同じ文字列が `StaticText` として出る。
- `select` は `combobox` > `MenuListPopup` > `option`。`multiple` か `size` が 2 以上なら `listbox` > `option`。`optgroup` は `label` を名前にした `group` として `option` を包み、`select` の中の `hr` は `separator` になる。
- `details` は `group`、`summary` は `DisclosureTriangle`(開いていれば `expanded`)。`address` も `group`。
- `dl` / `dt` / `dd` は `DescriptionList` / `term` / `definition`。`figcaption` は `Figcaption`、`abbr` は `Abbr`、`legend` は `Legend`。
- `b` `i` `small` `span` `pre` は `generic`。

## 名前

- `aria-label` は連続する空白を 1 つにまとめるが、**前後の空白は取り除かない**。
- 中身から名前を作るとき(セルなど)、中にある `select` は `aria-label` ではなく**選ばれている選択肢の文字**で数える。
- 内容から作る名前も前後を取り除かない。ブロックの境界は空白 1 つになる。リストマーカーは含まれない。
- `label` から作る名前は、空白をまとめたうえで前後を取り除く。
- `label` はボタンにも効き、内容より優先される。
- `aria-labelledby` は `hidden` の要素も参照できる。参照先が 1 つも見つからなければ無視される。

## 値と状態

- テキスト入力は、値があるときだけ値を `StaticText` の子として持つ。パスワードは文字数ぶんの `•`。
- `meter` や `progress` の値は 32 ビット浮動小数点を経由する(`0.6` は `0.6000000238418579`)。
- `aria-valuetext` があっても、スライダーの値は数値のまま。
- `aria-haspopup` と `aria-current` は、今のゴールデン形式には現れない(CDP 側のプロパティ名が違うため)。
