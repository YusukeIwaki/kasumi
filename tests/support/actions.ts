// What an agent does with a page, expressed as BiDi commands.

import type { BidiClient, Json } from "./bidi";

/** Finds nodes by accessible role (and name), optionally inside `within`. */
export async function locateByRole(
  bidi: BidiClient,
  context: string,
  role: string,
  options: { name?: string; within?: Json } = {},
): Promise<Json[]> {
  const value: Json = { role };
  if (options.name !== undefined) value.name = options.name;
  const { nodes } = await bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "accessibility", value },
    ...(options.within ? { startNodes: [{ sharedId: options.within.sharedId }] } : {}),
  });
  return nodes;
}

/** Clicks the centre of a node with the mouse. */
export async function click(bidi: BidiClient, context: string, node: Json, signal?: AbortSignal): Promise<void> {
  const origin = { type: "element", element: { sharedId: node.sharedId } };
  await bidi.send("input.performActions", {
    context,
    actions: [
      {
        type: "pointer",
        id: "mouse",
        parameters: { pointerType: "mouse" },
        actions: [
          { type: "pointerMove", x: 0, y: 0, origin },
          { type: "pointerDown", button: 0 },
          { type: "pointerUp", button: 0 },
        ],
      },
    ],
  }, signal);
  await bidi.send("input.releaseActions", { context }, signal);
}

/** Clicks a node that navigates, and resolves once the new document has loaded. */
export async function clickAndWaitForLoad(
  bidi: BidiClient,
  context: string,
  node: Json,
  timeout = 5000,
): Promise<void> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(new Error(`click in ${context} timed out`)), timeout);
  // performActions has no navigation id. If the session also subscribed to
  // navigationStarted, use the id it supplies to reject stale loads.
  let navigation: string | undefined;
  const loaded = bidi.waitForNextEvent(({ method, params }) => {
    if (params.context !== context) return false;
    if (method === "browsingContext.navigationStarted") navigation ??= params.navigation;
    return method === "browsingContext.load" && (navigation == null || navigation === params.navigation);
  }, controller.signal);
  try {
    await Promise.all([loaded, click(bidi, context, node, controller.signal)]);
  } finally {
    clearTimeout(timer);
    controller.abort();
  }
}

/** WebDriver's characters for the keys that produce none. */
export const KEYS = {
  Backspace: "\uE003",
  Enter: "\uE006",
  End: "\uE010",
  ArrowLeft: "\uE012",
  Delete: "\uE017",
} as const;

/** Presses and releases each key in turn, into whatever has focus. */
export async function type(bidi: BidiClient, context: string, text: string): Promise<void> {
  await bidi.send("input.performActions", {
    context,
    actions: [
      {
        type: "key",
        id: "keyboard",
        actions: [...text].flatMap((value) => [
          { type: "keyDown", value },
          { type: "keyUp", value },
        ]),
      },
    ],
  });
  await bidi.send("input.releaseActions", { context });
}

/**
 * Polls until `probe` returns something other than undefined, for changes
 * that come without a load event (a fetch, a client-side route change).
 */
export async function waitFor<T>(probe: () => Promise<T | undefined>, timeout = 5000): Promise<T> {
  const deadline = Date.now() + timeout;
  for (;;) {
    const found = await probe();
    if (found !== undefined) return found;
    if (Date.now() > deadline) throw new Error(`nothing after ${timeout} ms`);
    await Bun.sleep(20);
  }
}
