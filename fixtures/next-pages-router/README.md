# next-pages-router

Next.js の Pages Router で作った、記事を検索して読むサイト。`site/` はビルドした成果物で、ソースは `src/`。

- `src/pages/search.tsx`: `getServerSideProps` がキーワードと件数だけを返し、結果はハイドレーションのあと `fetch("/api/search")` で取る。
- `src/pages/[username]/articles/[slug].tsx`: 本文の HTML を `dangerouslySetInnerHTML` で入れる記事ページ。
- `src/components/Layout.tsx`: 全ページ共通のヘッダー(検索フォームは `router.push`)とフッター。
- `src/lib/articles.ts`: 記事のデータ。文章はすべてこのフィクスチャのために書いたもの。

`server.ts` は Next.js のサーバーの代わりで、ビルドのときに `next start` が返した応答(`site/captured/`)をそのまま返す。知っている URL は `capture.ts` の一覧だけ。

どのページも `load` のあとに変わる(ハイドレーションがルートの読み上げ用の要素を足す、検索が結果を取る)ので、動くページそのもののゴールデンは無い。`site/after/` は、Chromium で落ち着いた状態の DOM をスクリプト抜きで書き出したもので、ゴールデンはここから採る。動くページが同じ状態に行き着くことは `tests/scenarios/next-pages-router.test.ts` が確かめる。

## 作り直す

```sh
(cd fixtures/next-pages-router/src && npm install && npx next build)
bun fixtures/next-pages-router/capture.ts   # site/ を作り直す(Chromium が要る。KASUMI_CHROME でパス指定)
bun run golden next-pages-router
```

Next.js や React を上げるとチャンクのファイル名が変わるので、`site/` は丸ごと入れ替わる。
