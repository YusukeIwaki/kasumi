// Remembers which paths were requested: /requests lists them, so that a test
// can tell that no media was fetched.

const requested: string[] = [];

export default (request: Request): Response | undefined => {
  const { pathname } = new URL(request.url);
  if (pathname === "/requests") return Response.json(requested);
  requested.push(pathname);
  return undefined;
};
