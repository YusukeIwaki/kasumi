// Inputs for tests/bidi/media.test.ts: expressions about media elements that
// have loaded nothing. What Chromium gives for each is recorded in
// media.chromium.json by `bun tools/media-capture.ts`.
//
// `video()` and `audio()` make an element that is not in the document,
// `from(html)` parses one, `read(element, names)` reads properties and
// `thrown(() => ...)` gives the name of what is thrown.
//
// Not here, because kasumi differs on purpose (media.test.ts has them):
// what play() does, canPlayType() for a type Chromium plays, and the state
// of an element with a `src`.

const STATE = `["paused", "ended", "seeking", "readyState", "networkState", "currentTime", "duration", "error", "currentSrc", "srcObject"]`;
const SETTINGS = `["volume", "muted", "defaultMuted", "playbackRate", "defaultPlaybackRate", "preservesPitch"]`;
const ATTRIBUTES = `["src", "autoplay", "loop", "controls", "preload", "crossOrigin", "disableRemotePlayback"]`;
const VIDEO = `["poster", "playsInline", "width", "height", "videoWidth", "videoHeight"]`;

export const CASES = [
  // The interfaces.
  `[String(video()), String(audio()), String(new Audio())]`,
  `[video() instanceof HTMLVideoElement, video() instanceof HTMLMediaElement, video() instanceof HTMLElement, audio() instanceof HTMLAudioElement, audio() instanceof HTMLVideoElement]`,
  `[Object.getPrototypeOf(HTMLVideoElement) === HTMLMediaElement, Object.getPrototypeOf(HTMLAudioElement) === HTMLMediaElement, Audio.prototype === HTMLAudioElement.prototype]`,
  `[typeof HTMLMediaElement, typeof TimeRanges, typeof TextTrack, typeof TextTrackList, typeof TextTrackCueList]`,
  `thrown(() => new HTMLVideoElement())`,
  `thrown(() => new TimeRanges())`,
  `thrown(() => Audio())`,
  `[Audio.name, Audio.length, new Audio().outerHTML, new Audio("a.mp3").outerHTML]`,
  `["NETWORK_EMPTY", "NETWORK_IDLE", "NETWORK_LOADING", "NETWORK_NO_SOURCE", "HAVE_NOTHING", "HAVE_METADATA", "HAVE_CURRENT_DATA", "HAVE_FUTURE_DATA", "HAVE_ENOUGH_DATA"].map((name) => [HTMLMediaElement[name], video()[name]])`,

  // An element that has loaded nothing.
  `read(video(), ${STATE})`,
  `read(audio(), ${STATE})`,
  `read(video(), ${SETTINGS})`,
  `read(video(), ${ATTRIBUTES})`,
  `read(video(), ${VIDEO})`,
  `["buffered", "played", "seekable"].map((name) => { const ranges = video()[name]; return [String(ranges), ranges.length, thrown(() => ranges.start(0)), thrown(() => ranges.end(0))]; })`,
  `[video().pause(), video().load()]`,
  `[video().canPlayType("video/x-unknown"), video().canPlayType(""), audio().canPlayType("text/plain")]`,
  `video().play() instanceof Promise`,

  // What a script sets is read back.
  `(() => { const v = video(); v.currentTime = 5; v.volume = 0.25; v.muted = true; v.playbackRate = 2; v.defaultPlaybackRate = 0.5; v.preservesPitch = false; return read(v, ["currentTime", ...${SETTINGS}]); })()`,
  `[thrown(() => { video().volume = 2; }), thrown(() => { video().volume = -0.1; }), thrown(() => { video().volume = NaN; }), thrown(() => { video().currentTime = Infinity; }), thrown(() => { video().playbackRate = "fast"; })]`,
  `(() => { const v = video(); v.muted = true; return [v.muted, v.defaultMuted, v.hasAttribute("muted")]; })()`,
  `(() => { const v = from("<video muted></video>"); return [v.muted, v.defaultMuted]; })()`,
  `(() => { const v = video(); v.defaultMuted = true; return [v.defaultMuted, v.outerHTML]; })()`,

  // The attributes.
  // (Absolute URLs: the document is about:blank, which resolves nothing.)
  `read(from('<video src="http://media.test/a.mp4" autoplay loop controls preload="none" crossorigin poster="http://media.test/p.png" playsinline width="320" height="180"></video>'), [...${ATTRIBUTES}, ...${VIDEO}])`,
  `(() => { const v = video(); v.autoplay = v.loop = v.controls = v.playsInline = true; v.width = 64; v.height = 48; v.preload = "auto"; v.crossOrigin = "use-credentials"; return v.outerHTML; })()`,
  `["none", "metadata", "auto", "AUTO", "", "bogus"].map((value) => { const v = video(); v.preload = value; return v.preload; })`,
  `[null, "", "anonymous", "use-credentials", "bogus"].map((value) => { const v = video(); v.crossOrigin = value; return [v.crossOrigin, v.getAttribute("crossorigin")]; })`,
  `(() => { const v = from('<video controlslist="nodownload nofullscreen"></video>'); v.controlsList.add("noremoteplayback"); return [String(v.controlsList), v.controlsList.length, v.getAttribute("controlslist")]; })()`,
  `(() => { const v = video(); v.srcObject = null; return v.srcObject; })()`,

  // Text tracks.
  `(() => { const v = video(); return [String(v.textTracks), v.textTracks.length, v.textTracks === v.textTracks, v.textTracks.getTrackById("x")]; })()`,
  `(() => { const v = video(); const t = v.addTextTrack("subtitles", "English", "en"); return [String(t), t.kind, t.label, t.language, t.id, t.mode, String(t.cues), t.cues.length, String(t.activeCues), t.activeCues.length, v.textTracks.length, v.textTracks[0] === t, [...v.textTracks].length]; })()`,
  `(() => { const t = video().addTextTrack("captions"); return [t.label, t.language]; })()`,
  `(() => { const t = video().addTextTrack("metadata"); const modes = [t.mode]; for (const mode of ["showing", "bogus", "disabled"]) { t.mode = mode; modes.push(t.mode); } return [modes, t.cues, t.activeCues]; })()`,
  `thrown(() => video().addTextTrack("bogus"))`,
  `(() => { const t = video().addTextTrack("metadata"); let called = 0; t.addEventListener("cuechange", () => called++); t.dispatchEvent(new Event("cuechange")); return called; })()`,

  // In a document, and as any other element.
  `(() => { document.body.innerHTML = '<video id="v"><source src="/a.mp4">fallback</video><audio id="a" controls></audio>'; const v = document.getElementById("v"); const a = document.querySelector("audio"); return [String(v), String(a), v.children.length, v.textContent, a.controls, v.paused]; })()`,
  `(() => { const v = video(); let clicked = 0; v.addEventListener("click", () => clicked++); v.click(); v.className = "player"; v.dataset.state = "idle"; return [clicked, v.outerHTML]; })()`,
] as const;
