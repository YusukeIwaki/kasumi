# iframe-script

`site/after.html` は手で書かない。`site/index.html` か `site/child.html` を変えたら、Chromium で `/` を開き、`done` を待ってから
`script` を取り除いた `document.documentElement.outerHTML` を書き出して作り直す(js-message-channel と同じ考え方)。
そのあと `bun run golden iframe-script`。
