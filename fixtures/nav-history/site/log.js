// Notes what the history does to the document, for the tests to read.
window.log = [];
const here = () => location.pathname + location.search + location.hash;
const path = (url) => url.replace(location.origin, "");
addEventListener("popstate", (event) => log.push(`popstate ${JSON.stringify(event.state)} at ${here()}`));
addEventListener("hashchange", (event) => log.push(`hashchange ${path(event.oldURL)} -> ${path(event.newURL)}`));
