// Redirects on the way to a document and to its resources.

const redirect = (status: number, location: string) =>
  new Response(null, { status, headers: { Location: location } });

export default (request: Request): Response | undefined => {
  const url = new URL(request.url);
  switch (url.pathname) {
    case "/start":
      return redirect(302, "/hop?step=1");
    case "/hop":
      // A relative Location is resolved against the URL that redirects.
      return redirect(301, "landing.html");
    case "/style.css":
      return redirect(302, "/real-style.css");
    case "/script.js":
      return redirect(307, `${url.origin}/real-script.js`);
    case "/loop":
      return redirect(302, "/loop");
    case "/elsewhere":
      return redirect(303, "ftp://example.invalid/");
  }
  return undefined;
};
