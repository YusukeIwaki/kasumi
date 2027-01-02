// Records an observation as a list item, so that it shows up in the accessibility tree.
function log(label, value) {
  const item = document.createElement("li");
  item.textContent = `${label}: ${typeof value === "string" ? value : JSON.stringify(value)}`;
  document.getElementById("log").appendChild(item);
}
function attempt(label, action) {
  try {
    log(label, action());
  } catch (error) {
    log(label, `${error.name}`);
  }
}
