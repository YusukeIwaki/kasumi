// The part of the "script" module that has to run inside the realm: turning
// values into RemoteValues and LocalValues into values, and keeping the
// objects the client holds handles to. Its completion value is the function
// the engine calls: (realm, request as JSON[, completion value, threw]) =>
// response as JSON.
(() => {
  const kasumi = globalThis.__kasumi;
  const XHTML = "http://www.w3.org/1999/xhtml";

  // The objects the client owns, by handle.
  const handles = new Map();
  let lastHandle = 0;

  // An error of the command itself, as opposed to an exception of the script.
  const fail = (error, message) => {
    throw { bidi: { error, message } };
  };

  const kind = (value) => {
    if (typeof value === "symbol") return "symbol";
    if (typeof value === "function") return "function";
    if (value === globalThis) return "window";
    if (kasumi.nodeId(value) !== undefined) return "node";
    if (Array.isArray(value)) return "array";
    if (value instanceof NodeList) return "nodelist";
    if (value instanceof HTMLCollection) return "htmlcollection";
    if (value instanceof RegExp) return "regexp";
    if (value instanceof Date) return "date";
    if (value instanceof Map) return "map";
    if (value instanceof Set) return "set";
    if (value instanceof WeakMap) return "weakmap";
    if (value instanceof WeakSet) return "weakset";
    if (value instanceof Error) return "error";
    if (value instanceof Promise) return "promise";
    if (value instanceof ArrayBuffer) return "arraybuffer";
    if (ArrayBuffer.isView(value) && !(value instanceof DataView)) return "typedarray";
    if (Object.prototype.toString.call(value) === "[object Generator]") return "generator";
    return "object";
  };

  const number = (value) => {
    if (Object.is(value, -0)) return "-0";
    return Number.isFinite(value) ? value : String(value);
  };

  // "Serialize as a remote value". `depth` and `domDepth` are how many more
  // levels of objects and of nodes may be descended into; null is no limit.
  // `run` holds what one serialization shares: the realm, the context, and the
  // objects seen so far.
  const serialize = (value, depth, domDepth, ownership, run) => {
    switch (typeof value) {
      case "undefined":
        return { type: "undefined" };
      case "boolean":
      case "string":
        return { type: typeof value, value };
      case "number":
        return { type: "number", value: number(value) };
      case "bigint":
        return { type: "bigint", value: String(value) };
    }
    if (value === null) return { type: "null" };

    const remote = { type: kind(value) };
    if (ownership === "root") {
      remote.handle = `${run.realm}.${++lastHandle}`;
      handles.set(remote.handle, value);
    }
    if (remote.type === "symbol") return remote;

    // An object met again refers to its first serialization.
    const first = run.seen.get(value);
    if (first) {
      first.internalId ??= String(++run.lastInternalId);
      remote.internalId = first.internalId;
      return remote;
    }
    run.seen.set(value, remote);

    const deeper = depth === null ? null : depth - 1;
    const inner = (item) => serialize(item, deeper, domDepth, "none", run);
    const entries = (pairs) =>
      pairs.map(([key, item]) => [typeof key === "string" ? key : inner(key), inner(item)]);
    switch (remote.type) {
      case "array":
      case "nodelist":
      case "htmlcollection":
        if (depth !== 0) remote.value = Array.from(value, inner);
        break;
      case "object":
        if (depth !== 0) remote.value = entries(Object.entries(value));
        break;
      case "map":
        if (depth !== 0) remote.value = entries([...value]);
        break;
      case "set":
        if (depth !== 0) remote.value = [...value].map(inner);
        break;
      case "date":
        remote.value = value.toISOString();
        break;
      case "regexp":
        remote.value = value.flags
          ? { pattern: value.source, flags: value.flags }
          : { pattern: value.source };
        break;
      case "window":
        remote.value = { context: run.context };
        break;
      case "node": {
        remote.sharedId = `${run.realm}.${kasumi.nodeId(value)}`;
        const node = { nodeType: value.nodeType, childNodeCount: value.childNodes.length };
        if (domDepth !== 0) {
          const below = domDepth === null ? null : domDepth - 1;
          node.children = Array.from(value.childNodes, (child) =>
            serialize(child, depth, below, "none", run),
          );
        }
        if (value.nodeType === 1) {
          node.localName = value.localName;
          // The parser only builds HTML elements so far.
          node.namespaceURI = XHTML;
          node.attributes = Object.fromEntries(
            value.getAttributeNames().map((name) => [name, value.getAttribute(name)]),
          );
          node.shadowRoot = null;
        } else if (value.nodeValue !== null) {
          node.nodeValue = value.nodeValue;
        }
        remote.value = node;
        break;
      }
    }
    return remote;
  };

  const list = (value, what) =>
    Array.isArray(value) ? value : fail("invalid argument", `the value of ${what} must be a list`);
  const text = (value, what) =>
    typeof value === "string"
      ? value
      : fail("invalid argument", `the value of ${what} must be a string`);

  // "Deserialize a local value".
  const deserialize = (local, realm) => {
    if (local === null || typeof local !== "object")
      fail("invalid argument", "a value must be an object");
    if ("sharedId" in local) {
      const [owner, id] = text(local.sharedId, "sharedId").split(".");
      const node = owner === realm && /^\d+$/.test(id) ? kasumi.node(Number(id)) : undefined;
      return node ?? fail("no such node", `no node has the sharedId ${local.sharedId}`);
    }
    if ("handle" in local) {
      if (!handles.has(local.handle))
        fail("no such handle", `no object has the handle ${local.handle}`);
      return handles.get(local.handle);
    }
    const inner = (item) => deserialize(item, realm);
    const entries = (pairs, what) =>
      list(pairs, what).map((pair) => {
        if (!Array.isArray(pair) || pair.length !== 2)
          fail("invalid argument", `an entry of ${what} must be a pair`);
        return [typeof pair[0] === "string" ? pair[0] : inner(pair[0]), inner(pair[1])];
      });
    switch (local.type) {
      case "undefined":
        return undefined;
      case "null":
        return null;
      case "string":
        return text(local.value, "a string");
      case "boolean":
        return typeof local.value === "boolean"
          ? local.value
          : fail("invalid argument", "the value of a boolean must be a boolean");
      case "number":
        if (typeof local.value === "number") return local.value;
        if (["NaN", "-0", "Infinity", "-Infinity"].includes(local.value))
          return Number(local.value);
        return fail(
          "invalid argument",
          "the value of a number must be a number or a special number",
        );
      case "bigint":
        try {
          return BigInt(text(local.value, "a bigint"));
        } catch (error) {
          return error.bidi
            ? fail(error.bidi.error, error.bidi.message)
            : fail("invalid argument", "the value of a bigint must be an integer");
        }
      case "array":
        return list(local.value, "an array").map(inner);
      case "set":
        return new Set(list(local.value, "a set").map(inner));
      case "map":
        return new Map(entries(local.value, "a map"));
      case "object": {
        const object = {};
        for (const [key, item] of entries(local.value, "an object")) object[key] = item;
        return object;
      }
      case "date": {
        const date = new Date(text(local.value, "a date"));
        return Number.isNaN(date.getTime())
          ? fail("invalid argument", "the value of a date must be a date")
          : date;
      }
      case "regexp":
        if (local.value === null || typeof local.value !== "object")
          fail("invalid argument", "the value of a regexp must be an object");
        try {
          return new RegExp(
            text(local.value.pattern, "a regexp's pattern"),
            local.value.flags === undefined ? "" : text(local.value.flags, "a regexp's flags"),
          );
        } catch (error) {
          return error.bidi
            ? fail(error.bidi.error, error.bidi.message)
            : fail("invalid argument", String(error));
        }
    }
    return fail("invalid argument", `unknown type of value: ${local.type}`);
  };

  // An EvaluateResult for a completion value or a thrown value.
  const outcome = (value, threw, request, realm) => {
    const run = { realm, context: request.context, seen: new Map(), lastInternalId: 0 };
    const remote = serialize(
      value,
      request.maxObjectDepth,
      request.maxDomDepth,
      request.ownership,
      run,
    );
    if (!threw) return { type: "success", result: remote };
    let message = "";
    try {
      message = String(value);
    } catch {}
    return {
      type: "exception",
      exceptionDetails: {
        columnNumber: 0,
        exception: remote,
        lineNumber: 0,
        stackTrace: { callFrames: [] },
        text: message,
      },
    };
  };

  // "Locate nodes using inner text": the deepest elements whose text is the
  // text that is searched for or, for a partial match, contains it.
  const withText = (nodes, locator, depth) => {
    const found = [];
    const fold = (text) => (locator.ignoreCase ? text.toLowerCase() : text);
    const partial = locator.matchType === "partial";
    for (const node of nodes) {
      if (node.nodeType === 9 || node.nodeType === 11) {
        found.push(...withText([...node.children], locator, depth));
        continue;
      }
      const rendered = kasumi.renderedText(node);
      if (rendered === null) continue;
      const text = fold(rendered);
      if (!text.includes(fold(locator.value))) continue;
      const children = [...node.children];
      const below =
        children.length === 0 || depth === 0
          ? []
          : withText(children, locator, depth === null ? null : depth - 1);
      if (below.length > 0) found.push(...below);
      else if (partial || text === fold(locator.value)) found.push(node);
    }
    return found;
  };

  // The nodes a locator selects, starting from `starts`, without duplicates.
  const locate = (locator, starts) => {
    switch (locator.type) {
      case "css":
        try {
          return [
            ...new Set(starts.flatMap((start) => [...start.querySelectorAll(locator.value)])),
          ];
        } catch (error) {
          return fail("invalid selector", String(error));
        }
      case "innerText":
        if (locator.value === "") fail("invalid selector", "the text to search for is empty");
        return withText(starts, locator, locator.maxDepth ?? null);
      case "accessibility":
        return kasumi.accessible(starts, locator.value.role ?? null, locator.value.name ?? null);
    }
    return fail("unknown error", `unknown locator: ${locator.type}`);
  };

  // The outcome of a script, once the promise it produced has settled if the
  // command asked to wait for it. Like Chromium, this waits for anything with
  // a `then` method. `undefined`: the answer comes later.
  const settled = (value, threw, request, realm, later) => {
    let awaited = false;
    try {
      const thenable = value !== null && ["object", "function"].includes(typeof value);
      awaited = request.awaitPromise && !threw && thenable && typeof value.then === "function";
    } catch (error) {
      return outcome(error, true, request, realm);
    }
    if (!awaited) return outcome(value, threw, request, realm);
    kasumi.later(
      later,
      Promise.resolve(value).then(
        (result) => JSON.stringify(outcome(result, false, request, realm)),
        (reason) => JSON.stringify(outcome(reason, true, request, realm)),
      ),
    );
    return undefined;
  };

  const handle = (realm, request, later, value, threw) => {
    switch (request.op) {
      case "evaluate":
        return settled(value, threw, request, realm, later);
      case "call": {
        const args = request.arguments.map((argument) => deserialize(argument, realm));
        const self = request.this === undefined ? undefined : deserialize(request.this, realm);
        let result;
        try {
          // The declaration is evaluated in the global scope, like a script.
          result = Reflect.apply((0, eval)(`(${request.functionDeclaration}\n)`), self, args);
        } catch (error) {
          return outcome(error, true, request, realm);
        }
        return settled(result, false, request, realm, later);
      }
      case "locate": {
        const starts = request.startNodes
          ? request.startNodes.map((start) => deserialize(start, realm))
          : [document];
        const nodes = locate(request.locator, starts).slice(0, request.maxNodeCount ?? undefined);
        const options = { ...request, ownership: "none" };
        return { nodes: nodes.map((node) => outcome(node, false, options, realm).result) };
      }
      case "disown":
        for (const owned of request.handles) handles.delete(owned);
        return {};
    }
    return fail("unknown error", `unknown operation: ${request.op}`);
  };

  return (realm, request, later, value, threw) => {
    try {
      const answer = handle(realm, JSON.parse(request), later, value, threw);
      return answer === undefined ? undefined : JSON.stringify(answer);
    } catch (error) {
      if (error && error.bidi) return JSON.stringify(error.bidi);
      throw error;
    }
  };
})();
