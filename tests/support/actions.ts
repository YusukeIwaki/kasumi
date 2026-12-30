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
export async function click(bidi: BidiClient, context: string, node: Json): Promise<void> {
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
  });
  await bidi.send("input.releaseActions", { context });
}

/** Clicks a node that navigates, and resolves once the new document has loaded. */
export async function clickAndWaitForLoad(
  bidi: BidiClient,
  context: string,
  node: Json,
): Promise<void> {
  const loads = bidi.events.filter((event) => event.method === "browsingContext.load").length;
  await click(bidi, context, node);
  while (bidi.events.filter((event) => event.method === "browsingContext.load").length === loads) {
    await Bun.sleep(10);
  }
}
