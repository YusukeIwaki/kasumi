// The whole "database" of the fixture. All of the text is made up.

export interface Article {
  username: string;
  author: string;
  slug: string;
  emoji: string;
  title: string;
  publishedAt: string;
  liked: number;
  topics: string[];
  toc: { id: string; text: string }[];
  bodyHtml: string;
}

export type ArticleSummary = Omit<Article, "toc" | "bodyHtml">;

export const ARTICLES: Article[] = [
  {
    username: "hinata",
    author: "ひなた",
    slug: "ios-mdm-first-steps",
    emoji: "📱",
    title: "はじめての iOS MDM: 端末を登録するまで",
    publishedAt: "2026-03-02T09:00:00+09:00",
    liked: 12,
    topics: ["iOS", "MDM"],
    toc: [
      { id: "overview", text: "MDM でできること" },
      { id: "enroll", text: "登録の流れ" },
      { id: "summary", text: "まとめ" },
    ],
    bodyHtml:
      `<p>社内で配る iPhone を <strong>MDM</strong> で管理することになったので、最初に調べたことをまとめます。</p>` +
      `<h2 id="overview">MDM でできること</h2>` +
      `<ul><li>設定をまとめて配る</li><li>アプリを配る</li><li>なくした端末を遠隔で消去する</li></ul>` +
      `<h2 id="enroll">登録の流れ</h2>` +
      `<ol><li>サーバーが登録用のプロファイルを作る</li><li>端末がプロファイルを入れる</li><li>端末がサーバーに定期的に問い合わせる</li></ol>` +
      `<pre><code>POST /checkin\nMessageType: Authenticate</code></pre>` +
      `<blockquote><p>プッシュ通知は「問い合わせに来て」という合図だけを運びます。</p></blockquote>` +
      `<h2 id="summary">まとめ</h2>` +
      `<p>次回は<a href="/sora/articles/ios-mdm-profile-design">構成プロファイルの設計</a>を見ていきます。</p>`,
  },
  {
    username: "sora",
    author: "そら",
    slug: "ios-mdm-profile-design",
    emoji: "🧩",
    title: "iOS の MDM で配る構成プロファイルの設計メモ",
    publishedAt: "2026-04-18T21:30:00+09:00",
    liked: 34,
    topics: ["iOS", "MDM", "設計"],
    toc: [
      { id: "split", text: "プロファイルは小さく分ける" },
      { id: "table", text: "分け方の例" },
    ],
    bodyHtml:
      `<p>構成プロファイルを 1 つにまとめると、少し変えるだけで全部を入れ直すことになります。</p>` +
      `<h2 id="split">プロファイルは小さく分ける</h2>` +
      `<p>Wi-Fi、証明書、制限は<em>別々の</em>プロファイルにしておくと、変更の影響が小さくなります。</p>` +
      `<h2 id="table">分け方の例</h2>` +
      `<table><thead><tr><th>プロファイル</th><th>変える頻度</th></tr></thead>` +
      `<tbody><tr><td>Wi-Fi</td><td>年に数回</td></tr><tr><td>証明書</td><td>毎年</td></tr><tr><td>制限</td><td>ほぼ変えない</td></tr></tbody></table>`,
  },
  {
    username: "nagi",
    author: "なぎ",
    slug: "mdm-lost-device",
    emoji: "🔒",
    title: "MDM で iOS 端末の紛失に備える",
    publishedAt: "2026-06-07T12:15:00+09:00",
    liked: 5,
    topics: ["iOS", "MDM", "セキュリティ"],
    toc: [{ id: "lost-mode", text: "紛失モード" }],
    bodyHtml:
      `<p>端末をなくしたという連絡が来てから慌てないように、手順を先に決めておきます。</p>` +
      `<h2 id="lost-mode">紛失モード</h2>` +
      `<p>紛失モードにすると、画面にメッセージを出して操作を止められます。</p>`,
  },
  {
    username: "hinata",
    author: "ひなた",
    slug: "android-work-profile",
    emoji: "🤖",
    title: "Android の仕事用プロファイル入門",
    publishedAt: "2026-01-20T08:00:00+09:00",
    liked: 8,
    topics: ["Android"],
    toc: [{ id: "what", text: "仕事用プロファイルとは" }],
    bodyHtml:
      `<h2 id="what">仕事用プロファイルとは</h2>` +
      `<p>個人のデータと仕事のデータを、1 台の中で分けるしくみです。</p>`,
  },
];

export const summarize = ({ toc: _toc, bodyHtml: _body, ...summary }: Article): ArticleSummary => summary;

/** Articles whose title or topics contain every word of the keyword. */
export function search(keyword: string): ArticleSummary[] {
  const words = keyword.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [];
  return ARTICLES.filter((article) => {
    const haystack = `${article.title} ${article.topics.join(" ")}`.toLowerCase();
    return words.every((word) => haystack.includes(word));
  }).map(summarize);
}
