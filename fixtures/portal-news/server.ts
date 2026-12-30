// A server-rendered portal: a top page with news headlines and one page per article.
// All names and news are invented.

interface Article {
  id: number;
  category: "main" | "business";
  headline: string;
  title: string;
  publisher: string;
  time: string;
  comments: number;
  isNew?: boolean;
  summary: string;
  points: string[];
}

const articles: Article[] = [
  {
    id: 1,
    category: "main",
    headline: "週末は広く晴れ 朝は冷え込み",
    title: "週末は全国的に晴れ、朝は放射冷却で冷え込む見込み",
    publisher: "かすみ気象",
    time: "12/30(水) 18:02",
    comments: 78,
    summary:
      "週末は高気圧に覆われて広い範囲で晴れる見込み。朝は放射冷却が強まり、内陸を中心に冷え込みが厳しくなる。",
    points: ["日中は穏やかな晴天", "朝の路面凍結に注意"],
  },
  {
    id: 2,
    category: "main",
    headline: "港町の市場 新しい屋根が完成",
    title: "港町の朝市に新しい屋根が完成、雨の日も営業へ",
    publisher: "みなと新報",
    time: "12/30(水) 18:21",
    comments: 253,
    summary:
      "港町の朝市で進められていた屋根の架け替え工事が終わり、30日に完成式が開かれた。これまで雨の日は休みになることが多かったが、今後は天候にかかわらず店が開く。",
    points: ["工事は半年で完了", "出店数は40から52に増える", "年明け最初の市は1月4日"],
  },
  {
    id: 3,
    category: "main",
    headline: "図書館バス 山あいの集落へ",
    title: "移動図書館バスが山あいの集落へ運行開始",
    publisher: "やまびこ通信",
    time: "12/30(水) 17:40",
    comments: 128,
    isNew: true,
    summary:
      "市立図書館は、山あいの5つの集落を巡回する移動図書館バスの運行を始めた。月に2回、約2000冊を積んで訪れる。",
    points: ["巡回は月2回", "予約した本も受け取れる"],
  },
  {
    id: 4,
    category: "main",
    headline: "路面電車に新型車両 来春から",
    title: "路面電車に低床の新型車両、来春から運行",
    publisher: "まちかど日報",
    time: "12/30(水) 16:55",
    comments: 282,
    summary: "市内の路面電車に段差の少ない新型車両が導入される。来年春から2編成が走り始める。",
    points: ["床の高さは従来より30センチ低い"],
  },
  {
    id: 5,
    category: "main",
    headline: "商店街の時計台 30年ぶり修理",
    title: "商店街の時計台、30年ぶりの修理で再び動き出す",
    publisher: "まちかど日報",
    time: "12/30(水) 16:10",
    comments: 47,
    isNew: true,
    summary: "長く止まっていた商店街の時計台が修理を終え、正午の鐘が戻ってきた。",
    points: ["修理費は寄付でまかなった"],
  },
  {
    id: 6,
    category: "main",
    headline: "高校生がつくる駅弁 発売へ",
    title: "地元の高校生が考えた駅弁、1月から発売",
    publisher: "みなと新報",
    time: "12/30(水) 15:32",
    comments: 555,
    summary: "地元の高校生が献立を考えた駅弁が、1月から駅の売店に並ぶ。",
    points: ["地元の野菜を8種類使用"],
  },
  {
    id: 7,
    category: "business",
    headline: "町工場の歯車 海外から注文増",
    title: "町工場の小さな歯車に海外から注文が増加",
    publisher: "ものづくり経済",
    time: "12/30(水) 14:48",
    comments: 34,
    isNew: true,
    summary: "従業員12人の町工場がつくる精密な歯車に、海外の時計メーカーから注文が増えている。",
    points: ["受注は前年の1.5倍"],
  },
  {
    id: 8,
    category: "business",
    headline: "朝市の売り上げ 過去最高に",
    title: "朝市の年間売り上げが過去最高を更新",
    publisher: "ものづくり経済",
    time: "12/30(水) 13:05",
    comments: 98,
    summary: "港町の朝市の年間売り上げが、記録の残る中で最も多くなった。",
    points: ["来場者は延べ31万人"],
  },
];

const categories = [
  { id: "main", label: "主要" },
  { id: "business", label: "経済" },
  { id: "local", label: "地域" },
];

const layout = (title: string, body: string) => `<!doctype html>
<html lang="ja">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title}</title>
<link rel="stylesheet" href="/style.css">
</head>
<body>
<header class="masthead">
  <p class="logo"><a href="/">かすみポータル</a></p>
  <ul class="shortcuts">
    <li><a href="/mail">メール</a></li>
    <li><a href="/shopping">ショッピング</a></li>
    <li><a href="/help">ヘルプ</a></li>
  </ul>
</header>
${body}
<footer>
  <ul class="footer-links">
    <li><a href="/privacy">プライバシーポリシー</a></li>
    <li><a href="/terms">利用規約</a></li>
    <li><a href="/contact">ご意見・ご要望</a></li>
  </ul>
  <p><small>© Kasumi Portal</small></p>
</footer>
</body>
</html>`;

