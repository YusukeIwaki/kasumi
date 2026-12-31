# js-message-channel

`site/after.html` は手で書かない。`site/index.html` を変えたら、Chromium で `/` を開き、`done` を待ってから
`script` を取り除いた `document.documentElement.outerHTML` を書き出して作り直す(js-timers と同じ考え方)。
そのあと `bun run golden js-message-channel`。
