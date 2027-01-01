// Answers the requests of the page. A request is [what, argument].
const kind = (value) => Object.prototype.toString.call(value).slice(8, -1);

const answers = {
  scope: () => ({
    window: typeof window,
    document: typeof document,
    self: self === globalThis,
    tag: String(self),
    scopes: [typeof WorkerGlobalScope, typeof DedicatedWorkerGlobalScope, self instanceof DedicatedWorkerGlobalScope, self instanceof EventTarget],
    functions: [typeof postMessage, typeof close, typeof importScripts, typeof setTimeout, typeof fetch, typeof XMLHttpRequest, typeof structuredClone],
    location: [location.pathname, location.search, location.origin === new URL(location.href).origin, String(location) === location.href],
    navigator: [kind(navigator), typeof navigator.userAgent, navigator.onLine],
    noDom: [typeof Node, typeof Element, typeof HTMLElement, typeof localStorage, typeof alert, typeof parent, typeof top],
    name: self.name,
    handler: self.onmessageerror,
  }),
  agent: () => navigator.userAgent,
  echo: (value) => value,
  describe: (value) => ({
    kinds: Object.keys(value).map((key) => `${key}: ${kind(value[key])}`),
    none: "none" in value,
    map: [...value.map],
    bytes: Array.from(value.bytes),
  }),
  number: (value) => value,
  timer: () => new Promise((resolve) => setTimeout(() => resolve("fired"), 10)),
  fetch: (url) => fetch(url).then((response) => response.text()).then((text) => [text.trim(), new URL(url, location.href).pathname]),
  xhr: (url) =>
    new Promise((resolve) => {
      const request = new XMLHttpRequest();
      request.open("GET", url);
      request.onload = () => resolve([request.status, request.responseText.trim()]);
      request.send();
    }),
  channel: () =>
    new Promise((resolve) => {
      const { port1, port2 } = new MessageChannel();
      port1.onmessage = ({ data }) => resolve(data);
      port2.postMessage("through a channel");
    }),
  throw: () => {
    setTimeout(() => {
      throw new Error("boom");
    }, 0);
    return undefined;
  },
  close: () => {
    postMessage("closing");
    close();
    postMessage("posted after close");
    return undefined;
  },
  name: () => self.name,
};

addEventListener("message", async (event) => {
  const [what, argument] = event.data;
  const answer = await answers[what](argument);
  if (what !== "throw" && what !== "close") postMessage(answer);
});

postMessage(["hello from the worker", typeof onmessage]);
