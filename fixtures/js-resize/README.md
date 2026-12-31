# js-resize

`site/index.html` は初回、幅の変更、非表示、再表示の順に通知を記録する。
`site/after.html` は Chromium で `/` を開いて `done` を待ち、`script` を取り除いてから
Puppeteer の `page.content()` を保存したもの。変更時は同じ手順で取り直してから
`bun run golden js-resize` で比較用のファイルを更新する。
