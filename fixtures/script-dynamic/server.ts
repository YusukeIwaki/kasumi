// Scripts that arrive after a delay and say that they ran.
//
//   /chunk.js?name=a&delay=100   records "a" in window.order, 100 ms later
//   /broken.js?delay=50          404, 50 ms later
//
// And style sheets likewise:
//
//   /sheet.css?name=a&delay=100  sets the custom property --a to "yes" on the root
//   /broken.css?delay=50         404

export default async (request: Request): Promise<Response | undefined> => {
  const url = new URL(request.url);
  if (url.pathname === "/chunk.js") {
    await Bun.sleep(Number(url.searchParams.get("delay") ?? 0));
    const name = JSON.stringify(url.searchParams.get("name") ?? "");
    const code = `(window.order ??= []).push(${name} + ":" + (document.currentScript?.getAttribute("src")?.includes("name=" + ${name}) ?? false));`;
    return new Response(code, { headers: { "Content-Type": "text/javascript" } });
  }
  if (url.pathname === "/sheet.css") {
    await Bun.sleep(Number(url.searchParams.get("delay") ?? 0));
    const name = (url.searchParams.get("name") ?? "").replace(/[^a-z]/g, "");
    return new Response(`:root { --${name}: yes; } .${name} { text-transform: uppercase; }`, {
      headers: { "Content-Type": "text/css" },
    });
  }
  if (url.pathname === "/broken.js" || url.pathname === "/broken.css") {
    await Bun.sleep(Number(url.searchParams.get("delay") ?? 0));
    return new Response("not found", { status: 404 });
  }
  return undefined;
};
