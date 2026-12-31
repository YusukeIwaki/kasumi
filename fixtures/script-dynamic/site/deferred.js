function deferredFrame() {
  throw new Error("deferred");
}
try { deferredFrame(); } catch (error) { window.deferredStack = error.stack; }
