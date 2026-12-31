function externalFrame() {
  throw new Error("external");
}
try { externalFrame(); } catch (error) { window.externalStack = error.stack; }
