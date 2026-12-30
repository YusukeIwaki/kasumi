// Steps through pre-rendered radar frames. The frame can be preset with ?frame=N.
const frames = [
  { time: "15:00", rain: 0, level: "降っていない" },
  { time: "15:10", rain: 0, level: "降っていない" },
  { time: "15:20", rain: 0.5, level: "弱い雨" },
  { time: "15:30", rain: 4, level: "雨" },
  { time: "15:40", rain: 12, level: "やや強い雨" },
  { time: "15:50", rain: 32, level: "激しい雨" },
  { time: "16:00", rain: 8, level: "雨" },
];

const image = document.getElementById("frame");
const slider = document.getElementById("slider");
const play = document.getElementById("play");
const rows = document.getElementById("rows");
let current = 0;
let timer = null;

for (const frame of frames) {
  const row = rows.insertRow();
  const head = document.createElement("th");
  head.scope = "row";
  head.textContent = frame.time;
  row.append(head);
  row.insertCell().textContent = String(frame.rain);
  row.insertCell().textContent = frame.level;
}

function show(index) {
  current = Math.max(0, Math.min(frames.length - 1, index));
  const frame = frames[current];
  const label = current === 0 ? "現在" : `${current * 10}分後`;
  image.src = `/frames/${current}.png`;
  image.alt = `${frame.time} の雨雲レーダー画像`;
  slider.value = String(current);
  slider.setAttribute("aria-valuetext", frame.time);
  document.getElementById("status").textContent = `${frame.time} (${label}) の雨雲`;
  document.getElementById("here").textContent = `${frame.time} ごろ: ${frame.level} (${frame.rain}mm/h)`;
  document.getElementById("prev").disabled = current === 0;
  document.getElementById("next").disabled = current === frames.length - 1;
  Array.from(rows.rows).forEach((row, i) => {
    if (i === current) row.setAttribute("aria-current", "true");
    else row.removeAttribute("aria-current");
  });
}

document.getElementById("prev").addEventListener("click", () => show(current - 1));
document.getElementById("next").addEventListener("click", () => show(current + 1));
slider.addEventListener("input", () => show(Number(slider.value)));
play.addEventListener("click", () => {
  const playing = timer === null;
  play.setAttribute("aria-pressed", String(playing));
  play.textContent = playing ? "停止" : "再生";
  if (playing) timer = setInterval(() => show((current + 1) % frames.length), 1000);
  else {
    clearInterval(timer);
    timer = null;
  }
});

show(Number(new URLSearchParams(location.search).get("frame") ?? 0));
