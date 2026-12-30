// A server-rendered list of conference proposals, with filters and paging.
// The conference, the talks and the speakers are invented.

interface Proposal {
  id: number;
  track: string;
  title: string;
  speaker: string;
  handle?: string;
  themes: string;
  background: string;
  takeaways: string[];
  level: string;
  status?: { time: string; room: string };
}

const proposals: Proposal[] = [
  {
    id: 101,
    track: "レギュラートーク",
    title: "小さなブラウザエンジンを一から作って分かったこと",
    speaker: "霞 みどり",
    handle: "kasumi_midori",
    themes: "ブラウザ、Rust、アクセシビリティ",
    background: "既存のブラウザは高機能だが重い。必要な部分だけを作ると何が残るのかを確かめた。",
    takeaways: ["HTML パーサの最小構成", "アクセシビリティツリーの作り方"],
    level: "中級",
    status: { time: "2027/01/09 15:00〜", room: "ホール A" },
  },
  {
    id: 102,
    track: "LT",
    title: "テストを先に書くと設計がどう変わるか",
    speaker: "浜 太郎",
    themes: "テスト、設計",
    background: "後からテストを書こうとして書けなかった経験から。",
    takeaways: ["テストしやすい境界の見つけ方"],
    level: "初級",
  },
  {
    id: 103,
    track: "チョークトーク",
    title: "運用で学んだログの残し方",
    speaker: "森 さくら",
    handle: "mori_sakura",
    themes: "運用、可観測性",
    background: "障害のたびにログが足りなかった。",
    takeaways: ["何を残すかの判断基準", "残しすぎないための工夫"],
    level: "中級",
    status: { time: "2027/01/10 11:00〜", room: "交流スペース" },
  },
  {
    id: 104,
    track: "レギュラートーク",
    title: "型で守るフォーム入力",
    speaker: "岡 ひかり",
    themes: "TypeScript、フォーム",
    background: "入力検証のコードが画面ごとに違っていた。",
    takeaways: ["検証ルールを型から導く方法"],
    level: "初級",
  },
  {
    id: 105,
    track: "LT",
    title: "5分でわかる文字コードの歴史",
    speaker: "林 けんじ",
    handle: "hayashi_k",
    themes: "文字コード",
    background: "文字化けの原因を説明できなかった。",
    takeaways: ["主要な文字コードの関係"],
    level: "初級",
  },
  {
    id: 106,
    track: "スポンサーセッション",
    title: "社内ツールを公開するまで",
    speaker: "港 システム",
    themes: "OSS、組織",
    background: "社内だけで使っていたツールを公開することにした。",
    takeaways: ["公開前に整えたこと"],
    level: "全レベル",
    status: { time: "2027/01/09 13:00〜", room: "ホール B" },
  },
];
const PER_PAGE = 4;
const tracks = [...new Set(proposals.map((proposal) => proposal.track))];

function card(proposal: Proposal): string {
  const status = proposal.status
    ? `<p class="status"><span class="badge accepted">採択</span> <time>${proposal.status.time}</time> <span class="room">${proposal.status.room}</span></p>`
    : `<p class="status"><span class="badge">選考中</span></p>`;
  const handle = proposal.handle
    ? ` <a class="handle" href="https://social.example/${proposal.handle}" aria-label="${proposal.speaker} のプロフィール">@${proposal.handle}</a>`
    : "";
  return `
    <article class="proposal">
      <p class="track">${proposal.track}</p>
      <h2><a href="/proposal/${proposal.id}">${proposal.title}</a></h2>
      <p class="speaker"><img src="/avatar.png" width="32" height="32" alt=""> <span class="name">${proposal.speaker}</span>${handle}</p>
      <h3>扱うテーマ / 技術要素</h3>
      <p>${proposal.themes}</p>
      <h3>背景 / 課題設定</h3>
      <p>${proposal.background}</p>
      <h3>このセッションで得られること</h3>
      <ul>${proposal.takeaways.map((item) => `<li>${item}</li>`).join("")}</ul>
      <dl class="audience"><dt>対象者レベル</dt><dd>${proposal.level}</dd></dl>
      ${status}
      <p class="favorite"><button type="button" disabled title="ログインが必要です">お気に入り</button></p>
    </article>`;
}

function page(url: URL): string {
  const track = url.searchParams.get("track");
  const current = Math.max(1, Number(url.searchParams.get("page") ?? 1));
  const filtered = proposals.filter((proposal) => !track || proposal.track === track);
  const pages = Math.max(1, Math.ceil(filtered.length / PER_PAGE));
  const shown = filtered.slice((current - 1) * PER_PAGE, current * PER_PAGE);
  const query = (number: number) =>
    `/proposal/all?${track ? `track=${encodeURIComponent(track)}&` : ""}page=${number}`;
  return `<!doctype html>
<html lang="ja">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>プロポーザル一覧 - かすみカンファレンス 2027</title>
<link rel="stylesheet" href="/style.css">
</head>
<body>
<nav class="navbar" aria-label="メインメニュー">
  <a class="brand" href="/">かすみカンファレンス 2027</a>
  <ul>
    <li><a href="/timetable">タイムテーブル</a></li>
    <li><a href="/proposal/all" aria-current="page">プロポーザル</a></li>
    <li><a href="/login">ログイン</a></li>
  </ul>
</nav>
<main class="container">
  <h1>プロポーザル一覧</h1>
  <p class="count">${filtered.length} 件中 ${shown.length} 件を表示</p>
  <ul class="filters" aria-label="トラックで絞り込む">
    <li><a href="/proposal/all"${track ? "" : ' aria-current="true"'}>すべて</a></li>
    ${tracks.map((name) => `<li><a href="/proposal/all?track=${encodeURIComponent(name)}"${track === name ? ' aria-current="true"' : ""}>${name}</a></li>`).join("\n    ")}
  </ul>
  ${shown.map(card).join("")}
  <nav class="pagination" aria-label="ページ">
    <ul>
      ${Array.from({ length: pages }, (_, index) => index + 1)
        .map((number) =>
          number === current
            ? `<li><span aria-current="page">${number}</span></li>`
            : `<li><a href="${query(number)}">${number}</a></li>`,
        )
        .join("")}
    </ul>
  </nav>
</main>
<footer><p><small>© Kasumi Conference</small></p></footer>
</body>
</html>`;
}

export default (request: Request): Response | undefined => {
  const url = new URL(request.url);
  if (url.pathname !== "/proposal/all") return undefined;
  return new Response(page(url), { headers: { "Content-Type": "text/html; charset=utf-8" } });
};