const headlineItem = (article: Article) => `
        <li>
          <article>
            <a href="/news/${article.id}">
              <h3>${article.headline}</h3>
              ${article.isNew ? '<span class="new">NEW</span>' : ""}
              <span class="comments" aria-label="コメント数">${article.comments}</span>
            </a>
          </article>
        </li>`;

function top(): string {
  const panels = categories
    .map(({ id, label }) => {
      const items = articles.filter((article) => article.category === id);
      return `
    <div role="tabpanel" id="panel-${id}" aria-labelledby="tab-${id}"${id === "main" ? "" : " hidden"}>
      <p class="updated"><time datetime="2026-12-30T19:12">12/30(水) 19:12</time>更新</p>
      ${items.length ? `<ul class="headlines">${items.map(headlineItem).join("")}\n      </ul>` : "<p>記事はありません。</p>"}
    </div>`;
    })
    .join("");
  const tabs = categories
    .map(
      ({ id, label }) =>
        `<li role="tab" id="tab-${id}" aria-controls="panel-${id}" aria-selected="${id === "main"}"><a href="/categories/${id}">${label}</a></li>`,
    )
    .join("\n      ");

  return layout(
    "かすみポータル",
    `<form class="search" role="search" action="/search">
  <input type="search" name="q" aria-label="検索したいキーワードを入力してください">
  <button type="submit">検索</button>
</form>
<div class="columns">
  <nav aria-label="主なサービス">
    <h2>主なサービス</h2>
    <ul>
      <li><a href="/news">ニュース</a></li>
      <li><a href="/weather">天気・災害</a></li>
      <li><a href="/sports">スポーツ</a></li>
      <li><a href="/finance">ファイナンス</a></li>
      <li><a href="/tv">番組表</a></li>
      <li><a href="/transit">路線情報</a></li>
      <li><a href="/map">地図</a></li>
    </ul>
  </nav>
  <main>
    <section class="news" aria-labelledby="news-heading">
      <h2 id="news-heading">ニュース</h2>
      <ul role="tablist" aria-label="ニュースのカテゴリ">
      ${tabs}
      </ul>${panels}
      <ul class="more">
        <li><a href="/topics/top-picks">もっと見る</a></li>
        <li><a href="/topics">トピックス一覧</a></li>
      </ul>
    </section>
    <section class="recommended" aria-labelledby="recommended-heading">
      <h2 id="recommended-heading">おすすめの記事</h2>
      <article class="card">
        <a href="/news/2">
          <img src="/thumb.png" width="80" height="80" alt="">
          <h3>港町の朝市に新しい屋根が完成、雨の日も営業へ</h3>
          <span class="publisher">みなと新報</span>
        </a>
      </article>
      <article class="card">
        <a href="/news/6">
          <img src="/thumb.png" width="80" height="80" alt="">
          <h3>地元の高校生が考えた駅弁、1月から発売</h3>
          <span class="publisher">みなと新報</span>
        </a>
      </article>
    </section>
  </main>
</div>
<script src="/tabs.js"></script>`,
  );
}

function articlePage(article: Article): string {
  const ranking = articles
    .filter((other) => other.id !== article.id)
    .slice(0, 5)
    .map((other) => `<li><a href="/news/${other.id}">${other.headline}</a></li>`)
    .join("\n        ");
  return layout(
    `${article.headline} - かすみニュース`,
    `<nav class="categories" aria-label="カテゴリ">
  <ul>
    ${categories.map(({ id, label }) => `<li><a href="/categories/${id}">${label}</a></li>`).join("\n    ")}
  </ul>
</nav>
<div class="columns">
  <main>
    <article class="story">
      <h1>${article.title}</h1>
      <p class="byline"><time>${article.time}</time> <span class="publisher">${article.publisher}</span></p>
      <p class="photo"><img src="/photo.png" width="480" height="270" alt="${article.headline}のイメージ"></p>
      <p class="summary">${article.summary}</p>
      <p><a class="read-more" href="/news/${article.id}/full">記事全文を読む</a></p>
      <p><button type="button" aria-label="コメント${article.comments}件">コメント ${article.comments}</button></p>
      <section aria-labelledby="points-heading">
        <h2 id="points-heading">ココがポイント</h2>
        <ul>
          ${article.points.map((point) => `<li>${point}</li>`).join("\n          ")}
        </ul>
      </section>
    </article>
  </main>
  <aside aria-label="アクセスランキング">
    <h2>アクセスランキング</h2>
    <ol>
        ${ranking}
    </ol>
  </aside>
</div>`,
  );
}

export default (request: Request): Response | undefined => {
  const { pathname } = new URL(request.url);
  const headers = { "Content-Type": "text/html; charset=utf-8" };
  if (pathname === "/") return new Response(top(), { headers });
  const id = pathname.match(/^\/news\/(\d+)$/)?.[1];
  const article = articles.find((candidate) => String(candidate.id) === id);
  if (article) return new Response(articlePage(article), { headers });
  return undefined;
};
