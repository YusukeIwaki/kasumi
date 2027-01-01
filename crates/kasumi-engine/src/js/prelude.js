// The Web API surface of a kasumi realm, implemented on top of the engine's
// host function. Nodes are identified by numeric ids on the engine side; this
// file keeps one wrapper object per id so that identity (===) holds.
(() => {
  "use strict";

  const host = globalThis.__kasumi_host;
  delete globalThis.__kasumi_host;

  const ID = Symbol("id");
  const KEY = Symbol("constructor key");
  // The size of the viewport, which is fixed.
  const VIEWPORT_WIDTH = 1280;
  const VIEWPORT_HEIGHT = 1024;
  const wrappers = new Map();
  const ids = (list) => (list === "" ? [] : list.split(",").map(Number));

  // Host errors arrive as "Name: message"; rethrow them as the matching exception.
  const call = (...args) => {
    try {
      return host(...args);
    } catch (error) {
      const [, name, message] = /^(\w+): (.*)$/s.exec(String(error)) ?? [];
      if (name === "SyntaxError") throw new DOMException(message, name);
      if (name) throw new DOMException(message, name);
      throw new TypeError(String(error));
    }
  };

  class DOMException extends Error {
    constructor(message = "", name = "Error") {
      super(message);
      this.name = name;
    }
  }

  const idOf = (node) => {
    if (!(node instanceof Node)) throw new TypeError("parameter is not of type 'Node'");
    return node[ID];
  };
  const toNode = (value) => (value instanceof Node ? value : document.createTextNode(String(value)));
  // DOM §4.2.6: several nodes and strings become one node to insert.
  const toFragment = (values) => {
    if (values.length === 1) return toNode(values[0]);
    const fragment = document.createDocumentFragment();
    for (const value of values) fragment.appendChild(toNode(value));
    return fragment;
  };

  // ---- Events (DOM §2) ----

  const listeners = new WeakMap();
  const EVENT = Symbol("event state");

  class Event {
    constructor(type, init = {}) {
      this.type = String(type);
      this.bubbles = Boolean(init.bubbles);
      this.cancelable = Boolean(init.cancelable);
      this.composed = Boolean(init.composed);
      this.target = null;
      this.currentTarget = null;
      this.eventPhase = 0;
      this.defaultPrevented = false;
      this.isTrusted = false;
      this.timeStamp = Date.now();
      this[EVENT] = { stop: false, stopImmediate: false, passive: false, path: [] };
    }
    preventDefault() {
      if (this.cancelable && !this[EVENT].passive) this.defaultPrevented = true;
    }
    stopPropagation() {
      this[EVENT].stop = true;
    }
    stopImmediatePropagation() {
      this[EVENT].stop = this[EVENT].stopImmediate = true;
    }
    composedPath() {
      return [...this[EVENT].path];
    }
    get srcElement() {
      return this.target;
    }
    get returnValue() {
      return !this.defaultPrevented;
    }
  }
  Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });

  class CustomEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      this.detail = init.detail ?? null;
    }
  }
  class UIEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      this.detail = init.detail ?? 0;
      this.view = init.view ?? null;
    }
  }
  // UI Events: keyboard and mouse events take the same EventModifierInit.
  const EXTRA_KEYS = Symbol("extra modifiers");
  const initModifiers = (event, init) => {
    for (const key of ["ctrlKey", "shiftKey", "altKey", "metaKey"]) event[key] = Boolean(init[key]);
    for (const key of ["AltGraph", "CapsLock", "NumLock", "ScrollLock", "Fn", "Symbol"]) {
      if (init["modifier" + key]) (event[EXTRA_KEYS] ??= []).push(key);
    }
  };
  function getModifierState(key) {
    if (!arguments.length) throw new TypeError("Expected a modifier name");
    key = String(key);
    switch (key) {
      case "Alt": return this.altKey;
      case "Accel":
      case "Control": return this.ctrlKey;
      case "Meta": return this.metaKey;
      case "Shift": return this.shiftKey;
      default: return this[EXTRA_KEYS]?.includes(key) ?? false;
    }
  }
  class MouseEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      for (const key of ["clientX", "clientY", "screenX", "screenY", "button", "buttons"]) this[key] = init[key] ?? 0;
      initModifiers(this, init);
      this.relatedTarget = init.relatedTarget ?? null;
    }
    // Where in the document, as it is scrolled now (CSSOM View §9).
    get pageX() {
      return this.clientX + globalThis.scrollX;
    }
    get pageY() {
      return this.clientY + globalThis.scrollY;
    }
  }
  class KeyboardEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      this.key = init.key ?? "";
      this.code = init.code ?? "";
      this.location = init.location ?? 0;
      this.keyCode = this.which = init.keyCode ?? 0;
      this.charCode = init.charCode ?? 0;
      initModifiers(this, init);
      this.repeat = Boolean(init.repeat);
    }
  }
  Object.assign(KeyboardEvent.prototype, { getModifierState });
  Object.assign(MouseEvent.prototype, { getModifierState });
  class InputEvent extends UIEvent {
    #ranges;
    constructor(type, init = {}) {
      super(type, init);
      this.data = init.data ?? null;
      this.inputType = init.inputType ?? "";
      this.isComposing = Boolean(init.isComposing);
      this.dataTransfer = init.dataTransfer ?? null;
      this.#ranges = [...(init.targetRanges ?? [])];
    }
    // Input Events §4.1: what the input is about to change (none for a text control).
    getTargetRanges() {
      return [...this.#ranges];
    }
  }
  class FocusEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      this.relatedTarget = init.relatedTarget ?? null;
    }
  }
  class PointerEvent extends MouseEvent {
    constructor(type, init = {}) {
      super(type, init);
      this.pointerId = init.pointerId ?? 0;
      this.pointerType = init.pointerType ?? "";
      this.isPrimary = Boolean(init.isPrimary);
      this.width = init.width ?? 1;
      this.height = init.height ?? 1;
      this.pressure = init.pressure ?? 0;
    }
  }

  // `window.event`: the event whose listeners are running.
  let currentEvent;
  const invoke = (target, event, phase) => {
    if (target === windowTarget || target instanceof Element) materialize(target, event.type);
    event.currentTarget = target === windowTarget ? globalThis : target;
    event.eventPhase = phase;
    // `window.onload = fn`: see where these properties are made. It runs
    // before the listeners, and instead of the handler in an attribute of body.
    const direct = target === windowTarget && phase !== 1 ? globalThis[`on${event.type}`] : null;
    if (typeof direct === "function") {
      const outer = currentEvent;
      currentEvent = event;
      try {
        // HTML §8.1.8.1: window.onerror uses five arguments and true cancels.
        if (event.type === "error" && event instanceof interfaceOf("ErrorEvent")) {
          if (direct.call(globalThis, event.message, event.filename, event.lineno, event.colno, event.error) === true) event.preventDefault();
        } else if (direct.call(globalThis, event) === false) event.preventDefault();
      } catch (error) {
        reportError(error);
      }
      currentEvent = outer;
    }
    const list = listeners.get(target)?.get(event.type);
    if (!list) return;
    // Listeners added during dispatch do not run for this event (DOM §2.10).
    for (const listener of [...list]) {
      if (event[EVENT].stopImmediate) break;
      if (!list.includes(listener)) continue;
      if (phase === 1 && !listener.capture) continue;
      if (phase === 3 && listener.capture) continue;
      if (listener.once) list.splice(list.indexOf(listener), 1);
      const outer = currentEvent;
      currentEvent = event;
      event[EVENT].passive = listener.passive;
      try {
        if (typeof listener.callback === "function") listener.callback.call(event.currentTarget, event);
        else listener.callback.handleEvent(event);
      } catch (error) {
        reportError(error);
      }
      event[EVENT].passive = false;
      currentEvent = outer;
    }
  };
  // DOM §2.7 "default passive value": listeners of these events on the window,
  // the document, its root element and the body cannot stop scrolling unless
  // they say they may.
  const PASSIVE_BY_DEFAULT = ["touchstart", "touchmove", "wheel", "mousewheel"];
  const passiveByDefault = (target, type) =>
    PASSIVE_BY_DEFAULT.includes(type) && (target === windowTarget || target === document || target === document.documentElement || target === document.body);

  class EventTarget {
    addEventListener(type, callback, options) {
      if (callback == null) return;
      const capture = typeof options === "boolean" ? options : Boolean(options?.capture);
      let byType = listeners.get(this);
      if (!byType) listeners.set(this, (byType = new Map()));
      let list = byType.get(type);
      if (!list) byType.set(type, (list = []));
      if (list.some((l) => l.callback === callback && l.capture === capture)) return;
      const passive = typeof options === "object" && options?.passive != null ? Boolean(options.passive) : passiveByDefault(this, type);
      list.push({ callback, capture, once: Boolean(options?.once), passive });
    }
    removeEventListener(type, callback, options) {
      const capture = typeof options === "boolean" ? options : Boolean(options?.capture);
      const list = listeners.get(this)?.get(type);
      const index = list?.findIndex((l) => l.callback === callback && l.capture === capture) ?? -1;
      if (index >= 0) list.splice(index, 1);
    }
    // DOM §2.9 Dispatching events
    dispatchEvent(event) {
      if (!(event instanceof Event)) throw new TypeError("parameter 1 is not of type 'Event'");
      const path = [];
      if (this instanceof Node) {
        for (let node = this.parentNode; node; node = node.parentNode) path.push(node);
        // The load event does not propagate to the window.
        if (this.isConnected && event.type !== "load") path.push(windowTarget);
      }
      event.target = this === windowTarget ? globalThis : this;
      event[EVENT].path = [event.target, ...path.map((t) => (t === windowTarget ? globalThis : t))];
      // A click activates the nearest element that has something to do
      // (steps 5.4 to 5.9.6, and 11 and 12).
      let activated = null;
      if (event instanceof MouseEvent && event.type === "click") {
        activated = [this, ...(event.bubbles ? path : [])].map((target) => user().activation(target)).find(Boolean) ?? null;
      }
      const undo = activated?.before?.();
      for (let i = path.length - 1; i >= 0 && !event[EVENT].stop; i--) invoke(path[i], event, 1);
      if (!event[EVENT].stop) invoke(this, event, 2);
      if (event.bubbles) for (let i = 0; i < path.length && !event[EVENT].stop; i++) invoke(path[i], event, 3);
      event.currentTarget = null;
      event.eventPhase = 0;
      if (event.defaultPrevented) undo?.();
      else activated?.after?.(event);
      return !event.defaultPrevented;
    }
  }

  // Event handlers (HTML §8.1.8.1): `target.onclick = fn` and the content
  // attribute `onclick="..."`. A handler has one place among the listeners
  // of its target, from when it is first set, whatever it is changed to later.
  const HANDLERS = Symbol("handlers");
  // On body, these are the handlers of the window (HTML §8.1.8.2).
  const WINDOW_HANDLERS = ["load", "error", "resize", "scroll", "focus", "blur", "hashchange", "popstate", "beforeunload", "unload", "pageshow", "pagehide", "message", "online", "offline", "storage"];
  const handlerSlot = (target, type, front) => {
    const slots = (target[HANDLERS] ??= {});
    if (slots[type]) return slots[type];
    // `source`: the text of the attribute, until it is compiled.
    const slot = (slots[type] = { handler: null, source: null });
    const listener = {
      capture: false,
      once: false,
      callback(event) {
        if (target === windowTarget && typeof globalThis[`on${type}`] === "function") return;
        const handler = currentHandler(target, type);
        // HTML §8.1.8.1 the event handler processing algorithm: false cancels.
        if (handler && handler.call(this, event) === false) event.preventDefault();
      },
    };
    let byType = listeners.get(target);
    if (!byType) listeners.set(target, (byType = new Map()));
    let list = byType.get(type);
    if (!list) byType.set(type, (list = []));
    if (front) list.unshift(listener);
    else list.push(listener);
    return slot;
  };
  // Where the attribute of the handlers of `target` is written.
  const handlerElement = (target) => (target === windowTarget ? document.body : target instanceof Element ? target : null);
  // Looks at the content attribute, the first time the handler is of interest.
  const materialize = (target, type) => {
    const slots = (target[HANDLERS] ??= {});
    if (type in slots) return;
    const element = handlerElement(target);
    const reflected = element instanceof Element && element.localName === "body" && WINDOW_HANDLERS.includes(type);
    const source = element && reflected === (target === windowTarget) ? element.getAttribute(`on${type}`) : null;
    if (source === null) slots[type] = undefined;
    // It was there before any listener a script has added.
    else handlerSlot(target, type, true).source = source;
  };
  // HTML §8.1.8.1 getting the current value of the event handler: the
  // attribute is compiled when first needed, with the element, its form and
  // the document in scope.
  const currentHandler = (target, type) => {
    materialize(target, type);
    const slot = target[HANDLERS][type];
    if (!slot) return null;
    if (slot.source !== null) {
      const element = handlerElement(target);
      const form = element.form ?? element.closest?.("form") ?? {};
      try {
        const make = Function("__d", "__f", "__e", `with(__d){with(__f){with(__e){return function on${type}(event) {\n${slot.source}\n}}}}`);
        slot.handler = make(document, form, element);
      } catch (error) {
        slot.handler = null;
        console.error(error?.stack ? `${error}\n${error.stack}` : String(error));
      }
      slot.source = null;
    }
    return slot.handler;
  };
  // A script has written or removed the attribute `on<type>` of `element`.
  const handlerAttributeChanged = (element, type) => {
    const target = element.localName === "body" && WINDOW_HANDLERS.includes(type) ? windowTarget : element;
    const source = element.getAttribute(`on${type}`);
    const slots = (target[HANDLERS] ??= {});
    if (source === null && !slots[type]) return void (slots[type] = undefined);
    Object.assign(handlerSlot(target, type, false), { handler: null, source });
  };
  // One accessor for each type on the prototype costs every realm memory:
  // these are the types pages use, not all that HTML defines.
  const HANDLER_TYPES = [
    "click", "dblclick", "mousedown", "mouseup", "mousemove", "mouseover", "mouseout", "mouseenter", "mouseleave", "contextmenu", "auxclick",
    "pointerover", "pointerout", "pointerenter", "pointerleave", "pointermove", "pointerdown", "pointerup",
    "keydown", "keyup", "keypress", "input", "change", "invalid", "visibilitychange", "submit", "reset", "focus", "blur", "load", "error", "scroll",
  ];
  for (const type of HANDLER_TYPES) {
    Object.defineProperty(EventTarget.prototype, `on${type}`, {
      configurable: true,
      enumerable: true,
      get() {
        return currentHandler(this, type);
      },
      set(handler) {
        materialize(this, type);
        if (typeof handler !== "function" && !this[HANDLERS][type]) return;
        Object.assign(handlerSlot(this, type, false), { handler: typeof handler === "function" ? handler : null, source: null });
      },
    });
  }

  // ---- Nodes (DOM §4) ----

  class Node extends EventTarget {
    // `String(node)` is "[object HTMLDivElement]": the name of its interface.
    get [Symbol.toStringTag]() {
      return customs?.is(this) ? "HTMLElement" : this.constructor.name;
    }
    constructor(key, id) {
      if (key !== KEY) throw new TypeError("Illegal constructor");
      super();
      this[ID] = id;
    }
    get nodeType() {
      return call("type", this[ID]);
    }
    get nodeName() {
      return { 3: "#text", 8: "#comment", 9: "#document", 10: "html", 11: "#document-fragment" }[this.nodeType];
    }
    get ownerDocument() {
      return this instanceof Document ? null : documentOf(this);
    }
    get parentNode() {
      return wrap(call("parent", this[ID]));
    }
    get parentElement() {
      const parent = this.parentNode;
      return parent instanceof Element ? parent : null;
    }
    get childNodes() {
      return kept(this, "childNodes", () => liveNodes(() => childrenOf(this)));
    }
    get firstChild() {
      return childrenOf(this)[0] ?? null;
    }
    get lastChild() {
      return childrenOf(this).at(-1) ?? null;
    }
    get nextSibling() {
      const parent = this.parentNode;
      const siblings = parent ? childrenOf(parent) : [];
      return siblings[siblings.indexOf(this) + 1] ?? null;
    }
    get previousSibling() {
      const parent = this.parentNode;
      const siblings = parent ? childrenOf(parent) : [];
      return siblings[siblings.indexOf(this) - 1] ?? null;
    }
    get isConnected() {
      return document.contains(this);
    }
    get nodeValue() {
      return call("data", this[ID]);
    }
    set nodeValue(value) {
      setData(this, String(value ?? ""));
    }
    get textContent() {
      const type = this.nodeType;
      if (type === 3 || type === 8) return call("data", this[ID]);
      if (type === 9 || type === 10) return null;
      return childrenOf(this).map((child) => (child.nodeType === 8 ? "" : child.textContent)).join("");
    }
    set textContent(value) {
      const type = this.nodeType;
      if (type === 3 || type === 8) return void setData(this, String(value ?? ""));
      const text = String(value ?? "");
      replaceAll(this, text === "" ? null : document.createTextNode(text));
    }
    hasChildNodes() {
      return call("children", this[ID]) !== "";
    }
    // DOM §4.4 compareDocumentPosition: compare the two paths from the root.
    compareDocumentPosition(other) {
      if (!(other instanceof Node)) throw new TypeError("Expected a Node");
      if (this === other) return 0;
      const path = (node) => {
        const result = [];
        for (; node; node = node.parentNode) result.push(node);
        return result;
      };
      const before = Node.DOCUMENT_POSITION_PRECEDING;
      const after = Node.DOCUMENT_POSITION_FOLLOWING;
      const a = path(this);
      const b = path(other);
      if (a.at(-1) !== b.at(-1)) {
        // The order of distinct trees is implementation-defined but stable.
        return Node.DOCUMENT_POSITION_DISCONNECTED | Node.DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC |
          (a.at(-1)[ID] < b.at(-1)[ID] ? after : before);
      }
      let parent;
      while (a.length && b.length && a.at(-1) === b.at(-1)) {
        parent = a.pop();
        b.pop();
      }
      if (!a.length) return Node.DOCUMENT_POSITION_CONTAINED_BY | after;
      if (!b.length) return Node.DOCUMENT_POSITION_CONTAINS | before;
      const siblings = ids(call("children", parent[ID]));
      return siblings.indexOf(a.at(-1)[ID]) < siblings.indexOf(b.at(-1)[ID]) ? after : before;
    }
    contains(other) {
      for (let node = other; node; node = node.parentNode) if (node === this) return true;
      return false;
    }
    appendChild(child) {
      return this.insertBefore(child, null);
    }
    insertBefore(child, reference) {
      insert(this, child, reference ?? null);
      return child;
    }
    removeChild(child) {
      if (idOf(child) == null || child.parentNode !== this) {
        throw new DOMException("The node to be removed is not a child of this node.", "NotFoundError");
      }
      detach(child);
      return child;
    }
    replaceChild(child, old) {
      if (old.parentNode !== this) {
        throw new DOMException("The node to be replaced is not a child of this node.", "NotFoundError");
      }
      this.insertBefore(child, old);
      detach(old);
      return old;
    }
    cloneNode(deep = false) {
      const clone = wrap(call("clone", this[ID], Boolean(deep)));
      customs?.upgradeTree(clone);
      return clone;
    }
    isSameNode(other) {
      return this === other;
    }
    // DOM §4.4 "equals".
    isEqualNode(other) {
      if (!(other instanceof Node) || this.nodeType !== other.nodeType) return false;
      const type = this.nodeType;
      if (type === 1) {
        if (this.namespaceURI !== other.namespaceURI || this.localName !== other.localName) return false;
        const names = this.getAttributeNames();
        if (names.length !== other.getAttributeNames().length) return false;
        if (names.some((name) => this.getAttribute(name) !== other.getAttribute(name))) return false;
      } else if (type === 3 || type === 8) {
        if (this.nodeValue !== other.nodeValue) return false;
      } else if (type === 10 && this.name !== other.name) {
        return false;
      }
      const mine = childrenOf(this);
      const theirs = childrenOf(other);
      return mine.length === theirs.length && mine.every((child, index) => child.isEqualNode(theirs[index]));
    }
    getRootNode() {
      let node = this;
      while (node.parentNode) node = node.parentNode;
      return node;
    }
    // ChildNode
    remove() {
      detach(this);
    }
    before(...nodes) {
      this.parentNode?.insertBefore(toFragment(nodes), this);
    }
    after(...nodes) {
      this.parentNode?.insertBefore(toFragment(nodes), this.nextSibling);
    }
    replaceWith(...nodes) {
      const parent = this.parentNode;
      if (!parent) return;
      const next = this.nextSibling;
      detach(this);
      parent.insertBefore(toFragment(nodes), next);
    }
  }
  for (const target of [Node, Node.prototype]) {
    Object.assign(target, {
      ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11,
      DOCUMENT_POSITION_DISCONNECTED: 1, DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4,
      DOCUMENT_POSITION_CONTAINS: 8, DOCUMENT_POSITION_CONTAINED_BY: 16, DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC: 32,
    });
  }

  // ---- Collections (DOM §4.2.10) ----
  //
  // Inside this file, lists of nodes are arrays: `childrenOf`, `elementsOf`
  // and `queryAll`. Scripts get NodeList and HTMLCollection objects, which
  // read their nodes anew when the document has changed since they last did.
  const childrenOf = (node) => ids(call("children", node[ID])).map(wrap);
  const elementsOf = (node) => childrenOf(node).filter((child) => child instanceof Element);
  const selectorText = selector => {
    const text = String(selector);
    if (/:(?:in)?valid\b/i.test(text)) engine.syncPatterns();
    return text;
  };
  const queryAll = (node, selector) => ids(call("query", node[ID], selectorText(selector), true)).map(wrap);

  const NODES = Symbol("nodes");
  const SET_LENGTH = Symbol("set length");
  const isIndex = (key) => typeof key === "string" && /^(0|[1-9]\d*)$/.test(key);
  // Indexed (and for HTMLCollection, named) properties need a proxy.
  const collectionHandler = {
    get(target, key, receiver) {
      if (isIndex(key)) return target[NODES]()[key];
      if (typeof key === "symbol" || key in target) return Reflect.get(target, key, target);
      return target.namedItem?.(key) ?? undefined;
    },
    has(target, key) {
      if (isIndex(key)) return Number(key) < target[NODES]().length;
      return key in target || (typeof key === "string" && Boolean(target.namedItem?.(key)));
    },
    set(target, key, value) {
      if (key === "length") target[SET_LENGTH]?.(Number(value));
      return true;
    },
    defineProperty: () => false,
    deleteProperty: () => false,
    ownKeys: (target) => target[NODES]().map((_, index) => String(index)),
    getOwnPropertyDescriptor(target, key) {
      const nodes = target[NODES]();
      if (isIndex(key) && Number(key) < nodes.length) {
        return { value: nodes[key], enumerable: true, configurable: true, writable: false };
      }
      return undefined;
    },
  };
  // `read`: the nodes now. `live`: whether to read again after a change.
  const collection = (type, read, live, setLength) => {
    const list = Object.create(type.prototype);
    list[SET_LENGTH] = setLength;
    let nodes = null;
    let revision = -1;
    list[NODES] = () => {
      if (nodes === null || live) {
        const current = live ? call("revision") : 0;
        if (nodes === null || current !== revision) nodes = read();
        revision = current;
      }
      return nodes;
    };
    return new Proxy(list, collectionHandler);
  };
  class NodeList {
    constructor() {
      throw new TypeError("Illegal constructor");
    }
    get length() {
      return this[NODES]().length;
    }
    item(index) {
      return this[NODES]()[index] ?? null;
    }
    forEach(callback, thisArg) {
      this[NODES]().forEach((node, index) => callback.call(thisArg, node, index, this));
    }
    keys() {
      return this[NODES]().keys();
    }
    values() {
      return this[NODES]().values();
    }
    entries() {
      return this[NODES]().entries();
    }
    [Symbol.iterator]() {
      return this[NODES]().values();
    }
    get [Symbol.toStringTag]() {
      return "NodeList";
    }
  }
  class HTMLCollection {
    constructor() {
      throw new TypeError("Illegal constructor");
    }
    get length() {
      return this[NODES]().length;
    }
    item(index) {
      return this[NODES]()[index] ?? null;
    }
    // DOM §4.2.10.2: the first element with that id or, for HTML elements, name.
    namedItem(name) {
      if (name === "") return null;
      return this[NODES]().find((e) => e.getAttribute("id") === name || (e instanceof HTMLElement && e.getAttribute("name") === name)) ?? null;
    }
    [Symbol.iterator]() {
      return this[NODES]().values();
    }
    get [Symbol.toStringTag]() {
      return "HTMLCollection";
    }
  }
  const nodeList = (nodes) => collection(NodeList, () => nodes, false);
  const liveNodes = (read) => collection(NodeList, read, true);
  const liveElements = (read, setLength) => collection(HTMLCollection, read, true, setLength);
  // The collections of a node that are the same object each time they are asked for.
  const KEPT = Symbol("collections");
  const kept = (node, name, make) => ((node[KEPT] ??= {})[name] ??= make());

  // ---- Changing the tree, and telling the mutation observers (DOM §4.3) ----
  //
  // Every change a script makes goes through the functions here. What the
  // parser adds while the document loads does not, and is not observed.

  // The observers are made when a script first names MutationObserver:
  // until then nothing is observed, and the functions in here do not exist.
  let observers = null;
  // Ranges and node iterators follow the changes of the tree (DOM §5.5,
  // §6.1). They are made when a script first asks for one (`makeRanges`);
  // until then there is nothing to tell.
  let rangeApi = null;
  const observing = () => observers !== null && observers.registrations.length > 0;
  const queueRecord = (target, record) => observers.queueRecord(target, record);
  const keepObserving = (parent, removed) => observers.keepObserving(parent, removed);
  const makeObservers = () => {
    // Registrations: { observer, node, options, transient }.
    const registrations = [];
    const observeParser = () => {
      if (internals.readyState === "loading") call("observeParser", registrations.some(r => r.options.childList));
    };
    let delivering = false;
    // DOM §4.3.2 queue a mutation record: for the observers of the target, and
    // of its ancestors when they asked for the subtree.
    const queueRecord = (target, record) => {
      const interested = new Map();
      let ancestor = target;
      for (let depth = 0; ancestor; ancestor = ancestor.parentNode, depth++) {
        for (const { observer, node, options } of registrations) {
          if (node !== ancestor || (depth > 0 && !options.subtree)) continue;
          if (record.type === "attributes" && (!options.attributes || (options.attributeFilter && !options.attributeFilter.includes(record.attributeName)))) continue;
          if (record.type === "characterData" && !options.characterData) continue;
          if (record.type === "childList" && !options.childList) continue;
          const wantsOld = record.type === "attributes" ? options.attributeOldValue : options.characterDataOldValue;
          interested.set(observer, interested.get(observer) || Boolean(wantsOld));
        }
      }
      for (const [observer, wantsOld] of interested) {
        observer[RECORDS].push(
          Object.assign(Object.create(mutationRecordPrototype), {
            type: record.type,
            target,
            addedNodes: nodeList(record.addedNodes ?? []),
            removedNodes: nodeList(record.removedNodes ?? []),
            previousSibling: record.previousSibling ?? null,
            nextSibling: record.nextSibling ?? null,
            attributeName: record.attributeName ?? null,
            attributeNamespace: null,
            oldValue: wantsOld ? (record.oldValue ?? null) : null,
          }),
        );
      }
      if (interested.size && !delivering) {
        delivering = true;
        Promise.resolve().then(notifyObservers);
      }
    };
    const RECORDS = Symbol("records");
    const mutationRecordPrototype = { get [Symbol.toStringTag]() { return "MutationRecord"; } };
    // DOM §4.3.1 notify mutation observers.
    const notifyObservers = () => {
      delivering = false;
      for (const observer of new Set(registrations.map((registration) => registration.observer))) {
        const records = observer[RECORDS].splice(0);
        // Transient registrations last until the observer has been told.
        for (let i = registrations.length - 1; i >= 0; i--) {
          if (registrations[i].observer === observer && registrations[i].transient) registrations.splice(i, 1);
        }
        if (records.length === 0) continue;
        try {
          observer[CALLBACK].call(observer, records, observer);
        } catch (error) {
          console.error(error?.stack ? `${error}\n${error.stack}` : String(error));
        }
      }
    };
    const CALLBACK = Symbol("callback");
    // DOM §4.2.3 remove, step 15: who watched the subtree of `parent` goes on
    // watching the removed node until told about it.
    const keepObserving = (parent, removed) => {
      for (let ancestor = parent; ancestor; ancestor = ancestor.parentNode) {
        for (const { observer, node, options } of [...registrations]) {
          if (node === ancestor && options.subtree) registrations.push({ observer, node: removed, options, transient: true });
        }
      }
    };
    class MutationObserver {
      constructor(callback) {
        if (typeof callback !== "function") throw new TypeError("parameter 1 is not of type 'Function'");
        this[CALLBACK] = callback;
        this[RECORDS] = [];
      }
      observe(target, options = {}) {
        if (!(target instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'");
        const given = { ...options };
        // DOM §4.3.1: asking for old values or a filter implies the kind of change.
        if (given.attributes === undefined && (given.attributeOldValue !== undefined || given.attributeFilter !== undefined)) given.attributes = true;
        if (given.characterData === undefined && given.characterDataOldValue !== undefined) given.characterData = true;
        if (!given.childList && !given.attributes && !given.characterData) {
          throw new TypeError("The options object must set at least one of 'attributes', 'characterData', or 'childList' to true.");
        }
        if (given.attributeFilter) given.attributeFilter = [...given.attributeFilter].map(String);
        const existing = registrations.find((r) => r.observer === this && r.node === target && !r.transient);
        if (existing) existing.options = given;
        else registrations.push({ observer: this, node: target, options: given, transient: false });
        observeParser();
      }
      disconnect() {
        for (let i = registrations.length - 1; i >= 0; i--) if (registrations[i].observer === this) registrations.splice(i, 1);
        this[RECORDS].length = 0;
        observeParser();
      }
      takeRecords() {
        return this[RECORDS].splice(0);
      }
      get [Symbol.toStringTag]() {
        return "MutationObserver";
      }
    }
    return { registrations, queueRecord, keepObserving, MutationObserver };
  };

  // HTML §7.2.2.3. Global declarations shadow these inherited names.
  // JSC disallows proxies in the global prototype chain. Keep only the
  // keys here and resolve the current elements in tree order on each read.
  const windowPrototype = Object.getPrototypeOf(globalThis);
  let windowNames;
  const syncWindowNames = () => {
    const names = call("windowNames");
    if (!names && !windowNames) return;
    const next = new Set(names.split("\0"));
    next.delete("");
    if (windowNames) {
      for (const key of windowNames) if (!next.has(key)) delete windowPrototype[key];
    }
    for (const key of next) {
      if (windowNames?.has(key)) continue;
      if (key in windowPrototype) {
        next.delete(key);
        continue;
      }
      Object.defineProperty(windowPrototype, key, {
        configurable: true,
        get() {
          const read = () => ids(call("namedItems", key)).map(wrap);
          const items = read();
          return items.length > 1 ? liveElements(read) : items[0];
        },
        set(value) {
          Object.defineProperty(this, key, { value, configurable: true, enumerable: true, writable: true });
        },
      });
    }
    windowNames = next;
  };
  // Custom elements, once a script has asked for `customElements`.
  let customs = null;
  const attributeChanged = (element, name, oldValue) => {
    customs?.attribute(element, name, oldValue);
    if (element[ATTR_NODES]) attributeNodes.changed(element, oldValue);
    if (/^(id|name)$/i.test(name) && element.isConnected) syncWindowNames();
    if (name === "pattern" || (name === "value" && element.hasAttribute("pattern"))) engine.syncPatterns();
    if (name.startsWith("on")) handlerAttributeChanged(element, name.slice(2));
    // A script in the document that gets its address is prepared then.
    if (name === "src" && oldValue === null && element.localName === "script") runInserted([element]);
    if (observing()) queueRecord(element, { type: "attributes", attributeName: name, oldValue });
  };
  // DOM §4.10 replace data: `change` is [offset, count, length of what
  // replaces them], and all of the data when it is left out.
  const setData = (node, data, change) => {
    const oldValue = observing() || rangeApi ? call("data", node[ID]) : null;
    call("setData", node[ID], data);
    rangeApi?.dataReplaced(node, ...(change ?? [0, oldValue.length, data.length]));
    if (observing()) queueRecord(node, { type: "characterData", oldValue });
  };
  // Takes `node` out of its parent.
  const detach = (node) => {
    const left = customs?.leaving([node]);
    detachNow(node);
    if (left) customs.left(left);
  };
  const detachNow = (node) => {
    rangeApi?.removing(node);
    beforeRemoval?.(node);
    if (!observing()) {
      if (call("remove", node[ID])) syncWindowNames();
      return;
    }
    const parent = node.parentNode;
    const [previousSibling, nextSibling] = [node.previousSibling, node.nextSibling];
    if (call("remove", node[ID])) syncWindowNames();
    if (!parent) return;
    queueRecord(parent, { type: "childList", removedNodes: [node], previousSibling, nextSibling });
    keepObserving(parent, node);
  };
  // DOM §4.2.3 insert `node` (or the children of a fragment) into `parent` before `reference`.
  const insert = (parent, node, reference) => {
    if (!customs) return insertNow(parent, node, reference);
    const added = node instanceof DocumentFragment ? childrenOf(node) : [node];
    const left = customs.leaving(added);
    insertNow(parent, node, reference);
    customs.left(left);
    customs.connected(added);
  };
  const insertNow = (parent, node, reference) => {
    const [parentId, nodeId, referenceId] = [parent[ID], idOf(node), reference === null ? null : idOf(reference)];
    const added = node instanceof DocumentFragment ? childrenOf(node) : [node];
    if (beforeRemoval && (node instanceof DocumentFragment || (!observing() && node !== reference && node.parentNode))) {
      for (const child of added) beforeRemoval(child);
    }
    if (!observing()) {
      // A node that moves is first removed from where it is.
      if (rangeApi && node !== reference && !(node instanceof DocumentFragment)) rangeApi.removing(node);
      if (call("insertBefore", parentId, nodeId, referenceId)) syncWindowNames();
      rangeApi?.inserted(parent, added);
      return runInserted(added);
    }
    // A node that moves is first removed from where it is.
    if (node instanceof DocumentFragment) {
      if (added.length) queueRecord(node, { type: "childList", removedNodes: added });
    } else if (node.parentNode && node !== reference) {
      detachNow(node);
    }
    if (call("insertBefore", parentId, nodeId, referenceId)) syncWindowNames();
    if (added.length === 0) return;
    rangeApi?.inserted(parent, added);
    queueRecord(parent, { type: "childList", addedNodes: added, previousSibling: added[0].previousSibling, nextSibling: added.at(-1).nextSibling });
    runInserted(added);
  };
  // DOM §4.2.3 replace all the children of `parent` with `node` (null: with nothing).
  const replaceAll = (parent, node) => {
    if (!customs) return replaceAllNow(parent, node);
    const added = node === null ? [] : node instanceof DocumentFragment ? childrenOf(node) : [node];
    const left = customs.leaving([...childrenOf(parent), ...added]);
    replaceAllNow(parent, node);
    customs.left(left);
    customs.connected(added);
  };
  const replaceAllNow = (parent, node) => {
    const removed = childrenOf(parent);
    let namesChanged = false;
    for (const child of removed) {
      rangeApi?.removing(child);
      beforeRemoval?.(child);
      if (call("remove", child[ID])) namesChanged = true;
    }
    const added = node === null ? [] : node instanceof DocumentFragment ? childrenOf(node) : [node];
    if (beforeRemoval) for (const child of added) beforeRemoval(child);
    if (node !== null && call("insertBefore", parent[ID], idOf(node), null)) namesChanged = true;
    if (namesChanged) syncWindowNames();
    if (observing() && (removed.length || added.length)) {
      queueRecord(parent, { type: "childList", addedNodes: added, removedNodes: removed });
      for (const child of removed) keepObserving(parent, child);
    }
  };

  class CharacterData extends Node {
    get data() {
      return call("data", this[ID]);
    }
    set data(value) {
      setData(this, String(value ?? ""));
    }
    get length() {
      return this.data.length;
    }
    // DOM §4.10: the parts of the data, counted in UTF-16 code units.
    substringData(offset, count) {
      const data = this.data;
      if (offset > data.length) throw new DOMException(`Failed to execute 'substringData' on 'CharacterData': The offset ${offset} is larger than the data's length (${data.length}).`, "IndexSizeError");
      return data.substr(offset, count);
    }
    appendData(data) {
      this.replaceData(this.length, 0, data);
    }
    insertData(offset, data) {
      this.replaceData(offset, 0, data);
    }
    deleteData(offset, count) {
      this.replaceData(offset, count, "");
    }
    replaceData(offset, count, data) {
      const old = this.data;
      offset >>>= 0;
      count >>>= 0;
      if (offset > old.length) throw new DOMException(`Failed to execute 'replaceData' on 'CharacterData': The offset ${offset} is larger than the data's length (${old.length}).`, "IndexSizeError");
      count = Math.min(count, old.length - offset);
      data = String(data);
      setData(this, old.slice(0, offset) + data + old.slice(offset + count), [offset, count, data.length]);
    }
  }
  class Text extends CharacterData {
    get wholeText() {
      return this.data;
    }
  }
  class Comment extends CharacterData {}
  class DocumentType extends Node {
    get name() {
      return otherDocuments?.doctypes.get(this)?.name ?? "html";
    }
    get publicId() {
      return otherDocuments?.doctypes.get(this)?.publicId ?? "";
    }
    get systemId() {
      return otherDocuments?.doctypes.get(this)?.systemId ?? "";
    }
  }

  // ---- Documents that are not shown (DOM §4.5.1) ----
  //
  // `document.implementation` makes documents that no window shows: a
  // place to parse markup without running it. Their nodes live in the same
  // tree store as the page, under a root of their own, so a node moves
  // between documents like between any two parents. Nothing in them is
  // connected to the page: no script runs, no sheet applies, nothing loads.
  // Made when a script first asks for `document.implementation`.
  let otherDocuments = null;
  // The document of a node: the root it hangs under, or else the document
  // that made it (DOM §4.4 "node document").
  const documentOf = (node) => {
    if (!otherDocuments) return document;
    let root = node;
    for (let parent = root.parentNode; parent; parent = parent.parentNode) root = parent;
    return root instanceof Document ? root : (otherDocuments.madeBy.get(root) ?? document);
  };
  // What a document made belongs to it until it is put somewhere.
  const madeIn = (owner, node) => {
    if (owner !== document) otherDocuments.madeBy.set(node, owner);
    else otherDocuments?.madeBy.delete(node);
    return node;
  };
  const makeOtherDocuments = () => {
    const KEY2 = Symbol("made by the engine");
    const madeBy = new WeakMap();
    const doctypes = new WeakMap();
    const contentTypes = new WeakMap();
    // The address of a document DOMParser made: that of the document that asked.
    const addresses = new WeakMap();
    const implementations = new WeakMap();
    class XMLDocument extends Document {}
    Object.defineProperty(XMLDocument.prototype, Symbol.toStringTag, { configurable: true, value: "XMLDocument" });
    const doctype = (name, publicId, systemId) => {
      const type = wrap(call("createDoctype"));
      doctypes.set(type, { name, publicId, systemId });
      return type;
    };
    const element = (parent, name) => {
      const made = wrap(call("createElement", name));
      insert(parent, made, null);
      return made;
    };
    class DOMImplementation {
      #owner;
      constructor(key, owner) {
        if (key !== KEY2) throw new TypeError("Illegal constructor");
        this.#owner = owner;
      }
      createDocumentType(name, publicId, systemId) {
        if (arguments.length < 3) throw new TypeError("Failed to execute 'createDocumentType' on 'DOMImplementation': 3 arguments required.");
        return madeIn(this.#owner, doctype(String(name), String(publicId), String(systemId)));
      }
      createHTMLDocument(title) {
        const made = wrap(call("createDocumentNode"));
        insert(made, doctype("html", "", ""), null);
        const html = element(made, "html");
        const head = element(html, "head");
        if (title !== undefined) element(head, "title").textContent = String(title);
        element(html, "body");
        return made;
      }
      createDocument(namespace, qualifiedName, type = null) {
        const id = call("createDocumentNode");
        const made = new XMLDocument(KEY, id);
        wrappers.set(id, made);
        const name = qualifiedName === null ? "" : String(qualifiedName);
        if (type !== null) insert(made, type, null);
        if (name !== "") insert(made, wrap(call("createElement", name, namespace === null ? "" : String(namespace))), null);
        contentTypes.set(made, { [HTML_NAMESPACE]: "application/xhtml+xml", "http://www.w3.org/2000/svg": "image/svg+xml" }[namespace] ?? "application/xml");
        return made;
      }
      // DOM §4.5.1: there for old scripts, and always true.
      hasFeature() {
        return true;
      }
    }
    Object.defineProperty(DOMImplementation.prototype, Symbol.toStringTag, { configurable: true, value: "DOMImplementation" });
    const implementationOf = (owner) => {
      if (!implementations.has(owner)) implementations.set(owner, new DOMImplementation(KEY2, owner));
      return implementations.get(owner);
    };
    return { madeBy, doctypes, contentTypes, addresses, implementationOf, DOMImplementation, XMLDocument };
  };
  const others = () => (otherDocuments ??= makeOtherDocuments());

  // ParentNode, shared by Document, DocumentFragment and Element.
  const ParentNode = {
    children: {
      get() {
        return kept(this, "children", () => liveElements(() => elementsOf(this)));
      },
    },
    firstElementChild: {
      get() {
        return elementsOf(this)[0] ?? null;
      },
    },
    lastElementChild: {
      get() {
        return elementsOf(this).at(-1) ?? null;
      },
    },
    childElementCount: {
      get() {
        return elementsOf(this).length;
      },
    },
    querySelector: {
      value(selector) {
        return wrap(ids(call("query", this[ID], selectorText(selector), false))[0]);
      },
    },
    querySelectorAll: {
      value(selector) {
        return nodeList(queryAll(this, selector));
      },
    },
    getElementsByTagName: {
      value(name) {
        const selector = name === "*" ? "*" : String(name).toLowerCase();
        return liveElements(() => queryAll(this, selector));
      },
    },
    getElementsByClassName: {
      value(names) {
        const classes = String(names).split(/\s+/).filter(Boolean);
        const has = (element) => {
          const own = (element.getAttribute("class") ?? "").split(/\s+/);
          return classes.length > 0 && classes.every((name) => own.includes(name));
        };
        return liveElements(() => queryAll(this, "*").filter(has));
      },
    },
    append: {
      value(...nodes) {
        this.appendChild(toFragment(nodes));
      },
    },
    prepend: {
      value(...nodes) {
        this.insertBefore(toFragment(nodes), this.firstChild);
      },
    },
    replaceChildren: {
      value(...nodes) {
        replaceAll(this, nodes.length ? toFragment(nodes) : null);
      },
    },
  };

  class DocumentFragment extends Node {
    getElementById(id) {
      return queryAll(this, "*").find((element) => element.id === id) ?? null;
    }
  }
  Object.defineProperties(DocumentFragment.prototype, ParentNode);

  const camelToKebab = (name) => name.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);

  const HTML_NAMESPACE = "http://www.w3.org/1999/xhtml";

  class Element extends Node {
    get nodeName() {
      return this.tagName;
    }
    get tagName() {
      // DOM §4.9: uppercase for HTML elements only.
      const name = call("name", this[ID]);
      return this.namespaceURI === HTML_NAMESPACE ? name.toUpperCase() : name;
    }
    get namespaceURI() {
      return call("namespace", this[ID]);
    }
    get localName() {
      return call("name", this[ID]);
    }
    getAttribute(name) {
      return call("getAttribute", this[ID], String(name));
    }
    setAttribute(name, value) {
      name = String(name);
      const old = observing() || customs ? this.getAttribute(name) : null;
      call("setAttribute", this[ID], name, String(value));
      attributeChanged(this, name, old);
    }
    removeAttribute(name) {
      name = String(name);
      const old = this.getAttribute(name);
      if (old === null) return;
      call("removeAttribute", this[ID], name);
      attributeChanged(this, name, old);
    }
    hasAttribute(name) {
      return this.getAttribute(name) !== null;
    }
    toggleAttribute(name, force) {
      const on = force ?? !this.hasAttribute(name);
      if (on) this.hasAttribute(name) || this.setAttribute(name, "");
      else this.removeAttribute(name);
      return on;
    }
    getAttributeNames() {
      const names = call("attributeNames", this[ID]);
      return names === "" ? [] : names.split(" ");
    }
    get attributes() {
      return kept(this, "attributes", () => (attributeNodes ??= makeAttributeNodes()).mapOf(this));
    }
    // DOM §4.9.2: attributes as nodes.
    getAttributeNode(name) {
      return (attributeNodes ??= makeAttributeNodes()).named(this, String(name));
    }
    getAttributeNodeNS(namespace, localName) {
      const name = call("attributeNS", this[ID], String(namespace ?? ""), String(localName));
      return name === null ? null : (attributeNodes ??= makeAttributeNodes()).nodeOf(this, name);
    }
    setAttributeNode(attr) {
      return (attributeNodes ??= makeAttributeNodes()).attach(this, attr);
    }
    setAttributeNodeNS(attr) {
      return this.setAttributeNode(attr);
    }
    removeAttributeNode(attr) {
      return (attributeNodes ??= makeAttributeNodes()).detach(this, attr);
    }
    // DOM §4.9: the attributes with a namespace, by namespace and local name.
    getAttributeNS(namespace, localName) {
      const name = call("attributeNS", this[ID], String(namespace ?? ""), String(localName));
      return name === null ? null : call("attributeValue", this[ID], name);
    }
    hasAttributeNS(namespace, localName) {
      return call("attributeNS", this[ID], String(namespace ?? ""), String(localName)) !== null;
    }
    setAttributeNS(namespace, qualifiedName, value) {
      // A mutation record names the attribute by its local name.
      const localName = String(qualifiedName).split(":").pop();
      const old = observing() || customs ? this.getAttributeNS(namespace, localName) : null;
      call("setAttributeNS", this[ID], String(namespace ?? ""), String(qualifiedName), String(value));
      attributeChanged(this, localName, old);
    }
    removeAttributeNS(namespace, localName) {
      const name = call("attributeNS", this[ID], String(namespace ?? ""), String(localName));
      if (name === null) return;
      const old = call("attributeValue", this[ID], name);
      call("removeAttributeExact", this[ID], name);
      attributeChanged(this, String(localName), old);
    }
    get classList() {
      return kept(this, "classList", () => new (interfaceOf("DOMTokenList"))(KEY, this, "class"));
    }
    set classList(value) { this.classList.value = value; }
    get innerHTML() {
      return call("innerHTML", this[ID]);
    }
    set innerHTML(markup) {
      markup = String(markup ?? "");
      const removed = observing() || beforeRemoval || rangeApi || customs ? childrenOf(this) : [];
      if (rangeApi) for (const child of removed) rangeApi.removing(child);
      if (beforeRemoval) for (const child of removed) beforeRemoval(child);
      const left = customs?.leaving(removed);
      call("setInnerHTML", this[ID], markup);
      if (customs) {
        customs.left(left);
        for (const child of childrenOf(this)) customs.upgradeTree(child);
      }
      if (this.isConnected) syncWindowNames();
      if (observing() && (removed.length || this.hasChildNodes())) {
        queueRecord(this, { type: "childList", addedNodes: childrenOf(this), removedNodes: removed });
        for (const node of removed) keepObserving(this, node);
      }
    }
    get outerHTML() {
      return call("outerHTML", this[ID]);
    }
    insertAdjacentHTML(position, markup) {
      const container = document.createElement("div");
      // Custom elements in the markup are upgraded where they end up.
      const held = customs;
      customs = null;
      try {
        container.innerHTML = markup;
      } finally {
        customs = held;
      }
      this.insertAdjacentElement(position, toFragment(childrenOf(container)));
    }
    insertAdjacentElement(position, node) {
      switch (String(position).toLowerCase()) {
        case "beforebegin":
          this.before(node);
          break;
        case "afterbegin":
          this.prepend(node);
          break;
        case "beforeend":
          this.append(node);
          break;
        case "afterend":
          this.after(node);
          break;
        default:
          throw new DOMException("The value provided is not a valid position.", "SyntaxError");
      }
      return node;
    }
    insertAdjacentText(position, text) {
      this.insertAdjacentElement(position, document.createTextNode(String(text)));
    }
    matches(selector) {
      return call("matches", this[ID], selectorText(selector));
    }
    closest(selector) {
      for (let node = this; node instanceof Element; node = node.parentNode) {
        if (node.matches(selector)) return node;
      }
      return null;
    }
    get nextElementSibling() {
      const parent = this.parentNode;
      const siblings = parent ? elementsOf(parent) : [];
      return siblings[siblings.indexOf(this) + 1] ?? null;
    }
    get previousElementSibling() {
      const parent = this.parentNode;
      const siblings = parent ? elementsOf(parent) : [];
      return siblings[siblings.indexOf(this) - 1] ?? null;
    }
    // CSSOM: the style attribute seen as an object, e.g. `element.style.display = "none"`.
    get style() {
      const element = this;
      const read = () => {
        const declarations = new Map();
        for (const part of (element.getAttribute("style") ?? "").split(";")) {
          const colon = part.indexOf(":");
          if (colon > 0) declarations.set(part.slice(0, colon).trim().toLowerCase(), part.slice(colon + 1).trim());
        }
        return declarations;
      };
      const write = (declarations) => {
        const text = [...declarations].map(([name, value]) => `${name}: ${value};`).join(" ");
        text === "" ? element.removeAttribute("style") : element.setAttribute("style", text);
      };
      const api = {
        getPropertyValue: (name) => read().get(String(name).toLowerCase()) ?? "",
        setProperty(name, value, priority) {
          const declarations = read();
          if (value == null || value === "") declarations.delete(String(name).toLowerCase());
          else declarations.set(String(name).toLowerCase(), priority ? `${value} !${priority}` : String(value));
          write(declarations);
        },
        removeProperty(name) {
          const old = api.getPropertyValue(name);
          api.setProperty(name, "");
          return old;
        },
      };
      return new Proxy(api, {
        get(target, key) {
          if (key in target || typeof key === "symbol") return target[key];
          if (key === "cssText") return element.getAttribute("style") ?? "";
          return target.getPropertyValue(camelToKebab(key));
        },
        set(target, key, value) {
          if (key === "cssText") element.setAttribute("style", String(value));
          else target.setProperty(camelToKebab(key), value);
          return true;
        },
      });
    }
    get dataset() {
      const element = this;
      return new Proxy(
        {},
        {
          get: (_, key) => (typeof key === "string" ? (element.getAttribute(`data-${camelToKebab(key)}`) ?? undefined) : undefined),
          set: (_, key, value) => (element.setAttribute(`data-${camelToKebab(key)}`, value), true),
          has: (_, key) => typeof key === "string" && element.hasAttribute(`data-${camelToKebab(key)}`),
          deleteProperty: (_, key) => (element.removeAttribute(`data-${camelToKebab(key)}`), true),
        },
      );
    }
    // CSSOM View §6: the border box from the layout, in the viewport: the
    // host takes off how far the document is scrolled. An inline element has
    // no box of its own in the layout, and reports none.
    getBoundingClientRect() {
      return domRect(boxOf(this) ?? [0, 0, 0, 0]);
    }
    getClientRects() {
      return boxesOf(this).map(domRect);
    }
    get offsetParent() {
      if (!boxOf(this) || ["body", "html"].includes(this.localName) || resolvedStyle(this, "position") === "fixed") return null;
      for (let parent = this.parentElement; parent; parent = parent.parentElement) {
        if (parent.localName === "body" || resolvedStyle(parent, "position") !== "static") return parent;
      }
      return null;
    }
    get offsetLeft() {
      return offsetOf(this, 0, "border-left-width");
    }
    get offsetTop() {
      return offsetOf(this, 1, "border-top-width");
    }
    get offsetWidth() {
      return Math.round(boxOf(this)?.[2] ?? 0);
    }
    get offsetHeight() {
      return Math.round(boxOf(this)?.[3] ?? 0);
    }
    get clientLeft() {
      return Math.round(parseFloat(resolvedStyle(this, "border-left-width")) || 0);
    }
    get clientTop() {
      return Math.round(parseFloat(resolvedStyle(this, "border-top-width")) || 0);
    }
    // The padding box. For the root element, the viewport (CSSOM View §6.3).
    get clientWidth() {
      if (this.localName === "html") return 1280;
      const box = boxOf(this);
      return box ? Math.round(box[2] - parseFloat(resolvedStyle(this, "border-left-width")) - parseFloat(resolvedStyle(this, "border-right-width"))) : 0;
    }
    get clientHeight() {
      if (this.localName === "html") return 1024;
      const box = boxOf(this);
      return box ? Math.round(box[3] - parseFloat(resolvedStyle(this, "border-top-width")) - parseFloat(resolvedStyle(this, "border-bottom-width"))) : 0;
    }
    // CSSOM View §6: only the document scrolls, and the root element stands
    // for it. Boxes do not scroll (#67): they are always at their start.
    get scrollTop() {
      return this === document.documentElement ? scrollPosition()[1] : 0;
    }
    set scrollTop(value) {
      if (this === document.documentElement) call("scrollTo", scrollPosition()[0], scrollNumber(value));
    }
    get scrollLeft() {
      return this === document.documentElement ? scrollPosition()[0] : 0;
    }
    set scrollLeft(value) {
      if (this === document.documentElement) call("scrollTo", scrollNumber(value), scrollPosition()[1]);
    }
    get scrollWidth() {
      return this === document.documentElement ? Math.round(numbers(call("scrollSize"))[0]) : this.clientWidth;
    }
    get scrollHeight() {
      return this === document.documentElement ? Math.round(numbers(call("scrollSize"))[1]) : this.clientHeight;
    }
    scrollTo(...args) {
      if (this === document.documentElement) scrollDocument(args, false);
    }
    scroll(...args) {
      this.scrollTo(...args);
    }
    scrollBy(...args) {
      if (this === document.documentElement) scrollDocument(args, true);
    }
    // CSSOM View §6 scrollIntoView: `true` and nothing are the top of the
    // viewport, `false` is the bottom.
    scrollIntoView(option = true) {
      const options = option !== null && typeof option === "object" ? option : { block: option === false ? "end" : "start" };
      const alignment = (name, value) => {
        value = String(value);
        if (!["start", "center", "end", "nearest"].includes(value)) throw new TypeError(`Failed to execute 'scrollIntoView' on 'Element': '${value}' is not a valid ${name}`);
        return value;
      };
      call("scrollIntoView", this[ID], alignment("block", options.block ?? "start"), alignment("inline", options.inline ?? "nearest"));
    }
    click() {
      this.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, composed: true, view: globalThis }));
    }
    focus() {
      if (user().isFocusable(this) || this.localName === "iframe") user().moveFocus(this);
    }
    blur() {
      if (focused() === this) user().moveFocus(null);
    }
  }
  Object.defineProperties(Element.prototype, ParentNode);

  // ---- What the layout and the cascade say about an element (CSSOM View, CSSOM §9) ----
  // The boxes of an element: one, or one for each line of an inline element.
  const numbers = (text) => text.split(",").map(Number);
  // How far the document is scrolled: [x, y].
  const scrollPosition = () => numbers(call("scroll"));
  // WebIDL "unrestricted double", then CSSOM View "normalize non-finite values".
  const scrollNumber = (value) => {
    const number = Number(value);
    return Number.isFinite(number) ? number : 0;
  };
  // scrollTo / scrollBy of the window and of the root element: two numbers,
  // or a dictionary with `left` and `top` (CSSOM View §4). The move is made
  // at once; `behavior: "smooth"` is not.
  const scrollDocument = (args, relative) => {
    if (args.length === 0) return;
    const [x, y] = scrollPosition();
    let [left, top] = args;
    if (args.length === 1) {
      const options = args[0] ?? {};
      if (typeof options !== "object") throw new TypeError("The provided value is not of type 'ScrollToOptions'.");
      [left, top] = [options.left, options.top];
      // An axis that is not given stays where it is.
      if (left === undefined) left = relative ? 0 : x;
      if (top === undefined) top = relative ? 0 : y;
    }
    [left, top] = [scrollNumber(left), scrollNumber(top)];
    call("scrollTo", relative ? x + left : left, relative ? y + top : top);
  };
  const boxesOf = (element) => {
    const boxes = call("rect", element[ID]);
    return boxes === "" ? [] : boxes.split(";").map((box) => box.split(",").map(Number));
  };
  // CSSOM View §6: the bounding box is the union of the boxes.
  const boxOf = (element) => unionOf(boxesOf(element));
  const unionOf = (boxes) => {
    if (boxes.length === 0) return null;
    const left = Math.min(...boxes.map((box) => box[0]));
    const top = Math.min(...boxes.map((box) => box[1]));
    const right = Math.max(...boxes.map((box) => box[0] + box[2]));
    const bottom = Math.max(...boxes.map((box) => box[1] + box[3]));
    return [left, top, right - left, bottom - top];
  };
  const resolvedStyle = (element, property) => call("computed", element[ID], property);
  const domRect = ([x, y, width, height]) => ({
    x, y, width, height, left: x, top: y, right: x + width, bottom: y + height,
    toJSON() {
      return { x, y, width, height, top: y, right: x + width, bottom: y + height, left: x };
    },
    get [Symbol.toStringTag]() {
      return "DOMRect";
    },
  });
  // CSSOM View §7: from the padding edge of the offset parent.
  const offsetOf = (element, axis, border) => {
    const [box, parent] = [boxOf(element), element.offsetParent];
    if (!box) return 0;
    // Without an offset parent, from the start of the document, or for a
    // fixed box of the viewport.
    const start = () => (resolvedStyle(element, "position") === "fixed" ? 0 : -scrollPosition()[axis]);
    const origin = parent ? (boxOf(parent)?.[axis] ?? 0) + (parseFloat(resolvedStyle(parent, border)) || 0) : start();
    return Math.round(box[axis] - origin);
  };
  // The properties `resolved` in style.rs knows, in the order of CSSOM
  // (alphabetical): what a computed style enumerates.
  const SIDES = ["bottom", "left", "right", "top"];
  const COMPUTED_PROPERTIES = [
    "background-color",
    ...SIDES.flatMap((side) => [`border-${side}-color`, `border-${side}-width`]),
    "bottom", "box-sizing", "color", "display", "float", "font-size", "font-weight", "height", "left",
    "line-height",
    ...SIDES.map((side) => `margin-${side}`),
    "opacity",
    ...SIDES.map((side) => `padding-${side}`),
    "position", "right", "text-align", "text-transform", "top", "visibility", "width", "z-index",
  ].sort();
  const getComputedStyle = (element) => {
    if (!(element instanceof Element)) throw new TypeError("parameter 1 is not of type 'Element'");
    const api = {
      getPropertyValue: (name) => resolvedStyle(element, String(name)),
      // CSSOM §6.6.1: the properties that are computed here, in order.
      length: COMPUTED_PROPERTIES.length,
      item: (index) => COMPUTED_PROPERTIES[index] ?? "",
      [Symbol.iterator]: () => COMPUTED_PROPERTIES[Symbol.iterator](),
      cssText: "",
      get [Symbol.toStringTag]() {
        return "CSSStyleDeclaration";
      },
    };
    return new Proxy(api, {
      get(target, key) {
        if (typeof key === "symbol" || key in target) return target[key];
        // An index is the name of a property.
        if (/^\d+$/.test(key)) return COMPUTED_PROPERTIES[Number(key)];
        return resolvedStyle(element, camelToKebab(key));
      },
    });
  };

  // Reflecting content attributes in IDL attributes (HTML §2.6.1).
  const reflect = (type, properties) => {
    for (const [property, kind, attribute = property.toLowerCase()] of properties) {
      Object.defineProperty(type.prototype, property, {
        configurable: true,
        get() {
          const value = this.getAttribute(attribute);
          if (kind === "boolean") return value !== null;
          if (kind === "number") return value === null || Number.isNaN(Number(value)) ? 0 : Number(value);
          if (kind === "url") return value === null ? "" : new URL(value, location().href).href;
          return value ?? "";
        },
        set(value) {
          if (kind === "boolean") value ? this.setAttribute(attribute, "") : this.removeAttribute(attribute);
          else this.setAttribute(attribute, String(value));
        },
      });
    }
  };
  reflect(Element, [["id"], ["className", "string", "class"], ["slot"], ["role"]]);

  class HTMLElement extends Element {
    constructor(key, id) {
      // HTML §3.2.3 HTML element constructors: `new` on the class of a
      // custom element, or `super()` in its constructor.
      if (key !== KEY) return customElementsApi().construct(new.target);
      super(key, id);
    }
    get innerText() {
      return call("innerText", this[ID]) ?? this.textContent;
    }
    set innerText(value) {
      this.textContent = value;
    }
  }
  reflect(HTMLElement, [["title"], ["lang"], ["dir"], ["hidden", "boolean"], ["tabIndex", "number"], ["accessKey"]]);
  // HTML §6.8.1 contenteditable: the state of the attribute, and whether
  // the element can be edited, which its ancestors decide when it says nothing.
  const editableState = (element) => {
    const value = element.getAttribute("contenteditable")?.toLowerCase();
    if (value === "" || value === "true") return "true";
    return value === "false" || value === "plaintext-only" ? value : "inherit";
  };
  Object.defineProperties(HTMLElement.prototype, {
    contentEditable: {
      configurable: true,
      enumerable: true,
      get() {
        return editableState(this);
      },
      set(value) {
        value = String(value).toLowerCase();
        if (value === "inherit") this.removeAttribute("contenteditable");
        else if (["true", "false", "plaintext-only"].includes(value)) this.setAttribute("contenteditable", value);
        else throw new DOMException(`Failed to set the 'contentEditable' property on 'HTMLElement': The value provided ('${value}') is not one of 'true', 'false', 'plaintext-only', or 'inherit'.`, "SyntaxError");
      },
    },
    isContentEditable: {
      configurable: true,
      enumerable: true,
      get() {
        for (let element = this; element instanceof Element; element = element.parentNode) {
          const state = element instanceof HTMLElement ? editableState(element) : "inherit";
          if (state !== "inherit") return state !== "false";
        }
        return false;
      },
    },
  });

  // ---- Interfaces made on first use ----
  //
  // An interface costs every realm that has it some memory, and a document
  // uses few of them. These are made when a script first names one or when
  // the first node of that kind gets its wrapper. The functions in here do not
  // exist until then.

  // The interface of the HTML elements with this local name, if they have
  // one of their own.
  const elementInterface = (tag) => {
    switch (tag) {
      case "a":
        return "HTMLAnchorElement";
      case "area":
        return "HTMLAreaElement";
      case "img":
        return "HTMLImageElement";
      case "iframe":
        return "HTMLIFrameElement";
      case "canvas":
        return "HTMLCanvasElement";
      case "link":
        return "HTMLLinkElement";
      case "script":
        return "HTMLScriptElement";
      case "style":
        return "HTMLStyleElement";
      case "form":
        return "HTMLFormElement";
      case "label":
        return "HTMLLabelElement";
      case "input":
        return "HTMLInputElement";
      case "button":
        return "HTMLButtonElement";
      case "select":
        return "HTMLSelectElement";
      case "fieldset":
        return "HTMLFieldSetElement";
      case "option":
        return "HTMLOptionElement";
      case "textarea":
        return "HTMLTextAreaElement";
      case "div":
        return "HTMLDivElement";
      case "span":
        return "HTMLSpanElement";
      case "p":
        return "HTMLParagraphElement";
      case "h1":
      case "h2":
      case "h3":
      case "h4":
      case "h5":
      case "h6":
        return "HTMLHeadingElement";
      case "ul":
        return "HTMLUListElement";
      case "ol":
        return "HTMLOListElement";
      case "li":
        return "HTMLLIElement";
      case "body":
        return "HTMLBodyElement";
      case "head":
        return "HTMLHeadElement";
      case "html":
        return "HTMLHtmlElement";
      case "title":
        return "HTMLTitleElement";
      case "meta":
        return "HTMLMetaElement";
      case "template":
        return "HTMLTemplateElement";
      case "table":
        return "HTMLTableElement";
      case "thead":
      case "tbody":
      case "tfoot":
        return "HTMLTableSectionElement";
      case "tr":
        return "HTMLTableRowElement";
      case "td":
      case "th":
        return "HTMLTableCellElement";
      default:
        // HTML §4.13.3, §3.2.2: a name that HTML does not know and that
        // could not be a custom element's is an unknown element.
        return PLAIN_ELEMENTS.has(tag) || tag.includes("-") ? null : "HTMLUnknownElement";
    }
  };
  // The elements of HTML whose interface is HTMLElement itself, and those
  // with an interface of their own that is not made here: they are plain
  // HTMLElement objects too.
  const PLAIN_ELEMENTS = new Set(
    ("abbr acronym address area article aside audio b base basefont bdi bdo big blockquote body br caption center cite code col colgroup data datalist dd del " +
      "details dfn dialog dir div dl dt em embed fieldset figcaption figure font footer frame frameset h1 h2 h3 h4 h5 h6 head header hgroup hr html i ins kbd " +
      "legend li listing main map mark marquee menu meter nav nobr noembed noframes noscript object ol optgroup output p param picture plaintext pre progress " +
      "q rb rp rt rtc ruby s samp search section selectedcontent slot small source span strike strong sub summary sup template time track tt u ul var video " +
      "wbr xmp").split(" "),
  );


  const sandboxTokens = new Set("allow-downloads allow-forms allow-modals allow-orientation-lock allow-pointer-lock allow-popups allow-popups-to-escape-sandbox allow-presentation allow-same-origin allow-scripts allow-storage-access-by-user-activation allow-top-navigation allow-top-navigation-by-user-activation".split(" "));
  const htmlElement = (name, properties = []) => {
    const type = { [name]: class extends HTMLElement {} }[name];
    reflect(type, properties);
    if (properties.some(([property]) => property === "rel")) {
      Object.defineProperty(type.prototype, "relList", {
        configurable: true, enumerable: true,
        get() { return kept(this, "relList", () => new (interfaceOf("DOMTokenList"))(KEY, this, "rel")); },
        set(value) { this.relList.value = value; },
      });
    }
    return type;
  };

  // Form controls (HTML §4.10).
  // HTML §4.10.21: invalid is cancelable, but canceling the event only
  // suppresses reporting. It does not make the control valid.
  const validate = (target, report) => {
    const controls = target.localName === "form" ? [...target.elements] : [target];
    engine.syncPatterns();
    let valid = true;
    let first = null;
    for (const control of controls) {
      if (!["button", "input", "textarea", "select"].includes(control.localName)) continue;
      const flags = call("validity", control[ID]).split(" ");
      if (!flags.includes("willValidate") || flags.includes("valid")) continue;
      valid = false;
      if (control.dispatchEvent(new Event("invalid", { cancelable: true }))) first ??= control;
    }
    if (report && first?.isConnected) first.focus();
    return valid;
  };
  const validationMethods = (type) => {
    Object.defineProperties(type.prototype, {
      checkValidity: { configurable: true, writable: true, value() { return validate(this, false); } },
      reportValidity: { configurable: true, writable: true, value() { return validate(this, true); } },
    });
    return type;
  };
  const flagsOf = control => {
    if (control.hasAttribute("pattern")) engine.syncPatterns();
    return call("validity", control[ID]).split(" ");
  };
  const makeControl = (name) => {
    const control = [["name"], ["disabled", "boolean"], ["required", "boolean"]];
    // HTML §4.10.5.4: once written, a control's value and checkedness live apart
    // from the attributes, which keep the defaults.
    const stateful = (type, property, read, write, convert) => {
      Object.defineProperty(type.prototype, property, {
        configurable: true,
        get() {
          return call(read, this[ID]);
        },
        set(value) {
          call(write, this[ID], convert(value));
          if (write === "setValue" && this.hasAttribute("pattern")) engine.syncPatterns();
        },
      });
    };
    // HTML §4.10.20 APIs for the text control selections
    const selectable = (type) => {
      Object.defineProperties(type.prototype, {
        selectionStart: { configurable: true, get() { return user().selectionOf(this).start; }, set(start) { user().select(this, Number(start), Math.max(Number(start), user().selectionOf(this).end)); } },
        selectionEnd: { configurable: true, get() { return user().selectionOf(this).end; }, set(end) { user().select(this, Math.min(user().selectionOf(this).start, Number(end)), Number(end)); } },
        setSelectionRange: { configurable: true, writable: true, value(start, end) { user().select(this, Number(start), Number(end)); } },
        select: { configurable: true, writable: true, value() { user().select(this, 0, call("value", this[ID]).length); } },
      });
    };
    // HTML §4.10.18.3: the form a control belongs to: the one its `form`
    // attribute names, else the nearest one around it.
    const formOwner = {
      configurable: true,
      get() {
        const named = this.getAttribute("form");
        if (named !== null) {
          const form = this.isConnected ? document.getElementById(named) : null;
          return form?.localName === "form" ? form : null;
        }
        return this.parentNode?.closest?.("form") ?? null;
      },
    };
    const owned = (type) => {
      Object.defineProperties(type.prototype, {
        form: formOwner,
        willValidate: { configurable: true, get() { return flagsOf(this).includes("willValidate"); } },
        validity: { configurable: true, get() {
          return kept(this, "validity", () => new (interfaceOf("ValidityState"))(KEY, this));
        } },
        setCustomValidity: { configurable: true, writable: true, value(message) { call("customValidity", this[ID], String(message)); } },
        validationMessage: { configurable: true, get() {
          if (!this.willValidate || this.validity.valid) return "";
          const custom = call("customValidity", this[ID]);
          if (custom) return custom;
          if (this.validity.valueMissing) {
            if (this.localName === "select") return "Please select an item in the list.";
            if (this.type === "checkbox") return "Please check this box if you want to proceed.";
            if (this.type === "radio") return "Please select one of these options.";
            return "Please fill out this field.";
          }
          if (this.validity.patternMismatch) return "Please match the requested format.";
          if (this.validity.rangeUnderflow) return `Value must be greater than or equal to ${this.min}.`;
          if (this.validity.rangeOverflow) return `Value must be less than or equal to ${this.max}.`;
          return "Please enter a valid value.";
        } },
      });
      return validationMethods(type);
    };
    switch (name) {
      case "HTMLInputElement": {
        const type = htmlElement(name, [...control, ["value"], ["type"], ["formNoValidate", "boolean"], ["multiple", "boolean"], ["pattern"], ["defaultValue", "string", "value"], ["defaultChecked", "boolean", "checked"], ["placeholder"], ["readOnly", "boolean"], ["min"], ["max"], ["step"]]);
        stateful(type, "value", "value", "setValue", (value) => String(value ?? ""));
        stateful(type, "checked", "checked", "setChecked", Boolean);
        selectable(type);
        return owned(type);
      }
      case "HTMLTextAreaElement": {
        const type = htmlElement(name, [...control, ["placeholder"], ["readOnly", "boolean"]]);
        stateful(type, "value", "value", "setValue", (value) => String(value ?? ""));
        Object.defineProperty(type.prototype, "defaultValue", { configurable: true, get() { return this.textContent; }, set(value) { this.textContent = value; } });
        Object.defineProperty(type.prototype, "type", { configurable: true, get: () => "textarea" });
        selectable(type);
        return owned(type);
      }
      case "HTMLButtonElement":
        return owned(htmlElement(name, [...control, ["value"], ["type"], ["formNoValidate", "boolean"]]));
      case "HTMLFieldSetElement":
        return owned(htmlElement(name, [["name"], ["disabled", "boolean"]]));
      case "HTMLSelectElement": {
        // HTML §4.10.7
        const type = htmlElement(name, [...control, ["multiple", "boolean"], ["size", "number"]]);
        const optionsOf = (select) => queryAll(select, "option");
        const chosen = (select) => ids(call("selectedOptions", select[ID])).map(wrap);
        const choose = (select, picked) => {
          for (const option of optionsOf(select)) call("setSelected", option[ID], option === picked);
        };
        const setLength = (select, length) => {
          const options = optionsOf(select);
          for (const option of options.slice(length)) option.remove();
          for (let i = options.length; i < length; i++) select.appendChild(document.createElement("option"));
        };
        const removeSelf = Node.prototype.remove;
        Object.defineProperties(type.prototype, {
          type: { configurable: true, get() { return this.multiple ? "select-multiple" : "select-one"; } },
          options: {
            configurable: true,
            get() {
              return kept(this, "options", () => liveElements(() => optionsOf(this), (length) => setLength(this, length)));
            },
          },
          selectedOptions: { configurable: true, get() { return kept(this, "selectedOptions", () => liveElements(() => chosen(this))); } },
          length: { configurable: true, get() { return optionsOf(this).length; }, set(length) { setLength(this, Number(length)); } },
          value: {
            configurable: true,
            get() { return chosen(this)[0]?.value ?? ""; },
            set(value) { choose(this, optionsOf(this).find((option) => option.value === String(value)) ?? null); },
          },
          selectedIndex: {
            configurable: true,
            get() { return optionsOf(this).indexOf(chosen(this)[0]); },
            set(index) { choose(this, optionsOf(this)[Number(index)] ?? null); },
          },
          item: { configurable: true, writable: true, value(index) { return optionsOf(this)[index] ?? null; } },
          namedItem: { configurable: true, writable: true, value(name) { return this.options.namedItem(name); } },
          add: { configurable: true, writable: true, value(option, before = null) { (typeof before === "number" ? this : before?.parentNode ?? this).insertBefore(option, typeof before === "number" ? (optionsOf(this)[before] ?? null) : before); } },
          // With an index, this removes an option; without, the select itself.
          remove: { configurable: true, writable: true, value(...index) { index.length ? optionsOf(this)[Number(index[0])]?.remove() : removeSelf.call(this); } },
        });
        return owned(type);
      }
      default: {
        // HTML §4.10.10 the option element
        const type = htmlElement(name, [["defaultSelected", "boolean", "selected"], ["disabled", "boolean"]]);
        const selectOf = (option) => option.closest("select");
        const textOf = (option) => option.textContent.replace(/\s+/g, " ").trim();
        Object.defineProperties(type.prototype, {
          text: { configurable: true, get() { return textOf(this); }, set(text) { this.textContent = text; } },
          value: { configurable: true, get() { return this.getAttribute("value") ?? textOf(this); }, set(value) { this.setAttribute("value", String(value)); } },
          label: { configurable: true, get() { return this.getAttribute("label") ?? textOf(this); }, set(label) { this.setAttribute("label", String(label)); } },
          index: { configurable: true, get() { const select = selectOf(this); return select ? queryAll(select, "option").indexOf(this) : 0; } },
          form: { configurable: true, get() { return selectOf(this)?.form ?? null; } },
          selected: {
            configurable: true,
            get() {
              const select = selectOf(this);
              return select ? ids(call("selectedOptions", select[ID])).includes(this[ID]) : call("checked", this[ID]) || this.hasAttribute("selected");
            },
            set(selected) {
              const select = selectOf(this);
              const single = select && !select.multiple;
              // Every option of a drop-down is told: only one of them is selected.
              if (single && selected) for (const other of queryAll(select, "option")) call("setSelected", other[ID], other === this);
              else call("setSelected", this[ID], Boolean(selected));
            },
          },
        });
        return type;
      }
    }
  };

  // Tables (HTML §4.9): the row and cell helpers.
  const makeTablePart = (name) => {
    const insertAt = (parent, items, index, child) => {
      if (index < -1 || index > items.length) throw new DOMException("The index is out of range.", "IndexSizeError");
      return parent.insertBefore(child, index === -1 ? null : (items[index] ?? null));
    };
    const type = htmlElement(name, name === "HTMLTableCellElement" ? [["colSpan", "number"], ["rowSpan", "number"], ["scope"], ["headers"]] : []);
    if (name === "HTMLTableElement") {
      Object.defineProperties(type.prototype, {
        tHead: { get() { return elementsOf(this).find((e) => e.localName === "thead") ?? null; } },
        tFoot: { get() { return elementsOf(this).find((e) => e.localName === "tfoot") ?? null; } },
        caption: { get() { return elementsOf(this).find((e) => e.localName === "caption") ?? null; } },
        tBodies: { get() { return liveElements(() => elementsOf(this).filter((e) => e.localName === "tbody")); } },
        rows: {
          get() {
            return liveElements(() => {
              const sections = elementsOf(this).filter((e) => ["thead", "tbody", "tfoot"].includes(e.localName));
              const direct = elementsOf(this).filter((e) => e.localName === "tr");
              return [...sections.flatMap((section) => elementsOf(section).filter((e) => e.localName === "tr")), ...direct];
            });
          },
        },
        insertRow: {
          value(index = -1) {
            const rows = [...this.rows];
            if (rows.length === 0) {
              const body = [...this.tBodies].at(-1) ?? this.appendChild(document.createElement("tbody"));
              return body.appendChild(document.createElement("tr"));
            }
            const parent = (index === -1 || index === rows.length ? rows.at(-1) : rows[index])?.parentNode ?? this;
            return insertAt(parent, index === rows.length ? [] : rows, index === rows.length ? -1 : index, document.createElement("tr"));
          },
        },
      });
    } else if (name === "HTMLTableSectionElement") {
      Object.defineProperties(type.prototype, {
        rows: { get() { return liveElements(() => elementsOf(this).filter((e) => e.localName === "tr")); } },
        insertRow: { value(index = -1) { return insertAt(this, [...this.rows], index, document.createElement("tr")); } },
        deleteRow: { value(index) { [...this.rows].at(index)?.remove(); } },
      });
    } else if (name === "HTMLTableRowElement") {
      Object.defineProperties(type.prototype, {
        cells: { get() { return liveElements(() => elementsOf(this).filter((e) => e.localName === "td" || e.localName === "th")); } },
        insertCell: { value(index = -1) { return insertAt(this, [...this.cells], index, document.createElement("td")); } },
        rowIndex: { get() { return [...(this.closest("table")?.rows ?? [])].indexOf(this); } },
      });
    }
    return type;
  };

  // DOM §7.1. Read the reflected attribute on every access, including changes
  // made through setAttribute. The ordered set discards duplicate tokens.
  const makeTokenList = () => {
    const element = Symbol("element");
    const attribute = Symbol("attribute");
    const space = /[\t\n\f\r ]/;
    const check = (tokens) => {
      for (const token of tokens) {
        if (!token) throw new DOMException("Empty token", "SyntaxError");
        if (space.test(token)) throw new DOMException("Whitespace in token", "InvalidCharacterError");
      }
    };
    const write = (list, tokens) => {
      if (tokens.length || list[element].hasAttribute(list[attribute])) list.value = tokens.join(" ");
    };
    const handler = {
      ...collectionHandler,
      set(target, key, value) {
        if (key === "value") target.value = value;
        return true;
      },
    };
    // Link types recognized by Chromium, independent of the current rel.
    const linkTypes = new Set([
      "alternate", "canonical", "dns-prefetch", "icon", "manifest", "modulepreload", "next",
      "preconnect", "prefetch", "preload", "prerender", "stylesheet", "apple-touch-icon",
      "apple-touch-icon-precomposed", "compression-dictionary",
    ]);
    return class DOMTokenList {
      constructor(key, node, name) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        this[element] = node;
        this[attribute] = name;
        return new Proxy(this, handler);
      }
      get value() { return this[element].getAttribute(this[attribute]) ?? ""; }
      set value(value) { this[element].setAttribute(this[attribute], value); }
      [NODES]() { return [...new Set(this.value.split(space).filter(Boolean))]; }
      get length() { return this[NODES]().length; }
      item(index) { return this[NODES]()[index >>> 0] ?? null; }
      contains(token) { return this[NODES]().includes(String(token)); }
      supports(token) {
        const name = String(token).toLowerCase();
        // HTML §7.5.1 the sandboxing flags, as Chromium knows them.
        if (this[attribute] === "sandbox") return sandboxTokens.has(name);
        if (this[attribute] !== "rel") throw new TypeError("No supported tokens");
        return this[element].localName === "link" ? linkTypes.has(name) : ["noopener", "noreferrer", "opener"].includes(name);
      }
      add(...tokens) {
        const added = tokens.map(String);
        check(added);
        write(this, [...new Set([...this, ...added])]);
      }
      remove(...tokens) {
        const removed = tokens.map(String);
        check(removed);
        write(this, this[NODES]().filter((t) => !removed.includes(t)));
      }
      toggle(token, force) {
        token = String(token);
        check([token]);
        const present = this.contains(token);
        const on = force === undefined ? !present : Boolean(force);
        if (on !== present) on ? this.add(token) : this.remove(token);
        return on;
      }
      replace(old, token) {
        old = String(old);
        token = String(token);
        check([old, token]);
        const tokens = this[NODES]();
        if (!tokens.includes(old)) return false;
        write(this, [...new Set(tokens.map((t) => t === old ? token : t))]);
        return true;
      }
      forEach(callback, thisArg) {
        this[NODES]().forEach((token, index) => callback.call(thisArg, token, index, this));
      }
      keys() { return this[NODES]().keys(); }
      values() { return this[NODES]().values(); }
      entries() { return this[NODES]().entries(); }
      [Symbol.iterator]() { return this.values(); }
      get [Symbol.toStringTag]() { return "DOMTokenList"; }
      toString() { return this.value; }
    };
  };

  // CSSOM: style sheets as objects. The engine styles the document from the
  // text of its sheets, so a sheet a script has changed is handed back to it
  // as text (`setSheetRules`), which then takes the place of what the
  // element says. Rules are parsed here only as far as scripts look at them:
  // selectors and declarations are kept as they were written, not in the
  // canonical form browsers serialize them to.
  let cssom;
  const makeCssom = () => {
    const STATE = Symbol("state");
    const SHEET = Symbol("sheet");
    const clean = (text) => text.replace(/\/\*[\s\S]*?\*\//g, " ").replace(/\s+/g, " ").trim();
    // Where the string or comment that starts at `at` ends, or `at` itself.
    const skip = (text, at) => {
      const c = text[at];
      if (c === "/" && text[at + 1] === "*") {
        const end = text.indexOf("*/", at + 2);
        return end < 0 ? text.length : end + 2;
      }
      if (c !== '"' && c !== "'") return at;
      let i = at + 1;
      while (i < text.length && text[i] !== c) i += text[i] === "\\" ? 2 : 1;
      return i + 1;
    };
    // The rules at the top level of `text`: [prelude, body], the body null
    // for a statement such as `@import`.
    const split = (text) => {
      const rules = [];
      let start = 0;
      let depth = 0;
      let open = -1;
      for (let i = 0; i < text.length; i++) {
        const after = skip(text, i);
        if (after !== i) {
          i = after - 1;
          continue;
        }
        const c = text[i];
        if (c === "{") {
          if (depth++ === 0) open = i;
        } else if (c === "}") {
          if (depth > 0 && --depth === 0) rules.push([clean(text.slice(start, open)), text.slice(open + 1, i)]);
          if (depth === 0) start = i + 1;
        } else if (c === ";" && depth === 0) {
          const statement = clean(text.slice(start, i));
          if (statement.startsWith("@")) rules.push([statement, null]);
          start = i + 1;
        }
      }
      // CSS Syntax §5.4.8: the end of the input closes what is open.
      if (depth > 0) rules.push([clean(text.slice(start, open)), text.slice(open + 1)]);
      return rules;
    };
    // The declarations of a block, by property name.
    const declarationsOf = (body) => {
      const declarations = new Map();
      let start = 0;
      let depth = 0;
      const add = (part) => {
        const colon = part.indexOf(":");
        if (colon > 0) declarations.set(clean(part.slice(0, colon)).toLowerCase(), clean(part.slice(colon + 1)));
      };
      for (let i = 0; i < body.length; i++) {
        const after = skip(body, i);
        if (after !== i) {
          i = after - 1;
          continue;
        }
        if ("([{".includes(body[i])) depth++;
        else if (")]}".includes(body[i])) depth--;
        else if (body[i] === ";" && depth === 0) {
          add(body.slice(start, i));
          start = i + 1;
        }
      }
      add(body.slice(start));
      return declarations;
    };
    const serialize = (declarations) => [...declarations].map(([name, value]) => `${name}: ${value};`).join(" ");
    // CSSOM §6.6.1 CSSStyleDeclaration over the declarations `read` gives; `write` keeps a changed set.
    const block = (read, write) => {
      const important = /\s*!\s*important$/i;
      const api = {
        getPropertyValue: (name) => (read().get(String(name).toLowerCase()) ?? "").replace(important, ""),
        getPropertyPriority: (name) => (important.test(read().get(String(name).toLowerCase()) ?? "") ? "important" : ""),
        setProperty(name, value, priority) {
          const declarations = read();
          if (value == null || value === "") declarations.delete(String(name).toLowerCase());
          else declarations.set(String(name).toLowerCase(), priority ? `${value} !${priority}` : String(value));
          write(declarations);
        },
        removeProperty(name) {
          const old = api.getPropertyValue(name);
          api.setProperty(name, "");
          return old;
        },
        item: (index) => [...read().keys()][index] ?? "",
      };
      return new Proxy(api, {
        get(target, key) {
          if (key === Symbol.toStringTag) return "CSSStyleDeclaration";
          if (typeof key === "symbol" || key in target) return target[key];
          if (key === "cssText") return serialize(read());
          if (key === "length") return read().size;
          if (/^\d+$/.test(key)) return [...read().keys()][key];
          return target.getPropertyValue(camelToKebab(key));
        },
        set(target, key, value) {
          if (key === "cssText") write(declarationsOf(String(value)));
          else target.setProperty(camelToKebab(key), value);
          return true;
        },
      });
    };

    class CSSRule {
      constructor(key, state) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        // parent: the sheet or the rule this one is in.
        this[STATE] = state;
      }
      get parentStyleSheet() {
        let { parent } = this[STATE];
        while (parent instanceof CSSRule) ({ parent } = parent[STATE]);
        return parent;
      }
      get parentRule() {
        const { parent } = this[STATE];
        return parent instanceof CSSRule ? parent : null;
      }
      // A rule that is kept as it was written (`@font-face`, `@keyframes`, ...).
      get type() {
        return { "@import": 3, "@font-face": 5, "@page": 6, "@keyframes": 7, "@namespace": 10 }[this[STATE].prelude.split(" ")[0]] ?? 0;
      }
      get cssText() {
        const { prelude, body } = this[STATE];
        return body === null ? `${prelude};` : `${prelude} { ${clean(body)} }`;
      }
      set cssText(_) {}
      get [Symbol.toStringTag]() {
        return this.constructor.name;
      }
    }
    Object.assign(CSSRule, { STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, NAMESPACE_RULE: 10, SUPPORTS_RULE: 12 });
    class CSSStyleRule extends CSSRule {
      get type() {
        return 1;
      }
      get selectorText() {
        return this[STATE].prelude;
      }
      set selectorText(value) {
        this[STATE].prelude = clean(String(value));
        sync(this.parentStyleSheet);
      }
      get style() {
        const state = this[STATE];
        return (state.style ??= block(
          () => (state.declarations ??= declarationsOf(state.body)),
          (declarations) => {
            state.declarations = declarations;
            sync(this.parentStyleSheet);
          },
        ));
      }
      set style(value) {
        this.style.cssText = value;
      }
      get cssText() {
        const { prelude, body, declarations } = this[STATE];
        const inside = serialize(declarations ?? declarationsOf(body));
        return `${prelude} { ${inside === "" ? "" : `${inside} `}}`;
      }
    }
    // CSSOM §6.4.2 insert a CSS rule, §6.4.3 remove a CSS rule.
    const insert = (parent, rules, text, index, interfaceName) => {
      const parts = split(String(text));
      const rule = parts.length === 1 ? make(parent, parts[0]) : null;
      if (!rule) throw new DOMException(`Failed to execute 'insertRule' on '${interfaceName}': Failed to parse the rule '${text}'.`, "SyntaxError");
      index >>>= 0;
      if (index > rules.length) throw new DOMException(`Failed to execute 'insertRule' on '${interfaceName}': The index provided (${index}) is larger than the maximum index (${rules.length}).`, "IndexSizeError");
      rules.splice(index, 0, rule);
      return index;
    };
    const remove = (rules, index, interfaceName) => {
      index >>>= 0;
      if (index >= rules.length) throw new DOMException(`Failed to execute 'deleteRule' on '${interfaceName}': The index provided (${index}) is larger than the maximum index (${rules.length - 1}).`, "IndexSizeError");
      rules.splice(index, 1)[0][STATE].parent = null;
    };
    class CSSRuleList {
      constructor(key, rules) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        this[STATE] = rules;
      }
      get length() {
        return this[STATE]().length;
      }
      item(index) {
        return this[STATE]()[index >>> 0] ?? null;
      }
      *[Symbol.iterator]() {
        yield* this[STATE]();
      }
      get [Symbol.toStringTag]() {
        return "CSSRuleList";
      }
    }
    // A list that answers to `list[0]`: `items` gives what is in it now.
    const indexed = (list, items) =>
      new Proxy(list, {
        get(target, key) {
          if (typeof key === "string" && /^\d+$/.test(key)) return items()[key];
          const value = Reflect.get(target, key, target);
          return typeof value === "function" ? value.bind(target) : value;
        },
        has: (target, key) => key in target || (typeof key === "string" && /^\d+$/.test(key) && Number(key) < items().length),
      });
    const ruleList = (rules) => indexed(new CSSRuleList(KEY, rules), rules);
    class CSSGroupingRule extends CSSRule {
      get type() {
        return 0;
      }
      get cssRules() {
        const state = this[STATE];
        return (state.list ??= ruleList(() => state.rules));
      }
      insertRule(text, index = 0) {
        index = insert(this, this[STATE].rules, text, index, this.constructor.name);
        sync(this.parentStyleSheet);
        return index;
      }
      deleteRule(index) {
        remove(this[STATE].rules, index, this.constructor.name);
        sync(this.parentStyleSheet);
      }
      get cssText() {
        const { prelude, rules } = this[STATE];
        return `${prelude} {\n${rules.map((rule) => `  ${rule.cssText}\n`).join("")}}`;
      }
    }
    class CSSConditionRule extends CSSGroupingRule {
      get conditionText() {
        return this[STATE].prelude.replace(/^@[\w-]+\s*/, "");
      }
    }
    const mediaList = (text) => ({
      mediaText: text,
      length: text === "" ? 0 : text.split(",").length,
      item: (index) => text.split(",")[index]?.trim() ?? null,
      get [Symbol.toStringTag]() {
        return "MediaList";
      },
    });
    class CSSMediaRule extends CSSConditionRule {
      get type() {
        return 4;
      }
      get media() {
        return mediaList(this.conditionText);
      }
    }
    class CSSSupportsRule extends CSSConditionRule {
      get type() {
        return 12;
      }
    }
    // The rule [prelude, body] says, in `parent`: null if it is none.
    const make = (parent, [prelude, body]) => {
      if (prelude === "") return null;
      if (!prelude.startsWith("@")) return body === null ? null : new CSSStyleRule(KEY, { parent, prelude, body });
      const name = /^@([\w-]+)/.exec(prelude)?.[1].toLowerCase();
      const Grouping = { media: CSSMediaRule, supports: CSSSupportsRule, layer: CSSGroupingRule, container: CSSConditionRule, scope: CSSGroupingRule, "starting-style": CSSGroupingRule }[name];
      if (!Grouping || body === null) return new CSSRule(KEY, { parent, prelude, body });
      const rule = new Grouping(KEY, { parent, prelude, body });
      rule[STATE].rules = split(body).map((part) => make(rule, part)).filter(Boolean);
      return rule;
    };

    class StyleSheet {
      constructor(key) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
      }
    }
    class CSSStyleSheet extends StyleSheet {
      constructor(options, made) {
        super(KEY);
        // owner: the element of the sheet. text: what the rules are parsed from.
        this[STATE] = options === KEY ? { ...made, disabled: false, rules: null } : { owner: null, text: "", href: null, constructed: true, media: String(options?.media ?? ""), disabled: Boolean(options?.disabled), rules: null };
      }
      get ownerNode() {
        return this[STATE].owner;
      }
      get ownerRule() {
        return null;
      }
      get parentStyleSheet() {
        return null;
      }
      get href() {
        return this[STATE].href;
      }
      get type() {
        return "text/css";
      }
      get title() {
        return this[STATE].owner?.getAttribute("title") || null;
      }
      get media() {
        return mediaList(this[STATE].owner?.getAttribute("media") ?? this[STATE].media ?? "");
      }
      get disabled() {
        return this[STATE].disabled;
      }
      set disabled(value) {
        this[STATE].disabled = Boolean(value);
        sync(this);
      }
      get cssRules() {
        if (opaque(this)) throw new DOMException("Failed to read the 'cssRules' property from 'CSSStyleSheet': Cannot access rules", "SecurityError");
        return (this[STATE].list ??= ruleList(() => rulesOf(this)));
      }
      get rules() {
        return this.cssRules;
      }
      insertRule(text, index = 0) {
        if (opaque(this)) throw new DOMException("Failed to execute 'insertRule' on 'CSSStyleSheet': Cannot access StyleSheet to insertRule", "SecurityError");
        index = insert(this, rulesOf(this), text, index, "CSSStyleSheet");
        sync(this);
        return index;
      }
      deleteRule(index) {
        if (opaque(this)) throw new DOMException("Failed to execute 'deleteRule' on 'CSSStyleSheet': Cannot access StyleSheet to deleteRule", "SecurityError");
        remove(rulesOf(this), index, "CSSStyleSheet");
        sync(this);
      }
      addRule(selector, style, index) {
        this.insertRule(`${selector} { ${style ?? ""} }`, index ?? rulesOf(this).length);
        return -1;
      }
      removeRule(index = 0) {
        this.deleteRule(index);
      }
      replaceSync(text) {
        if (!this[STATE].constructed) throw new DOMException("Failed to execute 'replaceSync' on 'CSSStyleSheet': Can't call replaceSync on non-constructed CSSStyleSheets.", "NotAllowedError");
        this[STATE].rules = split(String(text)).map((part) => make(this, part)).filter(Boolean);
        sync(this);
      }
      replace(text) {
        try {
          this.replaceSync(text);
          return Promise.resolve(this);
        } catch (error) {
          return Promise.reject(error);
        }
      }
      get [Symbol.toStringTag]() {
        return "CSSStyleSheet";
      }
    }
    // CSSOM §6.1 "origin-clean flag": scripts cannot see the rules of a sheet
    // of another origin.
    const opaque = (sheet) => {
      const { href } = sheet[STATE];
      return href !== null && new URL(href).origin !== new URL(document.URL).origin;
    };
    const rulesOf = (sheet) => (sheet[STATE].rules ??= split(sheet[STATE].text).map((part) => make(sheet, part)).filter(Boolean));
    const textOf = (sheet) => (sheet[STATE].disabled ? "" : rulesOf(sheet).map((rule) => rule.cssText).join("\n"));
    // The sheets the document has adopted (CSSOM §6.2 adoptedStyleSheets).
    const adoptedSheets = [];
    // Tells the engine what the rules of a sheet are now.
    const sync = (sheet) => {
      if (!sheet) return;
      const { owner } = sheet[STATE];
      if (owner) call("setSheetRules", owner[ID], textOf(sheet));
      else if (adoptedSheets.includes(sheet)) call("adoptSheets", adoptedSheets.map(textOf).join("\n"));
    };
    const adopt = (sheets) => {
      for (const sheet of sheets) {
        if (!(sheet instanceof CSSStyleSheet)) throw new TypeError("Failed to set the 'adoptedStyleSheets' property on 'Document': Failed to convert value to 'CSSStyleSheet'.");
        if (!sheet[STATE].constructed) throw new DOMException("Failed to set the 'adoptedStyleSheets' property on 'Document': Can't adopt non-constructed stylesheets.", "NotAllowedError");
      }
      adoptedSheets.splice(0, adoptedSheets.length, ...sheets);
      call("adoptSheets", adoptedSheets.map(textOf).join("\n"));
    };
    // The list scripts see: changing it adopts what is then in it.
    const adopted = new Proxy(adoptedSheets, {
      set(target, key, value) {
        target[key] = value;
        if (key !== "length" || value < target.length) adopt([...target]);
        return true;
      },
      deleteProperty(target, key) {
        delete target[key];
        return true;
      },
    });
    // CSSOM §6.3: the sheet of a style or link element that is in the document.
    const sheetOf = (element) => {
      // In a document, which may be one a script made (`createHTMLDocument`).
      if (!(element.getRootNode() instanceof Document)) return null;
      let sheet = element[SHEET];
      if (element.localName === "style") {
        const text = element.textContent;
        // A style element whose text has changed starts over with a new sheet.
        if (!sheet || sheet[STATE].text !== text) {
          if (sheet) call("setSheetRules", element[ID], null);
          sheet = element[SHEET] = new CSSStyleSheet(KEY, { owner: element, text, href: null });
        }
        return sheet;
      }
      const linked = call("linkedSheet", element[ID]);
      if (linked === null) return null;
      const href = linked.slice(0, linked.indexOf("\n"));
      if (!sheet || sheet[STATE].href !== href) sheet = element[SHEET] = new CSSStyleSheet(KEY, { owner: element, text: linked.slice(href.length + 1), href });
      return sheet;
    };
    const sheets = (of) => {
      const found = [];
      for (const element of of.querySelectorAll("style, link")) {
        const sheet = sheetOf(element);
        if (sheet) found.push(sheet);
      }
      return found;
    };
    class StyleSheetList {
      #of;
      constructor(key, of) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        this.#of = of;
      }
      get length() {
        return sheets(this.#of).length;
      }
      item(index) {
        return sheets(this.#of)[index >>> 0] ?? null;
      }
      *[Symbol.iterator]() {
        yield* sheets(this.#of);
      }
      get [Symbol.toStringTag]() {
        return "StyleSheetList";
      }
    }
    const styleSheets = (of) => indexed(new StyleSheetList(KEY, of), () => sheets(of));
    return { StyleSheet, CSSStyleSheet, StyleSheetList, CSSRuleList, CSSRule, CSSStyleRule, CSSGroupingRule, CSSConditionRule, CSSMediaRule, CSSSupportsRule, styleSheets, adopted, adopt, sheetOf };
  };

  // DOM §4.9.2 Attr and NamedNodeMap: views of the attributes the engine
  // keeps as names and values. An Attr is made when a script asks for one,
  // and is the same object for as long as the attribute is on its element.
  const ATTR_NODES = Symbol("attribute nodes");
  let attributeNodes;
  const makeAttributeNodes = () => {
    const STATE = Symbol("state");
    class Attr {
      constructor(key, state) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        // owner: the element, or null when it is on none. name: the qualified name.
        this[STATE] = state;
      }
      get name() { return this[STATE].name; }
      get nodeName() { return this[STATE].name; }
      get namespaceURI() { return this[STATE].namespace; }
      get prefix() {
        const { name, namespace } = this[STATE];
        return namespace === null || !name.includes(":") ? null : name.slice(0, name.indexOf(":"));
      }
      get localName() {
        const { name, namespace } = this[STATE];
        return namespace === null ? name : name.slice(name.indexOf(":") + 1);
      }
      get value() {
        const { owner, name, value } = this[STATE];
        return owner ? (call("attributeValue", owner[ID], name) ?? "") : value;
      }
      set value(value) {
        const { owner, name, namespace } = this[STATE];
        if (!owner) this[STATE].value = String(value);
        else if (namespace === null) owner.setAttribute(name, value);
        else owner.setAttributeNS(namespace, name, value);
      }
      get nodeValue() { return this.value; }
      set nodeValue(value) { this.value = value ?? ""; }
      get textContent() { return this.value; }
      set textContent(value) { this.value = value ?? ""; }
      get ownerElement() { return this[STATE].owner; }
      get ownerDocument() { return document; }
      get specified() { return true; }
      get nodeType() { return 2; }
      get parentNode() { return null; }
      get parentElement() { return null; }
      get isConnected() { return false; }
      get [Symbol.toStringTag]() { return "Attr"; }
    }
    // An Attr is a Node that is in no tree.
    Object.setPrototypeOf(Attr, Node);
    Object.setPrototypeOf(Attr.prototype, Node.prototype);
    const namespaceOf = (element, name) => {
      const names = element.getAttributeNames();
      const namespace = names.length ? call("attributeNamespaces", element[ID]).split(" ")[names.indexOf(name)] : "-";
      return namespace === "-" || namespace === undefined ? null : namespace;
    };
    // The node of the attribute of `element` with this exact name, which it has.
    const nodeOf = (element, name) => {
      const nodes = (element[ATTR_NODES] ??= new Map());
      let node = nodes.get(name);
      if (!node) nodes.set(name, (node = new Attr(KEY, { owner: element, name, namespace: namespaceOf(element, name), value: "" })));
      return node;
    };
    // DOM §4.9 "get an attribute by name": of an HTML element, in lowercase.
    const named = (element, name) => {
      const names = element.getAttributeNames();
      const exact = names.includes(name) ? name : names.find((known) => known === name.toLowerCase() && element.getAttribute(name) !== null);
      return exact === undefined ? null : nodeOf(element, exact);
    };
    // An attribute of `element` has changed: the nodes of those that are gone
    // keep their last value and belong to no element.
    const changed = (element, oldValue) => {
      const names = element.getAttributeNames();
      for (const [name, node] of element[ATTR_NODES]) {
        if (names.includes(name)) continue;
        element[ATTR_NODES].delete(name);
        Object.assign(node[STATE], { owner: null, value: oldValue ?? "" });
      }
    };
    const attach = (element, attr) => {
      if (!(attr instanceof Attr)) throw new TypeError("Failed to execute 'setAttributeNode' on 'Element': parameter 1 is not of type 'Attr'.");
      const state = attr[STATE];
      if (state.owner === element) return attr;
      if (state.owner) throw new DOMException("Failed to execute 'setAttributeNode' on 'Element': The node provided is an attribute node that is already an attribute of another Element; attribute nodes must be explicitly cloned.", "InUseAttributeError");
      const previous = state.namespace === null ? named(element, state.name) : element.getAttributeNodeNS(state.namespace, attr.localName);
      if (previous) {
        const old = previous.value;
        element[ATTR_NODES].delete(previous.name);
        Object.assign(previous[STATE], { owner: null, value: old });
      }
      const { value } = state;
      if (state.namespace === null) element.setAttribute(state.name, value);
      else element.setAttributeNS(state.namespace, state.name, value);
      state.owner = element;
      (element[ATTR_NODES] ??= new Map()).set(state.name, attr);
      return previous;
    };
    const detach = (element, attr) => {
      if (!(attr instanceof Attr)) throw new TypeError("Failed to execute 'removeAttributeNode' on 'Element': parameter 1 is not of type 'Attr'.");
      if (attr[STATE].owner !== element) throw new DOMException("Failed to execute 'removeAttributeNode' on 'Element': The node provided is owned by another element.", "NotFoundError");
      const { name, namespace } = attr[STATE];
      // What `changed` does when the attribute goes, with the value it had.
      (element[ATTR_NODES] ??= new Map()).set(name, attr);
      if (namespace === null) element.removeAttribute(name);
      else element.removeAttributeNS(namespace, attr.localName);
      return attr;
    };
    class NamedNodeMap {
      #element;
      constructor(key, element) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        this.#element = element;
      }
      get length() { return this.#element.getAttributeNames().length; }
      item(index) {
        const name = this.#element.getAttributeNames()[index >>> 0];
        return name === undefined ? null : nodeOf(this.#element, name);
      }
      getNamedItem(name) { return named(this.#element, String(name)); }
      getNamedItemNS(namespace, localName) { return this.#element.getAttributeNodeNS(namespace, localName); }
      setNamedItem(attr) { return attach(this.#element, attr); }
      setNamedItemNS(attr) { return attach(this.#element, attr); }
      removeNamedItem(name) {
        const attr = named(this.#element, String(name));
        if (!attr) throw new DOMException(`Failed to execute 'removeNamedItem' on 'NamedNodeMap': No item with name '${name}' was found.`, "NotFoundError");
        return detach(this.#element, attr);
      }
      *[Symbol.iterator]() {
        for (const name of this.#element.getAttributeNames()) yield nodeOf(this.#element, name);
      }
      get [Symbol.toStringTag]() { return "NamedNodeMap"; }
    }
    // `attributes[0]` and `attributes.title`: looked up when they are read.
    const mapOf = (element) =>
      new Proxy(new NamedNodeMap(KEY, element), {
        get(map, key) {
          if (typeof key === "string" && !(key in map)) return /^\d+$/.test(key) ? (map.item(Number(key)) ?? undefined) : (map.getNamedItem(key) ?? undefined);
          const value = Reflect.get(map, key, map);
          return typeof value === "function" ? value.bind(map) : value;
        },
        has: (map, key) => key in map || (typeof key === "string" && (/^\d+$/.test(key) ? Number(key) < map.length : map.getNamedItem(key) !== null)),
      });
    const create = (name) => new Attr(KEY, { owner: null, name, namespace: null, value: "" });
    return { Attr, NamedNodeMap, nodeOf, named, changed, attach, detach, mapOf, create };
  };

  // HTML §10.2 Workers. A worker is another realm on the engine's thread
  // (docs/engine.md, "Worker"), known here by a number. Messages cross as
  // text, so a port or another transferable cannot be sent along.
  let workers;
  const makeWorkers = () => {
    const live = new Map();
    const fail = (message) => {
      throw new TypeError(`Failed to execute 'postMessage' on 'Worker': ${message}`);
    };
    class Worker extends EventTarget {
      #number;
      constructor(url, options) {
        if (!arguments.length) throw new TypeError("Failed to construct 'Worker': 1 argument required, but only 0 present.");
        super();
        let target;
        try {
          target = new URL(String(url), document.baseURI ?? locationObject.href);
        } catch {
          throw new DOMException(`Failed to construct 'Worker': '${url}' is not a valid URL.`, "SyntaxError");
        }
        // HTML §10.2.6.3: the script is of the same origin as the document.
        if (target.origin !== locationObject.origin) throw new DOMException(`Failed to construct 'Worker': Script at '${target.href}' cannot be accessed from origin '${locationObject.origin}'.`, "SecurityError");
        // A module worker is not told apart: its script runs as a classic one.
        this.#number = call("workerCreate", target.href, String(options?.name ?? ""));
        live.set(this.#number, this);
      }
      postMessage(message, options) {
        if (!arguments.length) fail("1 argument required, but only 0 present.");
        const transfer = Array.isArray(options) ? options : options?.transfer;
        if (transfer?.length) throw new DOMException("Failed to execute 'postMessage' on 'Worker': Transferring is not supported.", "DataCloneError");
        const text = serializeState(message) ?? "null";
        if (live.has(this.#number)) call("workerPost", this.#number, text);
      }
      terminate() {
        if (live.delete(this.#number)) call("workerEnd", this.#number);
      }
      get [Symbol.toStringTag]() {
        return "Worker";
      }
    }
    for (const type of ["message", "messageerror", "error"]) {
      Object.defineProperty(Worker.prototype, `on${type}`, {
        configurable: true,
        enumerable: true,
        get() {
          return currentHandler(this, type);
        },
        set(value) {
          handlerSlot(this, type, false).handler = typeof value === "function" ? value : null;
        },
      });
    }
    // What a worker says: a message, an exception nothing in it handled, or
    // that its script could not be fetched.
    const said = (number, kind, text) => {
      const worker = live.get(number);
      if (!worker) return;
      let event;
      if (kind === "message") {
        event = new (interfaceOf("MessageEvent"))("message");
        event.data = deserializeState(text);
      } else if (kind === "error") {
        event = new (interfaceOf("ErrorEvent"))("error", { ...JSON.parse(text), cancelable: true });
      } else {
        live.delete(number);
        event = new Event("error");
      }
      event.isTrusted = true;
      // HTML §10.2.5: unless the page handles it, the exception is reported here too.
      if (worker.dispatchEvent(event) && kind === "error") call("log", "error", event.message);
    };
    return { Worker, said };
  };

  // The global scope of a dedicated worker (HTML §10.2.1): this realm minus
  // what belongs to a window, plus what a worker has for its owner.
  const becomeWorker = (name) => {
    inWorker = true;
    // The interfaces and objects of documents and windows.
    const ofWindows = /^(HTML\w*|SVG\w*|Node|NodeList|NodeFilter|NodeIterator|TreeWalker|Element|Document|DocumentFragment|DocumentType|DOMImplementation|XMLDocument|Text|Comment|CDATASection|ProcessingInstruction|CharacterData|Attr|NamedNodeMap|DOMTokenList|DOMStringMap|Window|History|Location|Storage|Range|StaticRange|Selection|Image|Option|Audio|MutationObserver|MutationRecord|ResizeObserver\w*|IntersectionObserver\w*|CanvasRenderingContext2D|CanvasGradient|CanvasPattern|Path2D|TextMetrics|UIEvent|MouseEvent|PointerEvent|KeyboardEvent|FocusEvent|InputEvent|WheelEvent|CompositionEvent|SubmitEvent|PopStateEvent|HashChangeEvent|PageTransitionEvent|StorageEvent|ClipboardEvent|DragEvent|TouchEvent|CSS\w*|StyleSheet|MediaQueryList\w*|Screen|ShadowRoot|CustomElementRegistry|DataTransfer\w*|window|document|parent|top|frames|frameElement|opener|history|localStorage|sessionStorage|screen|customElements|visualViewport|alert|confirm|prompt|print|open|focus|blur|getComputedStyle|getSelection|matchMedia|scroll|scrollTo|scrollBy|scrollX|scrollY|pageXOffset|pageYOffset|innerWidth|innerHeight|outerWidth|outerHeight|devicePixelRatio|requestAnimationFrame|cancelAnimationFrame|requestIdleCallback|cancelIdleCallback|event|length|closed|status|on(?!message|messageerror|error|unhandledrejection|rejectionhandled|online|offline|languagechange)\w+)$/;
    for (const key of Object.getOwnPropertyNames(globalThis)) if (ofWindows.test(key)) delete globalThis[key];
    class WorkerGlobalScope extends EventTarget {
      constructor() {
        throw new TypeError("Illegal constructor");
      }
    }
    class DedicatedWorkerGlobalScope extends WorkerGlobalScope {}
    // The prototype of the global object cannot be replaced, so the scopes
    // (and what they extend) recognise it.
    const scopes = [EventTarget, WorkerGlobalScope, DedicatedWorkerGlobalScope];
    Object.defineProperty(EventTarget, Symbol.hasInstance, {
      // Inherited by every interface that extends EventTarget.
      value(value) {
        return (value === globalThis && scopes.includes(this)) || Function.prototype[Symbol.hasInstance].call(this, value);
      },
    });
    class WorkerNavigator {
      get [Symbol.toStringTag]() {
        return "WorkerNavigator";
      }
    }
    const scopeNavigator = new WorkerNavigator();
    for (const key of ["userAgent", "appCodeName", "appName", "appVersion", "platform", "product", "language", "languages", "onLine", "hardwareConcurrency", "userAgentData"]) {
      if (key in navigator) Object.defineProperty(scopeNavigator, key, { enumerable: true, get: () => navigator[key] });
    }
    const handlers = {};
    for (const type of ["message", "messageerror", "error", "unhandledrejection", "rejectionhandled", "online", "offline", "languagechange"]) handlers[`on${type}`] = globalThis[`on${type}`] ?? null;
    Object.assign(globalThis, handlers, {
      WorkerGlobalScope,
      DedicatedWorkerGlobalScope,
      WorkerNavigator,
      navigator: scopeNavigator,
      name,
      postMessage(message, options) {
        if (!arguments.length) throw new TypeError("Failed to execute 'postMessage' on 'DedicatedWorkerGlobalScope': 1 argument required, but only 0 present.");
        const transfer = Array.isArray(options) ? options : options?.transfer;
        if (transfer?.length) throw new DOMException("Failed to execute 'postMessage' on 'DedicatedWorkerGlobalScope': Transferring is not supported.", "DataCloneError");
        call("workerSay", true, serializeState(message) ?? "null");
      },
      close() {
        call("workerClose");
      },
      // HTML §10.3.1: scripts are fetched and run before this returns, which
      // the engine's thread cannot wait for (docs/engine.md, "Worker").
      importScripts(...urls) {
        if (urls.length) throw new DOMException(`Failed to execute 'importScripts' on 'WorkerGlobalScope': The script at '${urls[0]}' failed to load.`, "NetworkError");
      },
    });
    Object.defineProperty(globalThis, Symbol.toStringTag, { configurable: true, value: "DedicatedWorkerGlobalScope" });
  };

  // HTML §9.4 Channel messaging. Ports share a realm here. Each delivery
  // gets its own event loop turn so promises can run between messages.
  let messaging;
  let postedMessages;
  const makeMessaging = () => {
    class MessageEvent extends Event {
      constructor(type, init = {}) {
        super(type, init);
        this.data = init.data ?? null;
        this.origin = String(init.origin ?? "");
        this.lastEventId = String(init.lastEventId ?? "");
        this.source = init.source ?? null;
        this.ports = Object.freeze(Array.from(init.ports ?? []));
      }
    }
    class MessagePort extends EventTarget {
      #peer;
      #enabled = false;
      #pending = [];
      constructor(key, peer) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        super();
        this.#peer = peer;
        if (peer) peer.#peer = this;
      }
      postMessage(message, options) {
        if (!arguments.length) throw new TypeError("Expected a message");
        const data = structuredClone(message, Array.isArray(options) ? { transfer: options } : options);
        this.#peer?.#enqueue(data);
      }
      #enqueue(data) {
        if (!this.#enabled) {
          this.#pending.push(data);
          return;
        }
        (postedMessages ??= []).push(() => {
          if (!this.#enabled) return;
          const event = new MessageEvent("message");
          event.data = data;
          event.isTrusted = true;
          this.dispatchEvent(event);
        });
        call("setTimer", 0);
      }
      start() {
        if (this.#enabled || !this.#pending) return;
        this.#enabled = true;
        for (const data of this.#pending) this.#enqueue(data);
        this.#pending = null;
      }
      close() {
        if (this.#peer) this.#peer.#peer = null;
        this.#peer = null;
        this.#pending = null;
        this.#enabled = false;
      }
      get onmessage() { return currentHandler(this, "message"); }
      set onmessage(value) {
        handlerSlot(this, "message", false).handler = typeof value === "function" ? value : null;
        this.start();
      }
      get onmessageerror() { return currentHandler(this, "messageerror"); }
      set onmessageerror(value) {
        handlerSlot(this, "messageerror", false).handler = typeof value === "function" ? value : null;
      }
    }
    class MessageChannel {
      constructor() {
        const port1 = new MessagePort(KEY);
        Object.defineProperties(this, {
          port1: { value: port1, enumerable: true },
          port2: { value: new MessagePort(KEY, port1), enumerable: true },
        });
      }
    }
    return { MessageChannel, MessagePort, MessageEvent };
  };

  // DOM §6 Traversal. Walk the live tree, without snapshotting descendants.
  let traversal;
  let beforeRemoval;
  const makeTraversal = () => {
    const ACCEPT = 1, REJECT = 2, SKIP = 3;
    // An interface that only holds constants: a function that cannot be called.
    function NodeFilter() {
      throw new TypeError("Illegal constructor");
    }
    Object.assign(NodeFilter, {
      FILTER_ACCEPT: ACCEPT, FILTER_REJECT: REJECT, FILTER_SKIP: SKIP,
      SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_ATTRIBUTE: 2, SHOW_TEXT: 4,
      SHOW_CDATA_SECTION: 8, SHOW_ENTITY_REFERENCE: 16, SHOW_ENTITY: 32,
      SHOW_PROCESSING_INSTRUCTION: 64, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256,
      SHOW_DOCUMENT_TYPE: 512, SHOW_DOCUMENT_FRAGMENT: 1024, SHOW_NOTATION: 2048,
    });
    const accept = Symbol("filter a node");
    class Traversal {
      #active = false;
      constructor(key, root, whatToShow = NodeFilter.SHOW_ALL, filter = null) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        idOf(root);
        if (filter !== null && typeof filter !== "object" && typeof filter !== "function") {
          throw new TypeError("Expected a NodeFilter");
        }
        Object.defineProperties(this, {
          root: { value: root }, whatToShow: { value: whatToShow >>> 0 }, filter: { value: filter },
        });
      }
      [accept](node) {
        if (this.#active) throw new DOMException("Filter is already active", "InvalidStateError");
        if (!(this.whatToShow & (1 << (node.nodeType - 1)))) return SKIP;
        const filter = this.filter;
        if (!filter) return ACCEPT;
        this.#active = true;
        try {
          return (typeof filter === "function" ? filter(node) : filter.acceptNode(node)) & 0xffff;
        } finally {
          this.#active = false;
        }
      }
    }

    // The first node after this subtree in tree order.
    const beyond = (node, root) => {
      while (node && node !== root) {
        const sibling = node.nextSibling;
        if (sibling) return sibling;
        node = node.parentNode;
      }
      return null;
    };
    const preceding = (node, root) => {
      if (node === root) return null;
      let previous = node.previousSibling;
      if (!previous) return node.parentNode;
      while (previous.lastChild) previous = previous.lastChild;
      return previous;
    };

    class TreeWalker extends Traversal {
      #current;
      constructor(key, root, show, filter) {
        super(key, root, show, filter);
        this.#current = root;
      }
      get currentNode() { return this.#current; }
      set currentNode(node) { idOf(node); this.#current = node; }
      parentNode() {
        let node = this.#current;
        while (node !== this.root && (node = node.parentNode)) {
          if (this[accept](node) === ACCEPT) return this.#current = node;
        }
        return null;
      }
      // Skipped nodes expose their children at the same level. Rejected
      // nodes hide their entire subtree.
      #childOrSibling(reverse, siblings) {
        const child = reverse ? "lastChild" : "firstChild";
        const sibling = reverse ? "previousSibling" : "nextSibling";
        const start = this.#current;
        if (siblings && start === this.root) return null;
        let node = start;
        let candidate = node[siblings ? sibling : child];
        if (!siblings && !candidate) return null;
        for (;;) {
          if (candidate) {
            node = candidate;
            const result = this[accept](node);
            if (result === ACCEPT) return this.#current = node;
            candidate = (result === SKIP && node[child]) || node[sibling];
          } else {
            node = node.parentNode;
            if (!node || node === this.root || (!siblings && node === start)) return null;
            if (siblings && this[accept](node) === ACCEPT) return null;
            candidate = node[sibling];
          }
        }
      }
      firstChild() { return this.#childOrSibling(false, false); }
      lastChild() { return this.#childOrSibling(true, false); }
      nextSibling() { return this.#childOrSibling(false, true); }
      previousSibling() { return this.#childOrSibling(true, true); }
      nextNode() {
        let node = this.#current;
        let result = SKIP;
        while ((node = (result !== REJECT && node.firstChild) || beyond(node, this.root))) {
          result = this[accept](node);
          if (result === ACCEPT) return this.#current = node;
        }
        return null;
      }
      previousNode() {
        let node = this.#current;
        while (node && node !== this.root) {
          if (!node.previousSibling) {
            node = node.parentNode;
            if (node && this[accept](node) === ACCEPT) return this.#current = node;
            continue;
          }
          node = node.previousSibling;
          let result = this[accept](node);
          while (result !== REJECT && node.lastChild) {
            node = node.lastChild;
            result = this[accept](node);
          }
          if (result === ACCEPT) return this.#current = node;
        }
        return null;
      }
    }

    // DOM §6.1: keep the cursor valid when its reference subtree goes
    // away. A document must not keep discarded iterators alive.
    const iterators = new Set();
    const removing = Symbol("pre-remove");
    let cleanup;
    const notify = (node) => {
      for (const ref of iterators) {
        const iterator = ref.deref();
        if (iterator) iterator[removing](node);
        else iterators.delete(ref);
      }
    };
    class NodeIterator extends Traversal {
      #reference;
      #before = true;
      constructor(key, root, show, filter) {
        super(key, root, show, filter);
        this.#reference = root;
        const ref = new WeakRef(this);
        iterators.add(ref);
        beforeRemoval = notify;
        cleanup ??= new FinalizationRegistry((ref) => {
          iterators.delete(ref);
          if (!iterators.size) beforeRemoval = undefined;
        });
        cleanup.register(this, ref);
      }
      get referenceNode() { return this.#reference; }
      get pointerBeforeReferenceNode() { return this.#before; }
      [removing](node) {
        if (node === this.root || !this.root.contains(node) || !node.contains(this.#reference)) return;
        if (this.#before) {
          const next = beyond(node, this.root);
          if (next) {
            this.#reference = next;
            return;
          }
          this.#before = false;
        }
        this.#reference = preceding(node, this.root);
      }
      #move(forward) {
        let node = this.#reference;
        let before = this.#before;
        while (node) {
          if (before === forward) before = !before;
          else node = forward ? node.firstChild ?? beyond(node, this.root) : preceding(node, this.root);
          if (node && this[accept](node) === ACCEPT) {
            this.#before = before;
            return this.#reference = node;
          }
        }
        return null;
      }
      nextNode() { return this.#move(true); }
      previousNode() { return this.#move(false); }
      detach() {} // DOM §6.1: retained for compatibility, does nothing.
    }
    return { NodeFilter, TreeWalker, NodeIterator };
  };

  const makeInterface = (name) => {
    switch (name) {
      case "TreeWalker":
      case "NodeIterator":
      case "NodeFilter":
        return (traversal ??= makeTraversal())[name];
      case "MessageChannel":
      case "MessagePort":
      case "MessageEvent":
        return (messaging ??= makeMessaging())[name];
      case "Worker":
        return (workers ??= makeWorkers()).Worker;
      case "Attr":
      case "NamedNodeMap":
        return (attributeNodes ??= makeAttributeNodes())[name];
      case "DOMTokenList":
        return makeTokenList();
      case "HTMLAreaElement":
      case "HTMLAnchorElement":
        return htmlElement(name, [["href", "url"], ["target"], ["rel"], ["download"]]);
      case "HTMLImageElement":
        return htmlElement(name, [["src", "url"], ["alt"], ["width", "number"], ["height", "number"]]);
      case "HTMLIFrameElement": {
        // The document inside is a context of its own (docs/engine.md, "iframe").
        const type = htmlElement(name, [["src", "url"], ["srcdoc"], ["name"], ["width"], ["height"], ["allow"], ["loading"]]);
        // HTML §4.8.5: null unless the iframe is in the document and shows a
        // document of this origin (docs/engine.md, "iframe").
        Object.defineProperties(type.prototype, {
          contentWindow: { configurable: true, enumerable: true, get() { return call("frameWindow", this[ID]); } },
          // What the tokens forbid is not enforced: the document inside runs as any other.
          sandbox: {
            configurable: true,
            enumerable: true,
            get() { return kept(this, "sandbox", () => new (interfaceOf("DOMTokenList"))(KEY, this, "sandbox")); },
            set(value) { this.sandbox.value = value; },
          },
          contentDocument: { configurable: true, enumerable: true, get() { return call("frameWindow", this[ID])?.document ?? null; } },
        });
        return type;
      }
      case "HTMLCanvasElement": {
        // HTML §4.12.5. Nothing is drawn (docs/features.md, "Canvas 2D"):
        // the 2D context takes what it is told and paints nothing, and
        // there is no other kind of context.
        const type = htmlElement(name);
        const size = (attribute, fallback) => ({
          configurable: true,
          get() {
            // HTML §2.3.4.2: a non-negative integer, or the default.
            const value = /^[ \t\n\f\r]*\+?(\d+)/.exec(this.getAttribute(attribute) ?? "");
            return value ? Number(value[1]) : fallback;
          },
          set(value) {
            this.setAttribute(attribute, String(value));
          },
        });
        Object.defineProperties(type.prototype, {
          width: size("width", 300),
          height: size("height", 150),
          getContext: {
            configurable: true,
            writable: true,
            value(kind) {
              return canvases().contextOf(this, String(kind));
            },
          },
        });
        return type;
      }
      case "HTMLMetaElement":
        return htmlElement(name, [["name"], ["content"], ["httpEquiv", "string", "http-equiv"], ["media"], ["scheme"]]);
      case "HTMLLinkElement": {
        const type = htmlElement(name, [["href", "url"], ["rel"], ["as"], ["media"], ["type"]]);
        Object.defineProperty(type.prototype, "sheet", { configurable: true, enumerable: true, get() { return (cssom ??= makeCssom()).sheetOf(this); } });
        return type;
      }
      case "HTMLScriptElement":
        return htmlElement(name, [["src", "url"], ["type"], ["async", "boolean"], ["defer", "boolean"]]);
      case "HTMLStyleElement": {
        const type = htmlElement(name, [["media"], ["type"]]);
        Object.defineProperty(type.prototype, "sheet", { configurable: true, enumerable: true, get() { return (cssom ??= makeCssom()).sheetOf(this); } });
        return type;
      }
      case "StyleSheet":
      case "CSSStyleSheet":
      case "StyleSheetList":
      case "CSSRuleList":
      case "CSSRule":
      case "CSSStyleRule":
      case "CSSGroupingRule":
      case "CSSConditionRule":
      case "CSSMediaRule":
      case "CSSSupportsRule":
        return (cssom ??= makeCssom())[name];
      case "HTMLFormElement": {
        const type = htmlElement(name, [["action", "url"], ["rel"], ["method"], ["name"], ["noValidate", "boolean"], ["target"], ["enctype"]]);
        Object.defineProperties(type.prototype, {
          elements: { configurable: true, get() { return kept(this, "elements", () => formControls(this)); } },
          length: { configurable: true, get() { return this.elements.length; } },
          // HTML §4.10.21.5: a reset event, then every control back to its defaults.
          reset: {
            configurable: true,
            writable: true,
            value() {
              if (!this.dispatchEvent(new Event("reset", { bubbles: true, cancelable: true }))) return;
              for (const control of this.elements) {
                if (control.localName === "select") for (const option of queryAll(control, "option")) call("setSelected", option[ID], null);
                else call("resetControl", control[ID]);
              }
            },
          },
          // HTML §4.10.3: submit() sends the form without a submit event.
          submit: { configurable: true, writable: true, value() { if (this.isConnected) call("submit", this[ID], null); } },
          requestSubmit: { configurable: true, writable: true, value(submitter = null) { user().submit(this, submitter); } },
        });
        return validationMethods(type);
      }
      case "HTMLLabelElement":
        return htmlElement(name, [["htmlFor", "string", "for"]]);
      case "HTMLInputElement":
      case "HTMLButtonElement":
      case "HTMLSelectElement":
      case "HTMLOptionElement":
      case "HTMLTextAreaElement":
      case "HTMLFieldSetElement":
        return makeControl(name);
      case "HTMLTableElement":
      case "HTMLTableSectionElement":
      case "HTMLTableRowElement":
      case "HTMLTableCellElement":
        return makeTablePart(name);
      case "HTMLTemplateElement": {
        // HTML §4.12.3: what is written inside a template is in its `content`,
        // not among its children.
        const type = htmlElement(name);
        Object.defineProperty(type.prototype, "content", {
          configurable: true,
          get() {
            return wrap(call("content", this[ID]));
          },
        });
        return type;
      }
      // Elements of the other namespaces have no interfaces of their own yet.
      case "SVGElement":
        return class SVGElement extends Element {};
      case "MathMLElement":
        return class MathMLElement extends Element {};
      case "StorageEvent":
        return class StorageEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.key = init.key ?? null;
            this.oldValue = init.oldValue ?? null;
            this.newValue = init.newValue ?? null;
            this.url = String(init.url ?? "");
            this.storageArea = init.storageArea ?? null;
          }
        };
      case "Storage":
        return storages().Storage;
      case "IntersectionObserver":
        return intersections().IntersectionObserver;
      case "IntersectionObserverEntry":
        return intersections().IntersectionObserverEntry;
      case "ResizeObserver":
        return resizes().ResizeObserver;
      case "DOMImplementation":
      case "XMLDocument":
        return others()[name];
      case "Image": {
        // HTML §4.8.3: `new Image(width, height)` makes an `img` element.
        const Image = function (width, height) {
          if (!new.target) throw new TypeError("Failed to construct 'Image': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
          const image = document.createElement("img");
          if (width !== undefined) image.setAttribute("width", String(width >>> 0));
          if (height !== undefined) image.setAttribute("height", String(height >>> 0));
          return image;
        };
        Object.defineProperty(Image, "length", { value: 0 });
        Image.prototype = interfaceOf("HTMLImageElement").prototype;
        return Image;
      }
      case "NavigatorUAData":
        return (uaData ??= makeUAData()).NavigatorUAData;
      case "CanvasRenderingContext2D":
      case "Path2D":
      case "CanvasGradient":
      case "CanvasPattern":
      case "TextMetrics":
      case "ImageData":
        return canvases()[name];
      case "CustomElementRegistry":
        return customElementsApi().CustomElementRegistry;
      case "DOMParser":
        // HTML §8.5.1 DOM parsing: only HTML is parsed here. There is no
        // XML parser, and the XML types say so instead of answering with
        // a document that is not what XML would have made (#128).
        return class DOMParser {
          parseFromString(string, type) {
            if (arguments.length < 2) throw new TypeError(`Failed to execute 'parseFromString' on 'DOMParser': 2 arguments required, but only ${arguments.length} present.`);
            type = String(type);
            if (["text/xml", "application/xml", "application/xhtml+xml", "image/svg+xml"].includes(type)) {
              throw new DOMException(`Failed to execute 'parseFromString' on 'DOMParser': parsing '${type}' is not supported.`, "NotSupportedError");
            }
            if (type !== "text/html") throw new TypeError(`Failed to execute 'parseFromString' on 'DOMParser': The provided value '${type}' is not a valid enum value of type SupportedType.`);
            const { addresses } = others();
            const parsed = wrap(call("parseDocument", String(string)));
            addresses.set(parsed, document.URL);
            return parsed;
          }
          get [Symbol.toStringTag]() {
            return "DOMParser";
          }
        };
      case "XMLSerializer": {
        // DOM Parsing §3.2 XML serialization, as far as the nodes of an
        // HTML page need it: elements say their namespace where it differs
        // from that of what they are in, and elements without content
        // close themselves.
        const VOID = ["area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input", "keygen", "link", "meta", "param", "source", "track", "wbr"];
        const XLINK = "http://www.w3.org/1999/xlink";
        const text = (data) => data.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
        const value = (data) => text(data).replace(/"/g, "&quot;").replace(/\t/g, "&#9;").replace(/\n/g, "&#10;").replace(/\r/g, "&#13;");
        const serialize = (node, inherited, declared) => {
          switch (node.nodeType) {
            case 1: {
              const namespace = node.namespaceURI;
              const name = node.tagName === node.localName.toUpperCase() && namespace === HTML_NAMESPACE ? node.localName : node.tagName;
              let markup = `<${name}`;
              if (namespace !== inherited && namespace !== null) markup += ` xmlns="${value(namespace)}"`;
              for (const attribute of node.getAttributeNames()) {
                if (attribute.startsWith("xlink:") && !declared.includes("xlink") && node.getAttributeNode(attribute)?.namespaceURI === XLINK) {
                  markup += ` xmlns:xlink="${XLINK}"`;
                  declared = [...declared, "xlink"];
                }
                markup += ` ${attribute}="${value(node.getAttribute(attribute))}"`;
              }
              const html = namespace === HTML_NAMESPACE;
              const children = html && node.localName === "template" ? node.content.childNodes : node.childNodes;
              if (children.length === 0 && (!html || VOID.includes(node.localName))) return `${markup}${html ? " " : ""}/>`;
              return `${markup}>${[...children].map((child) => serialize(child, namespace, declared)).join("")}</${name}>`;
            }
            case 3:
              return text(node.data);
            case 4:
              return `<![CDATA[${node.data}]]>`;
            case 7:
              return `<?${node.target} ${node.data}?>`;
            case 8:
              return `<!--${node.data}-->`;
            case 9:
            case 11:
              return [...node.childNodes].map((child) => serialize(child, inherited, declared)).join("");
            case 10:
              return `<!DOCTYPE ${node.name}${node.publicId ? ` PUBLIC "${node.publicId}"` : node.systemId ? " SYSTEM" : ""}${node.systemId ? ` "${node.systemId}"` : ""}>`;
            default:
              return "";
          }
        };
        return class XMLSerializer {
          serializeToString(root) {
            if (!(root instanceof Node)) throw new TypeError("Failed to execute 'serializeToString' on 'XMLSerializer': parameter 1 is not of type 'Node'.");
            return serialize(root, null, []);
          }
          get [Symbol.toStringTag]() {
            return "XMLSerializer";
          }
        };
      }
      case "AbstractRange":
      case "Range":
      case "StaticRange":
      case "Selection":
        return ranges()[name];
      case "ResizeObserverEntry":
        return resizes().ResizeObserverEntry;
      case "WheelEvent":
        // UI Events §3.7
        return Object.assign(
          class WheelEvent extends MouseEvent {
            constructor(type, init = {}) {
              super(type, init);
              this.deltaX = Number(init.deltaX ?? 0);
              this.deltaY = Number(init.deltaY ?? 0);
              this.deltaZ = Number(init.deltaZ ?? 0);
              this.deltaMode = init.deltaMode ?? 0;
            }
          },
          { DOM_DELTA_PIXEL: 0, DOM_DELTA_LINE: 1, DOM_DELTA_PAGE: 2 },
        );
      case "ValidityState": {
        const controls = new WeakMap();
        class ValidityState {
          constructor(key, control) {
            if (key !== KEY) throw new TypeError("Illegal constructor");
            controls.set(this, control);
          }
        }
        for (const flag of ["valueMissing", "typeMismatch", "patternMismatch", "rangeUnderflow",
          "rangeOverflow", "stepMismatch", "customError", "badInput", "tooLong", "tooShort", "valid"]) {
          Object.defineProperty(ValidityState.prototype, flag, {
            configurable: true, enumerable: true, get() { return flagsOf(controls.get(this)).includes(flag); },
          });
        }
        return ValidityState;
      }
      case "PageTransitionEvent":
        return class PageTransitionEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.persisted = Boolean(init.persisted);
          }
        };
      case "PopStateEvent":
        return class PopStateEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.state = init.state ?? null;
          }
        };
      case "HashChangeEvent":
        return class HashChangeEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.oldURL = String(init.oldURL ?? "");
            this.newURL = String(init.newURL ?? "");
          }
        };
      case "ErrorEvent":
        return class ErrorEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.message = String(init.message ?? "");
            this.filename = String(init.filename ?? "");
            this.lineno = Number(init.lineno) >>> 0;
            this.colno = Number(init.colno) >>> 0;
            this.error = init.error ?? null;
          }
        };
      case "IdleDeadline":
        return class IdleDeadline {
          #end;
          constructor(key, late, end) {
            if (key !== KEY) throw new TypeError("Illegal constructor");
            this.didTimeout = late;
            this.#end = end;
          }
          timeRemaining() {
            return this.didTimeout ? 0 : Math.max(0, this.#end - Date.now());
          }
        };
      case "ProgressEvent":
        return class ProgressEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.lengthComputable = Boolean(init.lengthComputable);
            this.loaded = Number(init.loaded ?? 0);
            this.total = Number(init.total ?? 0);
          }
        };
      case "SubmitEvent":
        return class SubmitEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.submitter = init.submitter ?? null;
          }
        };
      default:
        return htmlElement(name);
    }
  };

  // HTML §4.10.3 form.elements: the listed elements the form owns, in tree order.
  const formControls = (form) => {
    class HTMLFormControlsCollection extends HTMLCollection {
      // HTML §2.6.4.2: several controls of one name come as a list.
      namedItem(name) {
        if (name === "") return null;
        const named = this[NODES]().filter((e) => e.getAttribute("id") === name || e.getAttribute("name") === name);
        if (named.length < 2) return named[0] ?? null;
        class RadioNodeList extends NodeList {
          get value() {
            return named.find((e) => e.localName === "input" && e.getAttribute("type")?.toLowerCase() === "radio" && e.checked)?.value ?? "";
          }
          get [Symbol.toStringTag]() {
            return "RadioNodeList";
          }
        }
        return collection(RadioNodeList, () => named, false);
      }
      get [Symbol.toStringTag]() {
        return "HTMLFormControlsCollection";
      }
    }
    const listed = "button, fieldset, input, object, output, select, textarea";
    const read = () =>
      queryAll(document, listed).filter((control) => {
        if (control.localName === "input" && control.getAttribute("type")?.toLowerCase() === "image") return false;
        const named = control.getAttribute("form");
        return named !== null ? named !== "" && document.getElementById(named) === form : form.contains(control);
      });
    return collection(HTMLFormControlsCollection, read, true);
  };
  // HTML §4.10.3: a form has its controls as properties, by name and by index.
  const formHandler = {
    get(target, key, receiver) {
      if (typeof key === "symbol" || key in target) return Reflect.get(target, key, receiver);
      const elements = wrap(target[ID]).elements;
      return isIndex(key) ? elements[key] : (elements.namedItem(key) ?? undefined);
    },
    has(target, key) {
      if (key in target || typeof key !== "string") return key in target;
      const elements = wrap(target[ID]).elements;
      return isIndex(key) ? Number(key) < elements.length : elements.namedItem(key) !== null;
    },
  };

  const interfaces = new Map();
  const interfaceOf = (name) => {
    let type = interfaces.get(name);
    if (!type) interfaces.set(name, (type = makeInterface(name)));
    return type;
  };
  for (const name of [
    "CSSStyleSheet",
    "CSSRuleList",
    "StyleSheetList",
    "Range",
    "Selection",
    "TreeWalker",
    "NodeIterator",
    "NodeFilter",
    "MessageChannel",
    "MessagePort",
    "MessageEvent",
    "Worker",
    "StyleSheet",
    "CSSStyleSheet",
    "StyleSheetList",
    "CSSRuleList",
    "CSSRule",
    "CSSStyleRule",
    "CSSGroupingRule",
    "CSSConditionRule",
    "CSSMediaRule",
    "CSSSupportsRule",
    "Attr",
    "NamedNodeMap",
    "DOMTokenList",
    "HTMLAreaElement",
    "HTMLAnchorElement",
    "HTMLImageElement",
    "HTMLIFrameElement",
    "HTMLCanvasElement",
    "HTMLLinkElement",
    "HTMLScriptElement",
    "HTMLStyleElement",
    "HTMLFormElement",
    "HTMLLabelElement",
    "HTMLInputElement",
    "HTMLButtonElement",
    "HTMLSelectElement",
    "HTMLOptionElement",
    "HTMLFieldSetElement",
    "HTMLTextAreaElement",
    "HTMLDivElement",
    "HTMLSpanElement",
    "HTMLParagraphElement",
    "HTMLHeadingElement",
    "HTMLUListElement",
    "HTMLOListElement",
    "HTMLLIElement",
    "HTMLBodyElement",
    "HTMLHeadElement",
    "HTMLHtmlElement",
    "HTMLTitleElement",
    "HTMLMetaElement",
    "HTMLTemplateElement",
    "HTMLTableElement",
    "HTMLTableSectionElement",
    "HTMLTableRowElement",
    "HTMLTableCellElement",
    "SVGElement",
    "MathMLElement",
    "SubmitEvent",
    "ValidityState",
    "PageTransitionEvent",
    "PopStateEvent",
    "WheelEvent",
    "StorageEvent",
    "Storage",
    "IntersectionObserver",
    "IntersectionObserverEntry",
    "ResizeObserver",
    "ResizeObserverEntry",
    "DOMImplementation",
    "XMLDocument",
    "Image",
    "NavigatorUAData",
    "CanvasRenderingContext2D",
    "Path2D",
    "CanvasGradient",
    "CanvasPattern",
    "TextMetrics",
    "ImageData",
    "AbstractRange",
    "Range",
    "StaticRange",
    "CustomElementRegistry",
    "DOMParser",
    "XMLSerializer",
    "Selection",
    "HashChangeEvent",
    "IdleDeadline",
    "ErrorEvent",
    "ProgressEvent",
  ]) {
    // Reading the name makes the interface. A script can also put something
    // else under it.
    Object.defineProperty(globalThis, name, {
      configurable: true,
      get() {
        const value = interfaceOf(name);
        Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
        return value;
      },
      set(value) {
        Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
      },
    });
  }

  // HTML §4.10.10: `new Option(text, value, defaultSelected, selected)`.
  Object.defineProperty(globalThis, "Option", {
    configurable: true,
    writable: true,
    value: function Option(text = "", value, defaultSelected = false, selected = false) {
      const option = document.createElement("option");
      if (text !== "") option.textContent = text;
      if (value !== undefined) option.setAttribute("value", String(value));
      if (defaultSelected) option.setAttribute("selected", "");
      call("setSelected", option[ID], Boolean(selected));
      return option;
    },
  });

  // Whether `owner` is the document of the window, not one that
  // `document.implementation` made.
  const shown = (owner) => owner === document;
  const made = (owner, node) => (owner === document && !otherDocuments ? node : madeIn(owner, node));
  class Document extends Node {
    createTreeWalker(root, whatToShow, filter) {
      return new (interfaceOf("TreeWalker"))(KEY, root, whatToShow, filter);
    }
    createNodeIterator(root, whatToShow, filter) {
      return new (interfaceOf("NodeIterator"))(KEY, root, whatToShow, filter);
    }
    // HTML §3.1.4: match the literal name on HTML elements only.
    getElementsByName(name) {
      if (!arguments.length) throw new TypeError("Expected a name");
      const value = String(name);
      return liveNodes(() => queryAll(this, "[name]").filter(
        (element) => element.namespaceURI === HTML_NAMESPACE && element.getAttribute("name") === value,
      ));
    }
    // CSSOM View §5: the element that stands for the viewport's scrolling.
    // (In quirks mode that would be the body; documents here are not told apart.)
    get scrollingElement() {
      return this.documentElement;
    }
    get documentElement() {
      return elementsOf(this)[0] ?? null;
    }
    get head() {
      return elementsOf(this.documentElement ?? this).find((e) => e.localName === "head") ?? null;
    }
    get doctype() {
      return childrenOf(this).find((child) => child instanceof DocumentType) ?? null;
    }
    get body() {
      return elementsOf(this.documentElement ?? this).find((e) => e.localName === "body") ?? null;
    }
    get title() {
      return (this.querySelector("title")?.textContent ?? "").replace(/\s+/g, " ").trim();
    }
    set title(value) {
      let title = this.querySelector("title");
      if (!title) title = this.head?.appendChild(this.createElement("title"));
      if (title) title.textContent = value;
    }
    // A document that is not shown (`document.implementation`) has no
    // window, no address and nothing to load: `shown` tells them apart.
    get implementation() {
      return others().implementationOf(this);
    }
    get contentType() {
      return otherDocuments?.contentTypes.get(this) ?? "text/html";
    }
    // DOM §4.5 "adopt": the node leaves where it is and belongs to this document.
    adoptNode(node) {
      if (!(node instanceof Node)) throw new TypeError("Failed to execute 'adoptNode' on 'Document': parameter 1 is not of type 'Node'.");
      if (node instanceof Document) throw new DOMException("Failed to execute 'adoptNode' on 'Document': The node provided is of type '#document', which may not be adopted.", "NotSupportedError");
      if (node.parentNode) detach(node);
      if (otherDocuments || this !== document) madeIn(this, node);
      return node;
    }
    importNode(node, deep = false) {
      if (!(node instanceof Node)) throw new TypeError("Failed to execute 'importNode' on 'Document': parameter 1 is not of type 'Node'.");
      if (node instanceof Document) throw new DOMException("Failed to execute 'importNode' on 'Document': The node provided is a document, which may not be imported.", "NotSupportedError");
      const copy = node.cloneNode(deep);
      if (otherDocuments || this !== document) madeIn(this, copy);
      return copy;
    }
    get readyState() {
      return shown(this) ? internals.readyState : "complete";
    }
    get location() {
      return shown(this) ? location() : null;
    }
    set location(value) {
      if (shown(this)) go(value);
    }
    get defaultView() {
      return shown(this) ? globalThis : null;
    }
    get URL() {
      return shown(this) ? location().href : (otherDocuments?.addresses.get(this) ?? "about:blank");
    }
    get documentURI() {
      return this.URL;
    }
    // CSSOM §6.2: the sheets of the document's style and link elements.
    get styleSheets() {
      return kept(this, "styleSheets", () => (cssom ??= makeCssom()).styleSheets(this));
    }
    get adoptedStyleSheets() {
      return (cssom ??= makeCssom()).adopted;
    }
    set adoptedStyleSheets(sheets) {
      (cssom ??= makeCssom()).adopt([...sheets]);
    }
    // DOM §4.5: quirks mode, which a document without a doctype is in.
    get compatMode() {
      return this.doctype === null ? "BackCompat" : "CSS1Compat";
    }
    // Pages are never told that nobody is looking: their behaviour, and with
    // it the accessibility tree, stays what it would be in the foreground.
    get visibilityState() {
      return this.hidden ? "hidden" : "visible";
    }
    get hidden() {
      return internals.hidden ?? false;
    }
    get activeElement() {
      return (shown(this) ? focused() : null) ?? this.body;
    }
    get cookie() {
      return shown(this) ? call("cookie") : "";
    }
    set cookie(value) {
      if (shown(this)) call("setCookie", String(value));
    }
    get scripts() {
      return kept(this, "scripts", () => liveElements(() => queryAll(this, "script")));
    }
    get forms() {
      return kept(this, "forms", () => liveElements(() => queryAll(this, "form")));
    }
    get images() {
      return kept(this, "images", () => liveElements(() => queryAll(this, "img")));
    }
    get links() {
      return kept(this, "links", () => liveElements(() => queryAll(this, "a[href], area[href]")));
    }
    getElementById(id) {
      if (shown(this)) return wrap(call("getElementById", String(id)));
      return queryAll(this, "[id]").find((element) => element.id === String(id)) ?? null;
    }
    createElement(name) {
      const element = made(this, wrap(call("createElement", String(name))));
      return customs ? customs.created(element) : element;
    }
    createElementNS(namespace, name) {
      return made(this, wrap(call("createElement", String(name), String(namespace))));
    }
    createTextNode(data) {
      return made(this, wrap(call("createText", String(data))));
    }
    // DOM §4.5: in an HTML document the name is lowercased.
    createAttribute(name) {
      name = String(name);
      if (name === "" || /[\s/>=]/.test(name)) throw new DOMException("Failed to execute 'createAttribute' on 'Document': The localName provided contains an invalid character.", "InvalidCharacterError");
      return (attributeNodes ??= makeAttributeNodes()).create(name.toLowerCase());
    }
    createComment(data) {
      return made(this, wrap(call("createComment", String(data))));
    }
    createDocumentFragment() {
      return made(this, wrap(call("createFragment")));
    }
    createRange() {
      return new (ranges().Range)();
    }
    getSelection() {
      return ranges().selection;
    }
    createEvent() {
      const event = new Event("");
      event.initEvent = (type, bubbles, cancelable) => Object.assign(event, { type, bubbles: !!bubbles, cancelable: !!cancelable });
      return event;
    }
    hasFocus() {
      // HTML §6.6.6: the document of an iframe has it while the iframe does.
      if (shown(this) && embedder) return embedder.__kasumi.frameHasFocus(globalThis);
      return shown(this);
    }
    // HTML §6.8.4 (obsolete) editing commands. There are none here
    // (#212): every command answers as an unknown one does in Chromium,
    // so a page that asks first takes its other path.
    execCommand() {
      return false;
    }
    queryCommandSupported() {
      return false;
    }
    queryCommandEnabled() {
      return false;
    }
    queryCommandState() {
      return false;
    }
    queryCommandIndeterm() {
      return false;
    }
    queryCommandValue() {
      return "";
    }
    // HTML §8.4.3: while the document is parsed, what is written is parsed
    // next. It is parsed once the script that wrote it has ended, not
    // during the call: the script itself does not see what it wrote.
    // Only the document that is shown has a parser to write to.
    write(...text) {
      if (shown(this)) call("write", text.join(""));
    }
    writeln(...text) {
      if (shown(this)) call("write", `${text.join("")}\n`);
    }
    get currentScript() {
      return shown(this) ? (internals.currentScript ?? null) : null;
    }
  }
  Object.defineProperties(Document.prototype, ParentNode);

  const create = (id) => {
    switch (call("type", id)) {
      case 1: {
        if (call("namespace", id) !== HTML_NAMESPACE) {
          return new (interfaceOf(call("namespace", id).endsWith("svg") ? "SVGElement" : "MathMLElement"))(KEY, id);
        }
        const name = elementInterface(call("name", id));
        const element = new (name ? interfaceOf(name) : HTMLElement)(KEY, id);
        return name === "HTMLFormElement" ? new Proxy(element, formHandler) : element;
      }
      case 3:
        return new Text(KEY, id);
      case 8:
        return new Comment(KEY, id);
      case 9:
        return new Document(KEY, id);
      case 10:
        return new DocumentType(KEY, id);
      default:
        return new DocumentFragment(KEY, id);
    }
  };
  function wrap(id) {
    if (id == null) return null;
    let wrapper = wrappers.get(id);
    if (!wrapper) wrappers.set(id, (wrapper = create(id)));
    return wrapper;
  }

  const focused = () => wrap(call("focused"));

  // ---- URL (a subset of the URL Standard, for http URLs) ----

  // What URLSearchParams objects belong to: the function that tells the URL.
  const paramsOwners = new WeakMap();
  let adoptParams;
  class URLSearchParams {
    #pairs = [];
    constructor(init = "") {
      if (typeof init === "string") {
        for (const part of init.replace(/^\?/, "").split("&")) {
          if (part === "") continue;
          const [name, ...rest] = part.split("=");
          const decode = (text) => decodeURIComponent(text.replace(/\+/g, " "));
          this.#pairs.push([decode(name), decode(rest.join("="))]);
        }
      } else if (init) {
        for (const [name, value] of Symbol.iterator in init ? init : Object.entries(init)) this.append(name, value);
      }
    }
    // Tells the URL this belongs to, if any, that the list changed.
    #update() {
      paramsOwners.get(this)?.(this.toString());
    }
    static {
      // The query of the URL changed: the list is parsed from it again.
      adoptParams = (params, query) => {
        params.#pairs = new URLSearchParams(query).#pairs;
      };
    }
    append(name, value) {
      this.#pairs.push([String(name), String(value)]);
      this.#update();
    }
    delete(name) {
      this.#pairs = this.#pairs.filter(([key]) => key !== name);
      this.#update();
    }
    sort() {
      // Stable, by code units (URL Standard §5.2).
      this.#pairs.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
      this.#update();
    }
    get size() {
      return this.#pairs.length;
    }
    get(name) {
      return this.#pairs.find(([key]) => key === name)?.[1] ?? null;
    }
    getAll(name) {
      return this.#pairs.filter(([key]) => key === name).map(([, value]) => value);
    }
    has(name) {
      return this.#pairs.some(([key]) => key === name);
    }
    set(name, value) {
      const index = this.#pairs.findIndex(([key]) => key === name);
      this.#pairs = this.#pairs.filter(([key]) => key !== name);
      this.#pairs.splice(index < 0 ? this.#pairs.length : index, 0, [String(name), String(value)]);
      this.#update();
    }
    forEach(callback) {
      for (const [name, value] of this.#pairs) callback(value, name, this);
    }
    keys() {
      return this.#pairs.map(([name]) => name)[Symbol.iterator]();
    }
    values() {
      return this.#pairs.map(([, value]) => value)[Symbol.iterator]();
    }
    entries() {
      return this.#pairs.map((pair) => [...pair])[Symbol.iterator]();
    }
    [Symbol.iterator]() {
      return this.entries();
    }
    toString() {
      // URL §5.2: everything but alphanumerics and *-._ is percent-encoded,
      // which is more than encodeURIComponent does.
      const encode = (text) =>
        encodeURIComponent(text)
          .replace(/[!'()~]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)
          .replace(/%20/g, "+");
      return this.#pairs.map(([name, value]) => `${encode(name)}=${encode(value)}`).join("&");
    }
  }

  // The URL class (URL Standard §6.1). Parsing and serializing are the
  // engine's: a URL here is its serialization, taken apart again when a
  // part is asked for, and put together and parsed again when one is set.
  const SPECIAL_SCHEMES = new Set(["http:", "https:", "ws:", "wss:", "ftp:", "file:"]);
  // The parts of a serialized URL.
  const splitUrl = (href) => {
    const [, protocol, authority, pathname, query, fragment] =
      /^([a-z][a-z0-9+.-]*:)(?:\/\/([^/?#]*))?([^?#]*)(?:\?([^#]*))?(?:#(.*))?$/is.exec(href);
    const parts = { protocol, username: "", password: "", hostname: null, port: "", pathname, query: query ?? null, fragment: fragment ?? null };
    if (authority !== undefined) {
      const at = authority.lastIndexOf("@");
      if (at >= 0) [parts.username, parts.password = ""] = authority.slice(0, at).split(":");
      const host = authority.slice(at + 1);
      const colon = /:(\d*)$/.exec(host);
      parts.hostname = colon ? host.slice(0, colon.index) : host;
      parts.port = colon ? colon[1] : "";
    }
    return parts;
  };
  const joinUrl = (parts) => {
    let href = parts.protocol;
    if (parts.hostname !== null) {
      href += "//";
      if (parts.username !== "" || parts.password !== "") {
        href += parts.username + (parts.password === "" ? "" : `:${parts.password}`) + "@";
      }
      href += parts.hostname + (parts.port === "" ? "" : `:${parts.port}`);
    }
    href += parts.pathname;
    if (parts.query !== null) href += `?${parts.query}`;
    if (parts.fragment !== null) href += `#${parts.fragment}`;
    return href;
  };
  // The userinfo percent-encode set (URL Standard §1.3).
  const encodeUserinfo = (text) =>
    text.replace(/[\0-\x20"#<>?`{}/:;=@[\\\]^|\x7f-\u{10ffff}]/gu, (c) =>
      c.isWellFormed() ? encodeURIComponent(c) : "%EF%BF%BD",
    );
  class URL {
    #href;
    #parts = null;
    #params = null;
    constructor(input, base) {
      if (arguments.length === 0) throw new TypeError("Failed to construct 'URL': 1 argument required, but only 0 present.");
      const href = call("url", String(input), base === undefined ? null : String(base));
      if (href === null) throw new TypeError(`Failed to construct 'URL': Invalid URL`);
      this.#href = href;
    }
    static canParse(input, base) {
      return call("url", String(input), base === undefined ? null : String(base)) !== null;
    }
    static parse(input, base) {
      return URL.canParse(input, base) ? new URL(input, base) : null;
    }
    get #split() {
      return (this.#parts ??= splitUrl(this.#href));
    }
    // Takes a new serialization, if the changed parts make a URL.
    #change(changes, allowed = () => true) {
      const href = call("url", joinUrl({ ...this.#split, ...changes }), null);
      if (href === null || !allowed(splitUrl(href))) return;
      this.#href = href;
      this.#parts = null;
    }
    #changed() {
      if (this.#params) adoptParams(this.#params, this.#split.query ?? "");
    }
    get href() {
      return this.#href;
    }
    set href(value) {
      const href = call("url", String(value), null);
      if (href === null) throw new TypeError("Failed to set the 'href' property on 'URL': Invalid URL");
      this.#href = href;
      this.#parts = null;
      this.#changed();
    }
    get origin() {
      const { protocol, hostname, port, pathname } = this.#split;
      if (protocol === "blob:") {
        const inner = call("url", pathname, null);
        return inner !== null && /^https?:/.test(inner) ? new URL(inner).origin : "null";
      }
      if (!SPECIAL_SCHEMES.has(protocol) || protocol === "file:") return "null";
      return `${protocol}//${hostname}${port === "" ? "" : `:${port}`}`;
    }
    get protocol() {
      return this.#split.protocol;
    }
    set protocol(value) {
      const scheme = `${String(value).replace(/:.*$/s, "")}:`.toLowerCase();
      if (!/^[a-z][a-z0-9+.-]*:$/.test(scheme)) return;
      // A special scheme stays special. (Chromium lets another scheme become
      // special, which the standard does not.)
      if (SPECIAL_SCHEMES.has(this.#split.protocol) && !SPECIAL_SCHEMES.has(scheme)) return;
      this.#change({ protocol: scheme }, (parts) => parts.protocol === scheme);
    }
    get #hasHost() {
      const { hostname, protocol } = this.#split;
      return hostname !== null && hostname !== "" && protocol !== "file:";
    }
    get username() {
      return this.#split.username;
    }
    set username(value) {
      if (this.#hasHost) this.#change({ username: encodeUserinfo(String(value)) });
    }
    get password() {
      return this.#split.password;
    }
    set password(value) {
      if (this.#hasHost) this.#change({ password: encodeUserinfo(String(value)) });
    }
    get host() {
      const { hostname, port } = this.#split;
      return hostname === null ? "" : hostname + (port === "" ? "" : `:${port}`);
    }
    set host(value) {
      if (this.#split.hostname === null) return;
      // The host ends where the path, the query or the fragment would start.
      const special = SPECIAL_SCHEMES.has(this.#split.protocol);
      const host = String(value).split(special ? /[/?#\\]/ : /[/?#]/)[0];
      const colon = /:(\d*)$/.exec(host);
      const hostname = colon ? host.slice(0, colon.index) : host;
      if (hostname === "" && special) return;
      this.#change(colon && colon[1] !== "" ? { hostname, port: colon[1] } : { hostname });
    }
    get hostname() {
      return this.#split.hostname ?? "";
    }
    set hostname(value) {
      if (this.#split.hostname === null) return;
      const special = SPECIAL_SCHEMES.has(this.#split.protocol);
      const hostname = String(value).split(special ? /[/?#\\]/ : /[/?#]/)[0];
      // A port is not part of it.
      if ((hostname === "" && special) || /:/.test(hostname.replace(/\[.*\]/, ""))) return;
      this.#change({ hostname });
    }
    get port() {
      return this.#split.port;
    }
    set port(value) {
      if (!this.#hasHost) return;
      const text = String(value);
      if (text === "") return this.#change({ port: "" });
      // The digits it starts with are the port.
      const digits = /^\d+/.exec(text)?.[0];
      if (digits !== undefined) this.#change({ port: digits });
    }
    get pathname() {
      return this.#split.pathname;
    }
    set pathname(value) {
      // An opaque path, as in mailto:, cannot be set.
      const { hostname, pathname, protocol } = this.#split;
      if (hostname === null && !pathname.startsWith("/")) return;
      let path = String(value).replace(/[?#]/g, encodeURIComponent);
      const special = SPECIAL_SCHEMES.has(protocol);
      if (!/^[/\\]/.test(path) && (special || hostname !== null) && !(path === "" && !special)) path = `/${path}`;
      this.#change({ pathname: path });
    }
    get search() {
      const { query } = this.#split;
      return query === null || query === "" ? "" : `?${query}`;
    }
    set search(value) {
      // Chromium leaves no "?" behind when what is set is only that.
      const query = String(value).replace(/^\?/, "").replace(/#/g, "%23");
      this.#change({ query: query === "" ? null : query });
      this.#changed();
    }
    get searchParams() {
      if (!this.#params) {
        this.#params = new URLSearchParams(this.#split.query ?? "");
        // URL Standard §5.2 "update": the query is what the list serializes to.
        paramsOwners.set(this.#params, (serialized) => {
          this.#change({ query: serialized === "" ? null : serialized });
        });
      }
      return this.#params;
    }
    get hash() {
      const { fragment } = this.#split;
      return fragment === null || fragment === "" ? "" : `#${fragment}`;
    }
    set hash(value) {
      const text = String(value);
      this.#change({ fragment: text === "" ? null : text.replace(/^#/, "") });
    }
    toString() {
      return this.#href;
    }
    toJSON() {
      return this.#href;
    }
  }

  // ---- The global object ----

  const internals = { readyState: "loading" };
  const windowTarget = new EventTarget();
  const document = wrap(0);
  Object.defineProperty(Document.prototype, Symbol.toStringTag, { configurable: true, value: "HTMLDocument" });

  // ---- Location and History (HTML §7.2.4, §7.2.5) ----
  //
  // The session history belongs to the engine. Navigating to a fragment and
  // pushState take effect at once; everything else happens when the event
  // loop gets to it.

  // Few documents read their own address, and parsing it is not free.
  let address = null;
  // `history.state`, once it has been read: { value }.
  let historyState = null;
  const here = () => (address ??= new URL(call("location")));
  const forget = () => {
    address = null;
    historyState = null;
  };
  // Navigates this context (HTML §7.4.2.2).
  const go = (reference, replace = false) => {
    call("navigate", String(reference), replace);
    forget();
  };
  class Location {
    get href() {
      return call("location");
    }
    set href(value) {
      go(value);
    }
    get origin() {
      return here().origin;
    }
    get protocol() {
      return here().protocol;
    }
    set protocol(value) {
      go(`${String(value).replace(/:.*$/s, "")}://${this.host}${this.pathname}${this.search}${this.hash}`);
    }
    get host() {
      return here().host;
    }
    set host(value) {
      go(`${this.protocol}//${value}${this.pathname}${this.search}${this.hash}`);
    }
    get hostname() {
      return here().hostname;
    }
    set hostname(value) {
      go(`${this.protocol}//${value}${this.port && `:${this.port}`}${this.pathname}${this.search}${this.hash}`);
    }
    get port() {
      return here().port;
    }
    set port(value) {
      go(`${this.protocol}//${this.hostname}:${value}${this.pathname}${this.search}${this.hash}`);
    }
    get pathname() {
      return here().pathname;
    }
    set pathname(value) {
      go(`${this.origin}/${String(value).replace(/^\//, "").replace(/[?#]/g, encodeURIComponent)}${this.search}${this.hash}`);
    }
    get search() {
      return here().search;
    }
    set search(value) {
      const query = String(value).replace(/^\?/, "").replace(/#/g, "%23");
      go(`${this.origin}${this.pathname}${query && `?${query}`}${this.hash}`);
    }
    get hash() {
      return here().hash;
    }
    set hash(value) {
      const target = call("resolve", `${this.href.split("#")[0]}#${String(value).replace(/^#/, "")}`);
      // Setting the fragment the document is at already does nothing.
      if (target !== this.href) go(target);
    }
    assign(url) {
      go(url);
    }
    replace(url) {
      go(url, true);
    }
    reload() {
      call("go", 0);
    }
    toString() {
      return this.href;
    }
  }
  const locationObject = new Location();
  const location = () => locationObject;
  Object.defineProperty(globalThis, "location", { configurable: true, enumerable: true, get: location, set: go });

  // HTML §2.7: preserve cycles and aliases within one structured clone.
  // Unlike history state, the copy stays in the same realm.
  function structuredClone(value, options) {
    if (!arguments.length) throw new TypeError("Expected a value");
    const fail = () => { throw new DOMException("Value cannot be cloned", "DataCloneError"); };
    const transfers = new Set();
    for (const buffer of options?.transfer ?? []) {
      if (!(buffer instanceof ArrayBuffer) || buffer.detached || transfers.has(buffer) ||
          typeof ArrayBuffer.prototype.transfer !== "function") fail();
      transfers.add(buffer);
    }
    const seen = new Map();
    const copy = (item) => {
      if (typeof item === "function" || typeof item === "symbol") fail();
      if (item === null || typeof item !== "object") return item;
      if (seen.has(item)) return seen.get(item);
      let result;
      if (item instanceof ArrayBuffer) {
        if (item.detached) fail();
        result = item.slice(0);
      } else if (ArrayBuffer.isView(item)) {
        const buffer = copy(item.buffer);
        if (item instanceof DataView) {
          result = new DataView(buffer, item.byteOffset, item.byteLength);
        } else {
          const type = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), Symbol.toStringTag).get.call(item);
          result = new globalThis[type](buffer, item.byteOffset, item.length);
        }
      } else if (item instanceof Date) {
        result = new Date(item.getTime());
      } else if (item instanceof RegExp) {
        result = new RegExp(item.source, item.flags);
      } else if (item instanceof Map) {
        result = new Map();
        seen.set(item, result);
        for (const [key, entry] of item) result.set(copy(key), copy(entry));
      } else if (item instanceof Set) {
        result = new Set();
        seen.set(item, result);
        for (const entry of item) result.add(copy(entry));
      } else if (item instanceof Error) {
        const type = [TypeError, RangeError, ReferenceError, SyntaxError, URIError, EvalError].find((t) => t.name === item.name) ?? Error;
        result = new type(item.message);
        seen.set(item, result);
        if (Object.hasOwn(item, "cause")) Object.defineProperty(result, "cause", {
          value: copy(item.cause), writable: true, configurable: true,
        });
        result.stack = item.stack;
      } else {
        if (item instanceof EventTarget || item instanceof Event || item === globalThis) fail();
        if (Array.isArray(item)) result = new Array(item.length);
        else if (Object.prototype.toString.call(item) === "[object Object]") result = {};
        else fail();
        seen.set(item, result);
        for (const key of Object.keys(item)) {
          Object.defineProperty(result, key, {
            value: copy(item[key]), writable: true, enumerable: true, configurable: true,
          });
        }
      }
      seen.set(item, result);
      return result;
    };
    // A getter or a nested uncloneable value may throw. Only detach on success.
    const result = copy(value);
    for (const buffer of transfers) if (buffer.detached) fail();
    for (const buffer of transfers) ArrayBuffer.prototype.transfer.call(buffer, 0);
    return result;
  }

  // HTML §8.1.4: reporting an exception fires a cancelable error event.
  let reporting = false;
  // Whether this realm is the global scope of a worker (`becomeWorker`).
  let inWorker = false;
  function reportError(error) {
    if (!arguments.length) throw new TypeError("Expected an error");
    let message = "Uncaught";
    try { message += " " + String(error); } catch {}
    if (!reporting) {
      reporting = true;
      try {
        // JSC gives errors their creation site. For a thrown primitive use
        // the first located frame of the caller (the prelude has no URL).
        const init = { message, error, cancelable: true };
        try {
          const stack = error instanceof Error ? error.stack : new Error().stack;
          const site = /@(.+):(\d+):(\d+)$/m.exec(stack);
          if (site) [init.filename, init.lineno, init.colno] = site.slice(1);
        } catch {}
        const event = new (interfaceOf("ErrorEvent"))("error", init);
        event.isTrusted = true;
        if (!windowTarget.dispatchEvent(event)) return;
        // HTML §10.2.5: what nothing in a worker handles is reported at the
        // Worker object of its owner.
        if (inWorker) return call("workerSay", false, JSON.stringify({ message, filename: init.filename, lineno: init.lineno, colno: init.colno }));
      } finally {
        reporting = false;
      }
    }
    call("log", "error", message);
  }
  Object.assign(globalThis, { structuredClone, reportError });

  // What pushState stores has to outlive the document, and what is posted
  // to a worker has to reach another realm, so both are kept as text: JSON,
  // with ["tag", ...] for what JSON cannot say. Functions, symbols and nodes
  // cannot be stored, as the structured clone algorithm has it; a cycle
  // cannot either, and objects of classes other than the ones below come
  // back as plain objects, which is less than it does.
  const serializeState = (state) => {
    if (state === null) return null;
    const open = new Set();
    const refuse = (value) => {
      throw new DOMException(`${typeof value === "symbol" ? "A symbol" : String(value)} could not be cloned.`, "DataCloneError");
    };
    const encode = (value) => {
      switch (typeof value) {
        case "undefined":
          return ["u"];
        case "boolean":
        case "string":
          return value;
        case "number":
          return Number.isFinite(value) && !Object.is(value, -0) ? value : ["n", Object.is(value, -0) ? "-0" : String(value)];
        case "bigint":
          return ["b", String(value)];
        case "function":
        case "symbol":
          return refuse(value);
      }
      if (value === null) return null;
      if (value instanceof Node || open.has(value)) return refuse(value);
      open.add(value);
      let encoded;
      if (value instanceof Date) encoded = ["d", value.getTime()];
      else if (value instanceof RegExp) encoded = ["r", [value.source, value.flags]];
      else if (value instanceof ArrayBuffer) encoded = ["B", Array.from(new Uint8Array(value))];
      else if (ArrayBuffer.isView(value)) {
        const bytes = new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
        encoded = ["v", [value.constructor.name, Array.from(bytes)]];
      } else if (value instanceof Error) encoded = ["e", [value.name, value.message, value.stack]];
      else if (Array.isArray(value)) encoded = ["a", Array.from(value, encode)];
      else if (value instanceof Map) encoded = ["m", [...value].map(([key, item]) => [encode(key), encode(item)])];
      else if (value instanceof Set) encoded = ["s", [...value].map(encode)];
      else encoded = ["o", Object.keys(value).map((key) => [key, encode(value[key])])];
      open.delete(value);
      return encoded;
    };
    return JSON.stringify(encode(state));
  };
  const deserializeState = (text) => {
    if (text === null) return null;
    const decode = (encoded) => {
      if (!Array.isArray(encoded)) return encoded;
      const [tag, content] = encoded;
      switch (tag) {
        case "u":
          return undefined;
        case "n":
          return Number(content);
        case "b":
          return BigInt(content);
        case "d":
          return new Date(content);
        case "r":
          return new RegExp(content[0], content[1]);
        case "B":
          return new Uint8Array(content).buffer;
        case "v": {
          const View = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array, DataView }[content[0]] ?? Uint8Array;
          const { buffer } = new Uint8Array(content[1]);
          return View === DataView ? new DataView(buffer) : new View(buffer);
        }
        case "e": {
          const Type = { EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError }[content[0]] ?? Error;
          const error = new Type(content[1]);
          if (content[2] !== undefined) error.stack = content[2];
          return error;
        }
        case "a":
          return content.map(decode);
        case "m":
          return new Map(content.map(([key, item]) => [decode(key), decode(item)]));
        case "s":
          return new Set(content.map(decode));
        default:
          return Object.fromEntries(content.map(([key, item]) => [key, decode(item)]));
      }
    };
    return decode(JSON.parse(text));
  };
  const setState = (state, url, replace) => {
    // Like Chromium, an empty URL is no URL: the fragment stays too.
    call("setState", serializeState(state), url === undefined || url === null || String(url) === "" ? null : String(url), replace);
    forget();
  };
  class History {
    get length() {
      return call("historyLength");
    }
    get state() {
      return (historyState ??= { value: deserializeState(call("historyState")) }).value;
    }
    get scrollRestoration() {
      return call("manualScroll") ? "manual" : "auto";
    }
    set scrollRestoration(value) {
      if (value === "auto" || value === "manual") call("manualScroll", value === "manual");
    }
    pushState(state, unused, url) {
      setState(state, url, false);
    }
    replaceState(state, unused, url) {
      setState(state, url, true);
    }
    back() {
      call("go", -1);
    }
    forward() {
      call("go", 1);
    }
    go(delta = 0) {
      call("go", Math.trunc(Number(delta)) || 0);
    }
  }
  // ---- Observers of the layout ----
  //
  // The engine asks for a check (`__kasumi.checkObservers`) when a document
  // with observed targets has changed; a document without them is not laid
  // out for this. `watching` tells it whether one kind of observer has
  // targets; saying so again asks for a check, as there is a new target.
  const watched = new Set();
  const watching = (kind, on) => {
    if (on) watched.add(kind);
    else watched.delete(kind);
    call("observing", watched.size > 0);
  };

  // ---- IntersectionObserver ----
  //
  // Made when a script first names it.
  let intersectionApi = null;
  const intersections = () => (intersectionApi ??= makeIntersections());
  const makeIntersections = () => {
    // The observers with targets, in the order they began to observe.
    const observing = [];
    const NOTHING = [0, 0, 0, 0];
    const CHECK = Symbol("check");
    const NOTIFY = Symbol("notify");
    class IntersectionObserverEntry {
      constructor(init) {
        Object.assign(this, init);
      }
    }
    class IntersectionObserver {
      #callback;
      #root;
      #margins;
      #thresholds;
      // What each target was last reported as: [threshold index, isIntersecting].
      #targets = new Map();
      #records = [];
      constructor(callback, options = {}) {
        if (typeof callback !== "function") throw new TypeError("Failed to construct 'IntersectionObserver': parameter 1 is not of type 'Function'.");
        const root = options.root ?? null;
        if (root !== null && !(root instanceof Element) && !(root instanceof Document)) {
          throw new TypeError("Failed to construct 'IntersectionObserver': member root is not of type '(Document or Element)'.");
        }
        // Top, right, bottom and left, as the margin shorthand spreads them.
        const parts = String(options.rootMargin ?? "0px").trim().split(/\s+/).map((part) => /^(-?(?:\d+\.?\d*|\.\d+))(px|%)$/.exec(part));
        if (parts.length > 4 || parts.includes(null)) {
          throw new DOMException("Failed to construct 'IntersectionObserver': rootMargin must be specified in pixels or percent.", "SyntaxError");
        }
        const margins = parts.map(([, amount, unit]) => [Number(amount), unit]);
        const threshold = options.threshold ?? 0;
        const thresholds = (Array.isArray(threshold) ? threshold : [threshold]).map((value) => (typeof value === "number" ? value : NaN));
        if (thresholds.some(Number.isNaN)) throw new TypeError("Failed to construct 'IntersectionObserver': The provided double value is non-finite.");
        if (thresholds.some((value) => value < 0 || value > 1)) throw new RangeError("Failed to construct 'IntersectionObserver': Threshold values must be numbers between 0 and 1");
        this.#callback = callback;
        this.#root = root;
        this.#margins = [margins[0], margins[1] ?? margins[0], margins[2] ?? margins[0], margins[3] ?? margins[1] ?? margins[0]];
        this.#thresholds = thresholds.length === 0 ? [0] : thresholds.sort((a, b) => a - b);
      }
      get root() {
        return this.#root;
      }
      get rootMargin() {
        return this.#margins.map(([amount, unit]) => `${amount}${unit}`).join(" ");
      }
      get thresholds() {
        return [...this.#thresholds];
      }
      observe(target) {
        if (!(target instanceof Element)) throw new TypeError("Failed to execute 'observe' on 'IntersectionObserver': parameter 1 is not of type 'Element'.");
        if (this.#targets.has(target)) return;
        this.#targets.set(target, null);
        if (!observing.includes(this)) observing.push(this);
        // A new target is reported whether the document changes or not.
        watching("intersection", true);
      }
      unobserve(target) {
        if (!(target instanceof Element)) throw new TypeError("Failed to execute 'unobserve' on 'IntersectionObserver': parameter 1 is not of type 'Element'.");
        this.#targets.delete(target);
        if (this.#targets.size === 0) this.#stop();
      }
      disconnect() {
        this.#targets.clear();
        this.#records = [];
        this.#stop();
      }
      takeRecords() {
        return this.#records.splice(0);
      }
      #stop() {
        if (observing.includes(this)) observing.splice(observing.indexOf(this), 1);
        if (observing.length === 0) watching("intersection", false);
      }
      // The root intersection rectangle: the viewport or the box of the
      // root, grown by the margins. Clipping by `overflow` is not looked at.
      #rootBox(target) {
        const root = this.#root instanceof Element ? this.#root : null;
        if (root && (root === target || !root.contains(target))) return null;
        const box = root ? boxOf(root) : [0, 0, VIEWPORT_WIDTH, VIEWPORT_HEIGHT];
        if (!box) return null;
        const [top, right, bottom, left] = this.#margins.map(([amount, unit], side) => (unit === "px" ? amount : (amount / 100) * box[side % 2 === 0 ? 3 : 2]));
        // Chromium snaps the edges to whole pixels.
        const [x, y] = [Math.round(box[0] - left), Math.round(box[1] - top)];
        return [x, y, Math.round(box[0] + box[2] + right) - x, Math.round(box[1] + box[3] + bottom) - y];
      }
      // Queues an entry for each target whose state has changed.
      [CHECK]() {
        for (const [target, before] of this.#targets) {
          const bounds = target.isConnected ? boxOf(target) : null;
          const root = bounds && this.#rootBox(target);
          let [intersection, ratio, index] = [NOTHING, 0, 0];
          if (root) {
            const [left, top] = [Math.max(bounds[0], root[0]), Math.max(bounds[1], root[1])];
            const right = Math.min(bounds[0] + bounds[2], root[0] + root[2]);
            const bottom = Math.min(bounds[1] + bounds[3], root[1] + root[3]);
            // Touching edges count, so that a box without an area can intersect.
            if (right >= left && bottom >= top) {
              intersection = [left, top, right - left, bottom - top];
              const area = bounds[2] * bounds[3];
              ratio = area > 0 ? (intersection[2] * intersection[3]) / area : 1;
              index = this.#thresholds.filter((threshold) => threshold <= ratio).length;
            }
          }
          // Like Chromium: below the lowest threshold it does not intersect.
          const isIntersecting = index > 0;
          if (before && before[0] === index && before[1] === isIntersecting) continue;
          this.#targets.set(target, [index, isIntersecting]);
          this.#records.push(
            new IntersectionObserverEntry({
              time: performance.now(),
              rootBounds: domRect(root ?? NOTHING),
              boundingClientRect: domRect(root ? bounds : NOTHING),
              intersectionRect: domRect(intersection),
              isIntersecting,
              intersectionRatio: ratio,
              target,
            }),
          );
        }
      }
      [NOTIFY]() {
        const records = this.takeRecords();
        if (records.length > 0) this.#callback.call(this, records, this);
      }
    }
    const check = () => {
      for (const observer of [...observing]) observer[CHECK]();
      for (const observer of [...observing]) {
        try {
          observer[NOTIFY]();
        } catch (error) {
          console.error(error?.stack ? `${error}\n${error.stack}` : String(error));
        }
      }
    };
    return { IntersectionObserver, IntersectionObserverEntry, check };
  };

  // ---- Canvas 2D (HTML §4.12.5.1) ----
  //
  // A context that draws nothing (docs/features.md, "Canvas 2D"): an app
  // that paints its content gives up when there is no context, and what it
  // paints is not in the accessibility tree anyway. The context keeps its
  // state, so that what a script sets reads back, and measures text with
  // the widths the layout uses. Pixels read back are transparent black.
  // Made when a script first asks for a context or names an interface.
  let canvasApi = null;
  const canvases = () => (canvasApi ??= makeCanvas());
  const makeCanvas = () => {
    const KEY = Symbol("made by the engine");
    const illegal = (key) => {
      if (key !== KEY) throw new TypeError("Illegal constructor");
    };
    const named = (type, name) => Object.defineProperty(type.prototype, Symbol.toStringTag, { configurable: true, value: name });
    // What a path takes: accepted and dropped, as nothing is drawn.
    const PATH = ["closePath", "moveTo", "lineTo", "bezierCurveTo", "quadraticCurveTo", "arc", "arcTo", "ellipse", "rect", "roundRect"];
    const DRAWING = [
      "clearRect", "fillRect", "strokeRect", "beginPath", "fill", "stroke", "clip", "fillText", "strokeText",
      "drawImage", "putImageData", "drawFocusIfNeeded",
    ];
    const nothing = (type, names) => {
      for (const name of names) Object.defineProperty(type.prototype, name, { configurable: true, writable: true, value() {} });
    };

    class Path2D {
      constructor() {}
      addPath() {}
    }
    nothing(Path2D, PATH);
    class CanvasGradient {
      constructor(key) {
        illegal(key);
      }
      addColorStop(offset) {
        offset = Number(offset);
        if (!(offset >= 0 && offset <= 1)) throw new DOMException(`Failed to execute 'addColorStop' on 'CanvasGradient': The provided value (${offset}) is outside the range (0.0, 1.0).`, "IndexSizeError");
      }
    }
    class CanvasPattern {
      constructor(key) {
        illegal(key);
      }
      setTransform() {}
    }
    class TextMetrics {
      constructor(key, metrics) {
        illegal(key);
        Object.assign(this, metrics);
      }
    }
    class ImageData {
      constructor(first, second, third) {
        const given = first instanceof Uint8ClampedArray;
        const [width, height] = given ? [second >>> 0, third === undefined ? first.length / 4 / (second >>> 0) : third >>> 0] : [first >>> 0, second >>> 0];
        if (!width || !height) throw new DOMException("Failed to construct 'ImageData': The source width or height is zero or not a number.", "IndexSizeError");
        const data = given ? first : new Uint8ClampedArray(width * height * 4);
        Object.defineProperties(this, {
          width: { enumerable: true, value: width },
          height: { enumerable: true, value: height },
          data: { enumerable: true, value: data },
          colorSpace: { enumerable: true, value: "srgb" },
        });
      }
    }

    const DEFAULTS = {
      fillStyle: "#000000", strokeStyle: "#000000", lineWidth: 1, lineCap: "butt", lineJoin: "miter", miterLimit: 10,
      lineDashOffset: 0, font: "10px sans-serif", textAlign: "start", textBaseline: "alphabetic", direction: "inherit",
      globalAlpha: 1, globalCompositeOperation: "source-over", shadowBlur: 0, shadowColor: "rgba(0, 0, 0, 0)",
      shadowOffsetX: 0, shadowOffsetY: 0, imageSmoothingEnabled: true, imageSmoothingQuality: "low", filter: "none",
      letterSpacing: "0px", wordSpacing: "0px", fontKerning: "auto", fontStretch: "normal", fontVariantCaps: "normal",
      textRendering: "auto",
    };
    const fresh = () => ({ ...DEFAULTS, dash: [], matrix: [1, 0, 0, 1, 0, 0] });
    // HTML §4.12.5.1.3 and the following: a value that is not allowed is
    // ignored. Colors are kept as written (only hexadecimal ones are put in
    // lower case), not parsed and serialized as Chromium does.
    const number = (allowed) => (value) => (typeof value !== "symbol" && Number.isFinite(Number(value)) && allowed(Number(value)) ? Number(value) : undefined);
    const keyword = (...words) => (value) => (words.includes(value) ? value : undefined);
    const text = (value) => (typeof value === "string" ? value : undefined);
    const color = (value) => (typeof value !== "string" ? undefined : /^#[0-9a-f]+$/i.test(value) ? value.toLowerCase() : value);
    const style = (value) => (value instanceof CanvasGradient || value instanceof CanvasPattern ? value : color(value));
    // The size, weight and kind of family of a font, or null if there is no size.
    const fontOf = (value) => {
      const parts = /^(.*?)(\d*\.?\d+)(px|pt)(?:\/\S+)?\s+(.+)$/.exec(String(value).trim());
      if (!parts) return null;
      const family = parts[4].toLowerCase();
      return {
        size: Number(parts[2]) * (parts[3] === "pt" ? 4 / 3 : 1),
        bold: /\b(bold|bolder|[6-9]00)\b/.test(parts[1]),
        monospace: /mono|courier|consolas/.test(family),
        serif: /(^|[^-])serif|times|georgia/.test(family),
      };
    };
    const ACCEPTS = {
      fillStyle: style, strokeStyle: style,
      lineWidth: number((value) => value > 0), miterLimit: number((value) => value > 0),
      lineCap: keyword("butt", "round", "square"), lineJoin: keyword("round", "bevel", "miter"),
      lineDashOffset: number(() => true), shadowOffsetX: number(() => true), shadowOffsetY: number(() => true),
      shadowBlur: number((value) => value >= 0), globalAlpha: number((value) => value >= 0 && value <= 1),
      font: (value) => (typeof value === "string" && fontOf(value) ? value : undefined),
      textAlign: keyword("start", "end", "left", "right", "center"),
      textBaseline: keyword("top", "hanging", "middle", "alphabetic", "ideographic", "bottom"),
      direction: keyword("ltr", "rtl", "inherit"),
      globalCompositeOperation: text, shadowColor: color, filter: text,
      imageSmoothingEnabled: (value) => Boolean(value), imageSmoothingQuality: keyword("low", "medium", "high"),
      letterSpacing: text, wordSpacing: text, fontKerning: keyword("auto", "normal", "none"), fontStretch: text,
      fontVariantCaps: text, textRendering: keyword("auto", "optimizeSpeed", "optimizeLegibility", "geometricPrecision"),
    };

    // For each context: its canvas, the drawing state and the saved states.
    const contexts = new WeakMap();
    const of = (context) => {
      const made = contexts.get(context);
      if (!made) throw new TypeError("Illegal invocation");
      return made;
    };
    // HTML §4.12.5.1.5: the matrix [a, b, c, d, e, f] times another.
    const multiply = ([a, b, c, d, e, f], [a2, b2, c2, d2, e2, f2]) => [
      a * a2 + c * b2, b * a2 + d * b2, a * c2 + c * d2, b * c2 + d * d2, a * e2 + c * f2 + e, b * e2 + d * f2 + f,
    ];
    const numbers = (values) => values.map(Number);
    const sized = (width, height, method) => {
      [width, height] = [Math.abs(Math.trunc(Number(width))), Math.abs(Math.trunc(Number(height)))];
      if (!width || !height) throw new DOMException(`Failed to execute '${method}' on 'CanvasRenderingContext2D': The source ${width ? "height" : "width"} is 0.`, "IndexSizeError");
      return new ImageData(width, height);
    };
    class CanvasRenderingContext2D {
      constructor(key, canvas) {
        illegal(key);
        contexts.set(this, { canvas, state: fresh(), saved: [] });
      }
      get canvas() {
        return of(this).canvas;
      }
      getContextAttributes() {
        return { alpha: true, colorSpace: "srgb", desynchronized: false, willReadFrequently: false };
      }
      save() {
        const made = of(this);
        made.saved.push({ ...made.state, dash: [...made.state.dash], matrix: [...made.state.matrix] });
      }
      restore() {
        const made = of(this);
        if (made.saved.length > 0) made.state = made.saved.pop();
      }
      reset() {
        const made = of(this);
        [made.state, made.saved] = [fresh(), []];
      }
      isContextLost() {
        return false;
      }
      getLineDash() {
        return [...of(this).state.dash];
      }
      setLineDash(segments) {
        const dash = numbers([...segments]);
        if (dash.some((value) => !Number.isFinite(value) || value < 0)) return;
        of(this).state.dash = dash.length % 2 ? [...dash, ...dash] : dash;
      }
      // Chromium gives a DOMMatrix; here it is an object with its six numbers.
      getTransform() {
        const [a, b, c, d, e, f] = of(this).state.matrix;
        return { a, b, c, d, e, f, is2D: true, isIdentity: a === 1 && b === 0 && c === 0 && d === 1 && e === 0 && f === 0 };
      }
      setTransform(a, b, c, d, e, f) {
        const state = of(this).state;
        if (a === undefined) state.matrix = [1, 0, 0, 1, 0, 0];
        else if (typeof a === "object" && a !== null) state.matrix = numbers([a.a ?? 1, a.b ?? 0, a.c ?? 0, a.d ?? 1, a.e ?? 0, a.f ?? 0]);
        else if (numbers([a, b, c, d, e, f]).every(Number.isFinite)) state.matrix = numbers([a, b, c, d, e, f]);
      }
      resetTransform() {
        of(this).state.matrix = [1, 0, 0, 1, 0, 0];
      }
      transform(...values) {
        const state = of(this).state;
        if (values.length >= 6 && numbers(values).every(Number.isFinite)) state.matrix = multiply(state.matrix, numbers(values.slice(0, 6)));
      }
      translate(x, y) {
        this.transform(1, 0, 0, 1, x, y);
      }
      scale(x, y) {
        this.transform(x, 0, 0, y, 0, 0);
      }
      rotate(angle) {
        this.transform(Math.cos(angle), Math.sin(angle), -Math.sin(angle), Math.cos(angle), 0, 0);
      }
      // The width is what the layout would give the text in this font; the
      // other metrics follow from the font size.
      measureText(text) {
        const font = fontOf(of(this).state.font);
        const width = call("textWidth", String(text), font.size, font.bold, font.serif, font.monospace);
        return new TextMetrics(KEY, {
          width,
          actualBoundingBoxLeft: 0,
          actualBoundingBoxRight: width,
          actualBoundingBoxAscent: font.size * 0.72,
          actualBoundingBoxDescent: font.size * 0.2,
          fontBoundingBoxAscent: font.size * 0.9,
          fontBoundingBoxDescent: font.size * 0.22,
          emHeightAscent: font.size * 0.8,
          emHeightDescent: font.size * 0.2,
          hangingBaseline: font.size * 0.72,
          alphabeticBaseline: 0,
          ideographicBaseline: -font.size * 0.22,
        });
      }
      createLinearGradient() {
        return new CanvasGradient(KEY);
      }
      createRadialGradient() {
        return new CanvasGradient(KEY);
      }
      createConicGradient() {
        return new CanvasGradient(KEY);
      }
      createPattern() {
        return new CanvasPattern(KEY);
      }
      createImageData(width, height) {
        if (width instanceof ImageData) return new ImageData(width.width, width.height);
        return sized(width, height, "createImageData");
      }
      // Nothing was drawn: every pixel is transparent black.
      getImageData(x, y, width, height) {
        return sized(width, height, "getImageData");
      }
      // No path is kept, so no point is in one.
      isPointInPath() {
        return false;
      }
      isPointInStroke() {
        return false;
      }
    }
    nothing(CanvasRenderingContext2D, [...PATH, ...DRAWING]);
    for (const name of Object.keys(DEFAULTS)) {
      Object.defineProperty(CanvasRenderingContext2D.prototype, name, {
        configurable: true,
        enumerable: true,
        get() {
          return of(this).state[name];
        },
        set(value) {
          const accepted = ACCEPTS[name](value);
          if (accepted !== undefined) of(this).state[name] = accepted;
        },
      });
    }
    for (const [type, name] of [[CanvasRenderingContext2D, "CanvasRenderingContext2D"], [Path2D, "Path2D"], [CanvasGradient, "CanvasGradient"], [CanvasPattern, "CanvasPattern"], [TextMetrics, "TextMetrics"], [ImageData, "ImageData"]]) named(type, name);

    // HTML §4.12.5 "getContext": the context of a canvas, made once. Only
    // "2d" exists.
    const made = new WeakMap();
    const contextOf = (canvas, kind) => {
      if (kind !== "2d") return null;
      if (!made.has(canvas)) made.set(canvas, new CanvasRenderingContext2D(KEY, canvas));
      return made.get(canvas);
    };
    return { CanvasRenderingContext2D, Path2D, CanvasGradient, CanvasPattern, TextMetrics, ImageData, contextOf };
  };

  // ---- ResizeObserver (Resize Observer §2 and §3) ----
  //
  // Made when a script first names it. Checked when the engine asks, like
  // the intersections.
  let resizeApi = null;
  const resizes = () => (resizeApi ??= makeResizes());
  const makeResizes = () => {
    // The observers with targets, in the order they began to observe.
    const observing = [];
    const CHECK = Symbol("check");
    const NOTIFY = Symbol("notify");
    const BOXES = ["content-box", "border-box", "device-pixel-content-box"];
    // Inline boxes have no size of their own, except these.
    const REPLACED = ["img", "canvas", "video", "audio", "iframe", "object", "embed", "svg"];
    class ResizeObserverEntry {
      constructor(init) {
        Object.assign(this, init);
      }
    }
    const size = ([inlineSize, blockSize]) => Object.freeze([Object.freeze({ inlineSize, blockSize })]);
    // §3.3 "calculate box size": the border box, the content box, and where
    // the content box starts inside the padding box.
    const measure = (target) => {
      const box = target.isConnected ? boxOf(target) : null;
      if (!box || (resolvedStyle(target, "display") === "inline" && !REPLACED.includes(target.localName))) {
        return { border: [0, 0], content: [0, 0], start: [0, 0] };
      }
      const px = (property) => parseFloat(resolvedStyle(target, property)) || 0;
      const [left, top] = [px("padding-left"), px("padding-top")];
      const width = box[2] - left - px("padding-right") - px("border-left-width") - px("border-right-width");
      const height = box[3] - top - px("padding-bottom") - px("border-top-width") - px("border-bottom-width");
      return { border: [box[2], box[3]], content: [Math.max(0, width), Math.max(0, height)], start: [left, top] };
    };
    class ResizeObserver {
      #callback;
      // For each target: the box that is watched and its size when last told.
      #targets = new Map();
      #records = [];
      constructor(callback) {
        if (typeof callback !== "function") throw new TypeError("Failed to construct 'ResizeObserver': parameter 1 is not of type 'Function'.");
        this.#callback = callback;
      }
      observe(target, options = {}) {
        if (!(target instanceof Element)) throw new TypeError("Failed to execute 'observe' on 'ResizeObserver': parameter 1 is not of type 'Element'.");
        const box = options?.box === undefined ? "content-box" : String(options.box);
        if (!BOXES.includes(box)) {
          throw new TypeError(`Failed to execute 'observe' on 'ResizeObserver': Failed to read the 'box' property from 'ResizeObserverOptions': The provided value '${box}' is not a valid enum value of type ResizeObserverBoxOptions.`);
        }
        // Like Chromium: observing the same box again changes nothing.
        if (this.#targets.get(target)?.box === box) return;
        // A new target is told its size whatever it is, even none.
        this.#targets.set(target, { box, last: null });
        if (!observing.includes(this)) observing.push(this);
        watching("resize", true);
      }
      unobserve(target) {
        if (!(target instanceof Element)) throw new TypeError("Failed to execute 'unobserve' on 'ResizeObserver': parameter 1 is not of type 'Element'.");
        this.#targets.delete(target);
        if (this.#targets.size === 0) this.#stop();
      }
      disconnect() {
        this.#targets.clear();
        this.#records = [];
        this.#stop();
      }
      #stop() {
        if (observing.includes(this)) observing.splice(observing.indexOf(this), 1);
        if (observing.length === 0) watching("resize", false);
      }
      // §3.4.2: queues an entry for each target whose watched box has changed.
      [CHECK]() {
        for (const [target, observation] of this.#targets) {
          const { border, content, start } = measure(target);
          const watchedSize = observation.box === "border-box" ? border : content;
          const last = observation.last;
          if (last && last[0] === watchedSize[0] && last[1] === watchedSize[1]) continue;
          observation.last = watchedSize;
          const contentRect = domRect([start[0], start[1], content[0], content[1]]);
          Object.defineProperty(contentRect, Symbol.toStringTag, { configurable: true, value: "DOMRectReadOnly" });
          this.#records.push(
            new ResizeObserverEntry({
              target,
              contentRect,
              borderBoxSize: size(border),
              contentBoxSize: size(content),
              // One device pixel for each CSS pixel (docs/features.md, "@media").
              devicePixelContentBoxSize: size(content.map(Math.round)),
            }),
          );
        }
      }
      [NOTIFY]() {
        const records = this.#records.splice(0);
        if (records.length > 0) this.#callback.call(this, records, this);
      }
    }
    const check = () => {
      for (const observer of [...observing]) observer[CHECK]();
      for (const observer of [...observing]) {
        try {
          observer[NOTIFY]();
        } catch (error) {
          console.error(error?.stack ? `${error}\n${error.stack}` : String(error));
        }
      }
    };
    return { ResizeObserver, ResizeObserverEntry, check };
  };

  // ---- Ranges (DOM §5), the selection (Selection API) and traversal (DOM §6) ----
  //
  // Made when a script first asks for one of them.
  const ranges = () => (rangeApi ??= makeRanges());
  const makeRanges = () => {
    const lengthOf = (node) => (node instanceof DocumentType ? 0 : node instanceof CharacterData ? node.data.length : childrenOf(node).length);
    const indexOf = (node) => childrenOf(node.parentNode).indexOf(node);
    const rootOf = (node) => {
      while (node.parentNode) node = node.parentNode;
      return node;
    };
    const isInclusiveAncestor = (ancestor, node) => {
      for (; node; node = node.parentNode) if (node === ancestor) return true;
      return false;
    };
    // The indexes that lead from the root to the node.
    const pathOf = (node) => {
      const path = [];
      for (; node.parentNode; node = node.parentNode) path.unshift(indexOf(node));
      return path;
    };
    // DOM §5.2 the position of a boundary point relative to another, in the
    // same tree: -1 before, 0 equal, 1 after.
    const compare = (nodeA, offsetA, nodeB, offsetB) => {
      if (nodeA === nodeB) return Math.sign(offsetA - offsetB);
      const [a, b] = [pathOf(nodeA), pathOf(nodeB)];
      for (let depth = 0; ; depth++) {
        // One node is inside the other: before it if it is in a child at or
        // after the offset.
        if (depth === a.length) return offsetA <= b[depth] ? -1 : 1;
        if (depth === b.length) return offsetB <= a[depth] ? 1 : -1;
        if (a[depth] !== b[depth]) return Math.sign(a[depth] - b[depth]);
      }
    };
    const checkPoint = (node, offset, method, type = "Range") => {
      if (!(node instanceof Node)) throw new TypeError(`Failed to execute '${method}' on '${type}': parameter 1 is not of type 'Node'.`);
      if (node instanceof DocumentType) throw new DOMException(`Failed to execute '${method}' on '${type}': the given Node is a DocumentType.`, "InvalidNodeTypeError");
      if (offset > lengthOf(node)) throw new DOMException(`Failed to execute '${method}' on '${type}': the offset ${offset} is larger than the node's length (${lengthOf(node)}).`, "IndexSizeError");
    };
    const offsetOf = (value) => Number(value) >>> 0;

    // The boundary points of each range: { startNode, startOffset, endNode, endOffset }.
    const bounds = new WeakMap();
    // The ranges and iterators that follow the tree, as long as a script holds them.
    const live = new Set();
    const iterators = new Set();
    const each = (set, action) => {
      for (const reference of set) {
        const object = reference.deref();
        if (object) action(object);
        else set.delete(reference);
      }
    };
    const points = (action) =>
      each(live, (range) => {
        const at = bounds.get(range);
        [at.startNode, at.startOffset] = action(at.startNode, at.startOffset);
        [at.endNode, at.endOffset] = action(at.endNode, at.endOffset);
      });

    class AbstractRange {
      constructor(key) {
        if (key !== bounds) throw new TypeError("Illegal constructor");
      }
      get startContainer() {
        return bounds.get(this).startNode;
      }
      get startOffset() {
        return bounds.get(this).startOffset;
      }
      get endContainer() {
        return bounds.get(this).endNode;
      }
      get endOffset() {
        return bounds.get(this).endOffset;
      }
      get collapsed() {
        const at = bounds.get(this);
        return at.startNode === at.endNode && at.startOffset === at.endOffset;
      }
    }
    class StaticRange extends AbstractRange {
      constructor(init) {
        super(bounds);
        for (const member of ["startContainer", "startOffset", "endContainer", "endOffset"]) {
          if (init?.[member] === undefined) throw new TypeError(`Failed to construct 'StaticRange': Failed to read the '${member}' property from 'StaticRangeInit': Required member is undefined.`);
        }
        for (const node of [init.startContainer, init.endContainer]) {
          if (!(node instanceof Node)) throw new TypeError("Failed to construct 'StaticRange': member is not of type 'Node'.");
          if (node instanceof DocumentType) throw new DOMException("Failed to construct 'StaticRange': the given Node is a DocumentType.", "InvalidNodeTypeError");
        }
        bounds.set(this, { startNode: init.startContainer, startOffset: offsetOf(init.startOffset), endNode: init.endContainer, endOffset: offsetOf(init.endOffset) });
      }
    }

    // The node before which `offset` of `node` lies after the text is split
    // there (DOM §4.11 "split a Text node").
    const split = (node, offset) => {
      const data = node.data;
      const rest = document.createTextNode(data.slice(offset));
      const parent = node.parentNode;
      if (parent) {
        insert(parent, rest, node.nextSibling);
        const index = indexOf(node);
        points((container, at) => {
          if (container === node && at > offset) return [rest, at - offset];
          if (container === parent && at === index + 1) return [container, at + 1];
          return [container, at];
        });
      }
      setData(node, data.slice(0, offset), [offset, data.length - offset, 0]);
      return rest;
    };
    const replaceData = (node, offset, count, data) => {
      const old = node.data;
      setData(node, old.slice(0, offset) + data + old.slice(offset + count), [offset, count, data.length]);
    };
    const withData = (node, data) => {
      const clone = node.cloneNode(false);
      clone.data = data;
      return clone;
    };

    class Range extends AbstractRange {
      static START_TO_START = 0;
      static START_TO_END = 1;
      static END_TO_END = 2;
      static END_TO_START = 3;
      constructor() {
        super(bounds);
        bounds.set(this, { startNode: document, startOffset: 0, endNode: document, endOffset: 0 });
        live.add(new WeakRef(this));
      }
      get commonAncestorContainer() {
        const { startNode, endNode } = bounds.get(this);
        let container = startNode;
        while (!isInclusiveAncestor(container, endNode)) container = container.parentNode;
        return container;
      }
      // DOM §5.5 "set the start or end".
      #set(start, node, offset, method) {
        checkPoint(node, (offset = offsetOf(offset)), method);
        const at = bounds.get(this);
        const apart = rootOf(at.startNode) !== rootOf(node);
        if (start) {
          if (apart || compare(node, offset, at.endNode, at.endOffset) > 0) [at.endNode, at.endOffset] = [node, offset];
          [at.startNode, at.startOffset] = [node, offset];
        } else {
          if (apart || compare(node, offset, at.startNode, at.startOffset) < 0) [at.startNode, at.startOffset] = [node, offset];
          [at.endNode, at.endOffset] = [node, offset];
        }
        if (selected.range === this) selectionChanged();
      }
      #beside(start, node, after, method) {
        if (!(node instanceof Node)) throw new TypeError(`Failed to execute '${method}' on 'Range': parameter 1 is not of type 'Node'.`);
        if (!node.parentNode) throw new DOMException(`Failed to execute '${method}' on 'Range': the given Node has no parent.`, "InvalidNodeTypeError");
        this.#set(start, node.parentNode, indexOf(node) + (after ? 1 : 0), method);
      }
      setStart(node, offset) {
        this.#set(true, node, offset, "setStart");
      }
      setEnd(node, offset) {
        this.#set(false, node, offset, "setEnd");
      }
      setStartBefore(node) {
        this.#beside(true, node, false, "setStartBefore");
      }
      setStartAfter(node) {
        this.#beside(true, node, true, "setStartAfter");
      }
      setEndBefore(node) {
        this.#beside(false, node, false, "setEndBefore");
      }
      setEndAfter(node) {
        this.#beside(false, node, true, "setEndAfter");
      }
      collapse(toStart = false) {
        const at = bounds.get(this);
        if (toStart) [at.endNode, at.endOffset] = [at.startNode, at.startOffset];
        else [at.startNode, at.startOffset] = [at.endNode, at.endOffset];
        if (selected.range === this) selectionChanged();
      }
      selectNode(node) {
        this.#beside(true, node, false, "selectNode");
        this.#beside(false, node, true, "selectNode");
      }
      selectNodeContents(node) {
        checkPoint(node, 0, "selectNodeContents");
        this.#set(true, node, 0, "selectNodeContents");
        this.#set(false, node, lengthOf(node), "selectNodeContents");
      }
      compareBoundaryPoints(how, source) {
        if (!(source instanceof Range)) throw new TypeError("Failed to execute 'compareBoundaryPoints' on 'Range': parameter 2 is not of type 'Range'.");
        if (![0, 1, 2, 3].includes(how)) throw new DOMException("Failed to execute 'compareBoundaryPoints' on 'Range': The comparison method provided must be one of 'START_TO_START', 'START_TO_END', 'END_TO_END', or 'END_TO_START'.", "NotSupportedError");
        const [mine, theirs] = [bounds.get(this), bounds.get(source)];
        if (rootOf(mine.startNode) !== rootOf(theirs.startNode)) throw new DOMException("Failed to execute 'compareBoundaryPoints' on 'Range': The source range is in a different document than this range.", "WrongDocumentError");
        const [a, b] = [how === 0 || how === 3 ? "start" : "end", how === 0 || how === 1 ? "start" : "end"];
        return compare(mine[`${a}Node`], mine[`${a}Offset`], theirs[`${b}Node`], theirs[`${b}Offset`]);
      }
      comparePoint(node, offset) {
        const at = bounds.get(this);
        if (node instanceof Node && rootOf(node) !== rootOf(at.startNode)) throw new DOMException("Failed to execute 'comparePoint' on 'Range': The node provided is in a different tree than this range.", "WrongDocumentError");
        checkPoint(node, (offset = offsetOf(offset)), "comparePoint");
        if (compare(node, offset, at.startNode, at.startOffset) < 0) return -1;
        return compare(node, offset, at.endNode, at.endOffset) > 0 ? 1 : 0;
      }
      isPointInRange(node, offset) {
        if (node instanceof Node && rootOf(node) !== rootOf(bounds.get(this).startNode)) return false;
        return this.comparePoint(node, offset) === 0;
      }
      intersectsNode(node) {
        const at = bounds.get(this);
        if (rootOf(node) !== rootOf(at.startNode)) return false;
        const parent = node.parentNode;
        if (!parent) return true;
        const index = indexOf(node);
        return compare(parent, index, at.endNode, at.endOffset) < 0 && compare(parent, index + 1, at.startNode, at.startOffset) > 0;
      }
      cloneRange() {
        const clone = new Range();
        Object.assign(bounds.get(clone), bounds.get(this));
        return clone;
      }
      detach() {}
      // DOM §5.5 "contained": the whole of the node is inside the range.
      #contains(node) {
        const at = bounds.get(this);
        return compare(node, 0, at.startNode, at.startOffset) > 0 && compare(node, lengthOf(node), at.endNode, at.endOffset) < 0;
      }
      // The texts in the range with the part of each that is in it, in tree order.
      #texts() {
        const at = bounds.get(this);
        const found = [];
        const visit = (node) => {
          if (node instanceof Text) {
            const from = node === at.startNode ? at.startOffset : 0;
            const to = node === at.endNode ? at.endOffset : node.data.length;
            if (node === at.startNode || node === at.endNode || this.#contains(node)) found.push([node, from, to]);
          }
          for (const child of childrenOf(node)) visit(child);
        };
        if (!this.collapsed) visit(this.commonAncestorContainer);
        return found;
      }
      toString() {
        return this.#texts().map(([node, from, to]) => node.data.slice(from, to)).join("");
      }
      // What DOM §5.5 clones, extracts and deletes: the partially contained
      // children of the common ancestor at both ends and the contained ones
      // between, and where the range collapses to once they are gone.
      #parts() {
        const at = bounds.get(this);
        const common = this.commonAncestorContainer;
        const childToward = (node) => childrenOf(common).find((child) => isInclusiveAncestor(child, node));
        const first = isInclusiveAncestor(at.startNode, at.endNode) ? null : childToward(at.startNode);
        const last = isInclusiveAncestor(at.endNode, at.startNode) ? null : childToward(at.endNode);
        const contained = childrenOf(common).filter((child) => this.#contains(child));
        if (contained.some((child) => child instanceof DocumentType)) throw new DOMException("A DocumentType cannot be taken out of its document.", "HierarchyRequestError");
        let after = [at.startNode, at.startOffset];
        if (!isInclusiveAncestor(at.startNode, at.endNode)) {
          let reference = at.startNode;
          while (reference.parentNode && !isInclusiveAncestor(reference.parentNode, at.endNode)) reference = reference.parentNode;
          after = [reference.parentNode, indexOf(reference) + 1];
        }
        return { first, last, contained, after };
      }
      #sub(startNode, startOffset, endNode, endOffset) {
        const range = new Range();
        Object.assign(bounds.get(range), { startNode, startOffset, endNode, endOffset });
        return range;
      }
      #copy(extract) {
        const fragment = document.createDocumentFragment();
        if (this.collapsed) return fragment;
        const at = { ...bounds.get(this) };
        if (at.startNode === at.endNode && at.startNode instanceof CharacterData) {
          fragment.appendChild(withData(at.startNode, at.startNode.data.slice(at.startOffset, at.endOffset)));
          if (extract) replaceData(at.startNode, at.startOffset, at.endOffset - at.startOffset, "");
          return fragment;
        }
        const { first, last, contained, after } = this.#parts();
        if (first instanceof CharacterData) {
          fragment.appendChild(withData(first, first.data.slice(at.startOffset)));
          if (extract) replaceData(first, at.startOffset, first.data.length - at.startOffset, "");
        } else if (first) {
          const clone = fragment.appendChild(first.cloneNode(false));
          clone.appendChild(this.#sub(at.startNode, at.startOffset, first, lengthOf(first)).#copy(extract));
        }
        for (const child of contained) fragment.appendChild(extract ? child : child.cloneNode(true));
        if (last instanceof CharacterData) {
          fragment.appendChild(withData(last, last.data.slice(0, at.endOffset)));
          if (extract) replaceData(last, 0, at.endOffset, "");
        } else if (last) {
          const clone = fragment.appendChild(last.cloneNode(false));
          clone.appendChild(this.#sub(last, 0, at.endNode, at.endOffset).#copy(extract));
        }
        if (extract) Object.assign(bounds.get(this), { startNode: after[0], startOffset: after[1], endNode: after[0], endOffset: after[1] });
        return fragment;
      }
      cloneContents() {
        return this.#copy(false);
      }
      extractContents() {
        return this.#copy(true);
      }
      deleteContents() {
        if (this.collapsed) return;
        const at = { ...bounds.get(this) };
        if (at.startNode === at.endNode && at.startNode instanceof CharacterData) {
          return replaceData(at.startNode, at.startOffset, at.endOffset - at.startOffset, "");
        }
        // The contained nodes whose parent is not contained.
        const doomed = [];
        const visit = (node) => {
          for (const child of childrenOf(node)) this.#contains(child) ? doomed.push(child) : visit(child);
        };
        visit(this.commonAncestorContainer);
        const { after } = this.#parts();
        if (at.startNode instanceof CharacterData) replaceData(at.startNode, at.startOffset, at.startNode.data.length - at.startOffset, "");
        for (const node of doomed) detach(node);
        if (at.endNode instanceof CharacterData) replaceData(at.endNode, 0, at.endOffset, "");
        Object.assign(bounds.get(this), { startNode: after[0], startOffset: after[1], endNode: after[0], endOffset: after[1] });
      }
      insertNode(node) {
        if (!(node instanceof Node)) throw new TypeError("Failed to execute 'insertNode' on 'Range': parameter 1 is not of type 'Node'.");
        const at = bounds.get(this);
        const start = at.startNode;
        if (start instanceof Comment || (start instanceof Text && !start.parentNode) || start === node) {
          throw new DOMException("Failed to execute 'insertNode' on 'Range': Nodes cannot be inserted here.", "HierarchyRequestError");
        }
        const collapsed = this.collapsed;
        let reference = start instanceof Text ? start : (childrenOf(start)[at.startOffset] ?? null);
        const parent = reference ? reference.parentNode : start;
        if (start instanceof Text) reference = split(start, at.startOffset);
        if (node === reference) reference = reference.nextSibling;
        if (node.parentNode) node.remove();
        const offset = (reference ? indexOf(reference) : lengthOf(parent)) + (node instanceof DocumentFragment ? lengthOf(node) : 1);
        parent.insertBefore(node, reference);
        if (collapsed) [at.endNode, at.endOffset] = [parent, offset];
      }
      surroundContents(parent) {
        if (!(parent instanceof Node)) throw new TypeError("Failed to execute 'surroundContents' on 'Range': parameter 1 is not of type 'Node'.");
        const at = bounds.get(this);
        const common = this.commonAncestorContainer;
        for (const end of [at.startNode, at.endNode]) {
          for (let node = end; node !== common; node = node.parentNode) {
            if (!(node instanceof Text)) throw new DOMException("Failed to execute 'surroundContents' on 'Range': The Range has partially selected a non-Text node.", "InvalidStateError");
          }
        }
        if (parent instanceof Document || parent instanceof DocumentType || parent instanceof DocumentFragment) {
          throw new DOMException("Failed to execute 'surroundContents' on 'Range': The node provided is of an invalid type.", "InvalidNodeTypeError");
        }
        const fragment = this.extractContents();
        if (parent.hasChildNodes()) replaceAll(parent, null);
        this.insertNode(parent);
        parent.appendChild(fragment);
        this.selectNode(parent);
      }
      // HTML §8.5.7: parsed as the content of the element the range starts in.
      createContextualFragment(markup) {
        const start = bounds.get(this).startNode;
        const context = start instanceof Element ? start : start.parentElement;
        const holder = document.createElement(!context || context.localName === "html" ? "body" : context.localName);
        holder.innerHTML = String(markup);
        const fragment = document.createDocumentFragment();
        for (const child of childrenOf(holder)) fragment.appendChild(child);
        return fragment;
      }
      // CSSOM View §8: the boxes of the elements whose parent is not in the
      // range, and of the texts that are. Of a text that is only partly in
      // the range, the share of each of its lines that the characters make
      // up, as if all were of one width.
      #boxes() {
        const at = bounds.get(this);
        if (this.collapsed) {
          const node = at.startNode instanceof Text ? at.startNode : (childrenOf(at.startNode)[at.startOffset] ?? at.startNode);
          const lines = boxesOf(node);
          if (lines.length === 0) return [];
          if (!(at.startNode instanceof Text)) return [[lines[0][0], lines[0][1], 0, lines[0][3]]];
          const [x, y, , height] = partOf(lines, at.startNode.data.length, at.startOffset, at.startOffset)[0] ?? lines.at(-1);
          return [[x, y, 0, height]];
        }
        const boxes = [];
        const visit = (node) => {
          for (const child of childrenOf(node)) {
            if (child instanceof Element && this.#contains(child)) boxes.push(...boxesOf(child));
            else visit(child);
          }
        };
        visit(this.commonAncestorContainer);
        for (const [node, from, to] of this.#texts()) {
          // A text inside a contained element is in the boxes of that element.
          let inside = false;
          for (let parent = node.parentNode; parent && !inside; parent = parent.parentNode) inside = parent instanceof Element && this.#contains(parent);
          if (!inside && to > from) boxes.push(...partOf(boxesOf(node), node.data.length, from, to));
        }
        return boxes.sort((a, b) => a[1] - b[1] || a[0] - b[0]);
      }
      getClientRects() {
        return this.#boxes().map(domRect);
      }
      getBoundingClientRect() {
        const boxes = this.#boxes();
        if (boxes.length === 0) return domRect([0, 0, 0, 0]);
        const left = Math.min(...boxes.map((box) => box[0]));
        const top = Math.min(...boxes.map((box) => box[1]));
        const right = Math.max(...boxes.map((box) => box[0] + box[2]));
        const bottom = Math.max(...boxes.map((box) => box[1] + box[3]));
        return domRect([left, top, right - left, bottom - top]);
      }
    }
    // The boxes of the characters `from` to `to` of a text of `length`
    // characters that is on these lines. With from = to: where that one is.
    const partOf = (lines, length, from, to) => {
      const total = lines.reduce((sum, line) => sum + line[2], 0);
      if (total === 0 || length === 0) return [];
      const [start, end] = [(from / length) * total, (to / length) * total];
      const parts = [];
      let before = 0;
      for (const [x, y, width, height] of lines) {
        const [left, right] = [Math.max(start, before), Math.min(end, before + width)];
        if (right > left || (from === to && start >= before && start <= before + width && parts.length === 0)) parts.push([x + left - before, y, Math.max(0, right - left), height]);
        before += width;
      }
      return parts;
    };

    // ---- The selection ----
    //
    // One for the document: a range or none, and which end is the anchor.
    const selected = { range: null, backward: false };
    let announced = false;
    // Selection API §3.4: `selectionchange` at the document, in a task.
    const selectionChanged = () => {
      if (announced) return;
      announced = true;
      schedule(() => {
        announced = false;
        document.dispatchEvent(new Event("selectionchange"));
      }, 0, false, []);
    };
    const select = (startNode, startOffset, endNode, endOffset, backward = false) => {
      const range = new Range();
      Object.assign(bounds.get(range), { startNode, startOffset, endNode, endOffset });
      Object.assign(selected, { range, backward });
      selectionChanged();
    };
    // A range can be set on the nodes of another window's document (that
    // of an iframe, or of the document around this one). Those nodes
    // belong to the other realm, so a range of that realm does the work
    // from then on, until this one is set on nodes of its own realm again.
    const moved = new WeakMap();
    const windowOf = (node) => {
      if (node === null || typeof node !== "object" || node instanceof Node) return null;
      try {
        const window = (node.ownerDocument ?? node).defaultView;
        return window && window !== globalThis && node instanceof window.Node ? window : null;
      } catch {
        return null;
      }
    };
    for (const prototype of [AbstractRange.prototype, Range.prototype]) {
      for (const [name, descriptor] of Object.entries(Object.getOwnPropertyDescriptors(prototype))) {
        if (name === "constructor" || prototype === AbstractRange.prototype && !descriptor.get) continue;
        if (descriptor.get) {
          const get = descriptor.get;
          descriptor.get = function () {
            const other = moved.get(this);
            return other ? other[name] : get.call(this);
          };
        } else if (typeof descriptor.value === "function") {
          const method = descriptor.value;
          descriptor.value = {
            [name](...args) {
              const window = windowOf(args[0]);
              if (window) moved.set(this, window.document.createRange());
              else if (args[0] instanceof Node && moved.delete(this)) {
                bounds.set(this, { startNode: document, startOffset: 0, endNode: document, endOffset: 0 });
              }
              const other = moved.get(this);
              return other ? other[name](...args) : method.apply(this, args);
            },
          }[name];
        } else continue;
        Object.defineProperty(prototype, name, descriptor);
      }
    }
    const inDocument = (node) => rootOf(node) === document;
    const end = (anchor) => {
      const at = selected.range && bounds.get(selected.range);
      if (!at) return [null, 0];
      return anchor !== selected.backward ? [at.startNode, at.startOffset] : [at.endNode, at.endOffset];
    };
    class Selection {
      constructor(key) {
        if (key !== selected) throw new TypeError("Illegal constructor");
      }
      get anchorNode() {
        return end(true)[0];
      }
      get anchorOffset() {
        return end(true)[1];
      }
      get focusNode() {
        return end(false)[0];
      }
      get focusOffset() {
        return end(false)[1];
      }
      get isCollapsed() {
        return selected.range?.collapsed ?? true;
      }
      get rangeCount() {
        return selected.range ? 1 : 0;
      }
      get type() {
        return !selected.range ? "None" : selected.range.collapsed ? "Caret" : "Range";
      }
      get direction() {
        return !selected.range || selected.range.collapsed ? "none" : selected.backward ? "backward" : "forward";
      }
      getRangeAt(index) {
        if (offsetOf(index) !== 0 || !selected.range) throw new DOMException(`Failed to execute 'getRangeAt' on 'Selection': ${index} is not a valid index.`, "IndexSizeError");
        return selected.range;
      }
      addRange(range) {
        if (!(range instanceof Range)) throw new TypeError("Failed to execute 'addRange' on 'Selection': parameter 1 is not of type 'Range'.");
        if (selected.range || moved.has(range) || !inDocument(range.startContainer)) return;
        Object.assign(selected, { range, backward: false });
        selectionChanged();
      }
      removeRange(range) {
        if (!(range instanceof Range)) throw new TypeError("Failed to execute 'removeRange' on 'Selection': parameter 1 is not of type 'Range'.");
        if (selected.range !== range) throw new DOMException("Failed to execute 'removeRange' on 'Selection': The given range is not in the selection.", "NotFoundError");
        this.removeAllRanges();
      }
      removeAllRanges() {
        if (!selected.range) return;
        Object.assign(selected, { range: null, backward: false });
        selectionChanged();
      }
      empty() {
        this.removeAllRanges();
      }
      collapse(node, offset = 0) {
        if (node == null) return this.removeAllRanges();
        checkPoint(node, (offset = offsetOf(offset)), "collapse", "Selection");
        if (inDocument(node)) select(node, offset, node, offset);
      }
      setPosition(node, offset) {
        this.collapse(node, offset);
      }
      collapseToStart() {
        if (!selected.range) throw new DOMException("Failed to execute 'collapseToStart' on 'Selection': there is no selection.", "InvalidStateError");
        const { startNode, startOffset } = bounds.get(selected.range);
        select(startNode, startOffset, startNode, startOffset);
      }
      collapseToEnd() {
        if (!selected.range) throw new DOMException("Failed to execute 'collapseToEnd' on 'Selection': there is no selection.", "InvalidStateError");
        const { endNode, endOffset } = bounds.get(selected.range);
        select(endNode, endOffset, endNode, endOffset);
      }
      extend(node, offset = 0) {
        if (!(node instanceof Node)) throw new TypeError("Failed to execute 'extend' on 'Selection': parameter 1 is not of type 'Node'.");
        if (!selected.range) throw new DOMException("Failed to execute 'extend' on 'Selection': This Selection object doesn't have any Ranges.", "InvalidStateError");
        checkPoint(node, (offset = offsetOf(offset)), "extend", "Selection");
        if (!inDocument(node)) return;
        const [anchor, anchorOffset] = end(true);
        if (compare(anchor, anchorOffset, node, offset) <= 0) select(anchor, anchorOffset, node, offset);
        else select(node, offset, anchor, anchorOffset, true);
      }
      setBaseAndExtent(anchor, anchorOffset, focus, focusOffset) {
        checkPoint(anchor, (anchorOffset = offsetOf(anchorOffset)), "setBaseAndExtent", "Selection");
        checkPoint(focus, (focusOffset = offsetOf(focusOffset)), "setBaseAndExtent", "Selection");
        if (!inDocument(anchor) || !inDocument(focus)) return;
        if (compare(anchor, anchorOffset, focus, focusOffset) <= 0) select(anchor, anchorOffset, focus, focusOffset);
        else select(focus, focusOffset, anchor, anchorOffset, true);
      }
      selectAllChildren(node) {
        checkPoint(node, 0, "selectAllChildren", "Selection");
        if (inDocument(node)) select(node, 0, node, childrenOf(node).length);
      }
      deleteFromDocument() {
        selected.range?.deleteContents();
      }
      // Like Chromium, by where the node is in its parent.
      containsNode(node, partly = false) {
        if (!(node instanceof Node)) throw new TypeError("Failed to execute 'containsNode' on 'Selection': parameter 1 is not of type 'Node'.");
        if (!selected.range || !inDocument(node) || !node.parentNode) return false;
        const at = bounds.get(selected.range);
        const [parent, index] = [node.parentNode, indexOf(node)];
        const [startsIn, endsIn] = [compare(parent, index, at.startNode, at.startOffset) >= 0, compare(parent, index + 1, at.endNode, at.endOffset) <= 0];
        if (!partly) return startsIn && endsIn;
        return compare(parent, index, at.endNode, at.endOffset) < 0 && compare(parent, index + 1, at.startNode, at.startOffset) > 0;
      }
      toString() {
        return selected.range ? selected.range.toString() : "";
      }
    }
    const selection = new Selection(selected);

    return {
      AbstractRange, Range, StaticRange, Selection, selection,
      // DOM §4.2.3 "remove": the boundary points in `node` move to where it
      // was, and those after it in its parent move down by one.
      removing(node) {
        const parent = node.parentNode;
        if (!parent) return;
        if (live.size > 0) {
          const index = indexOf(node);
          points((container, offset) => {
            if (isInclusiveAncestor(node, container)) return [parent, index];
            return [container, container === parent && offset > index ? offset - 1 : offset];
          });
          if (selected.range) selectionChanged();
        }
      },
      // DOM §4.2.3 "insert": the boundary points in `parent` after where the
      // nodes went move up.
      inserted(parent, added) {
        if (live.size === 0 || added.length === 0) return;
        const index = indexOf(added[0]);
        points((container, offset) => [container, container === parent && offset > index ? offset + added.length : offset]);
      },
      // DOM §4.10 "replace data": `count` characters at `offset` became `length`.
      dataReplaced(node, offset, count, length) {
        if (live.size === 0) return;
        points((container, at) => {
          if (container !== node || at <= offset) return [container, at];
          return [container, at <= offset + count ? offset : at + length - count];
        });
      },
    };
  };

  // ---- Web storage (HTML §12.2) ----
  //
  // The items are kept by the engine, for all documents. Made when a script
  // first names `localStorage`, `sessionStorage` or `Storage`.
  let storageApi = null;
  const storages = () => (storageApi ??= makeStorages());
  const makeStorages = () => {
    const SESSION = Symbol("session");
    const required = (args, count, method) => {
      if (args.length < count) throw new TypeError(`Failed to execute '${method}' on 'Storage': ${count} argument${count > 1 ? "s" : ""} required, but only ${args.length} present.`);
    };
    class Storage {
      constructor(key, session) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
        this[SESSION] = session;
      }
      get length() {
        return call("storageLength", this[SESSION]);
      }
      key(index) {
        required(arguments, 1, "key");
        return call("storageKey", this[SESSION], Number(index) >>> 0);
      }
      getItem(key) {
        required(arguments, 1, "getItem");
        return call("storageGet", this[SESSION], String(key));
      }
      setItem(key, value) {
        required(arguments, 2, "setItem");
        call("storageSet", this[SESSION], String(key), String(value));
      }
      removeItem(key) {
        required(arguments, 1, "removeItem");
        call("storageRemove", this[SESSION], String(key));
      }
      clear() {
        call("storageClear", this[SESSION]);
      }
      get [Symbol.toStringTag]() {
        return "Storage";
      }
    }
    // The items are also properties of the object (Web IDL §3.9 legacy
    // platform objects). What the interface itself defines comes first.
    const keysOf = (target) => Array.from({ length: target.length }, (_, index) => target.key(index));
    const named = {
      get(target, key, receiver) {
        if (typeof key !== "string" || key in target) return Reflect.get(target, key, target);
        return target.getItem(key) ?? undefined;
      },
      set(target, key, value) {
        if (typeof key !== "string" || key in target) return Reflect.set(target, key, value, target);
        target.setItem(key, value);
        return true;
      },
      has: (target, key) => key in target || (typeof key === "string" && target.getItem(key) !== null),
      deleteProperty(target, key) {
        if (typeof key === "string" && !(key in target)) target.removeItem(key);
        return true;
      },
      ownKeys: (target) => keysOf(target),
      getOwnPropertyDescriptor(target, key) {
        const value = typeof key === "string" && !(key in target) ? target.getItem(key) : null;
        return value === null ? undefined : { value, writable: true, enumerable: true, configurable: true };
      },
    };
    const area = (session) => new Proxy(new Storage(KEY, session), named);
    return { Storage, local: null, session: null, area };
  };
  for (const [name, session] of [["localStorage", false], ["sessionStorage", true]]) {
    Object.defineProperty(globalThis, name, {
      configurable: true,
      enumerable: true,
      get() {
        const api = storages();
        const slot = session ? "session" : "local";
        // A document without storage gets the error each time it asks.
        call("storageLength", session);
        return (api[slot] ??= api.area(session));
      },
    });
  }
  Object.defineProperty(globalThis, "MutationObserver", {
    configurable: true,
    get() {
      const value = (observers ??= makeObservers()).MutationObserver;
      Object.defineProperty(globalThis, "MutationObserver", { configurable: true, writable: true, value });
      return value;
    },
    set(value) {
      Object.defineProperty(globalThis, "MutationObserver", { configurable: true, writable: true, value });
    },
  });
  Object.defineProperty(globalThis, "event", { configurable: true, get: () => currentEvent, set(value) { Object.defineProperty(globalThis, "event", { configurable: true, writable: true, value }); } });
  // The handlers of the window (`window.onload = fn`) are plain properties
  // that scripts make on the global object, read when an event is dispatched.
  // They are not defined beforehand, because properties on the global object
  // cost every realm memory: `"onload" in window` is false until one is set.

  // Web Cryptography §10. Keep the implementation lazy for unused realms.
  Object.defineProperty(globalThis, "crypto", {
    configurable: true, enumerable: true,
    get() {
      const typedArray = Object.getPrototypeOf(Uint8Array.prototype);
      const kind = Object.getOwnPropertyDescriptor(typedArray, Symbol.toStringTag).get;
      const crypto = {
        getRandomValues(array) {
          if (!ArrayBuffer.isView(array)) throw new TypeError("Expected an ArrayBufferView");
          if (!/^(?:Uint8Clamped|(?:Uint|Int)(?:8|16|32)|Big(?:Uint|Int)64)Array$/.test(kind.call(array))) {
            throw new DOMException("Expected an integer typed array", "TypeMismatchError");
          }
          const bytes = new Uint8Array(array.buffer, array.byteOffset, array.byteLength);
          if (bytes.length > 65536) throw new DOMException("Requested more than 65536 bytes", "QuotaExceededError");
          const random = call("randomBytes", bytes.length);
          for (let i = 0; i < bytes.length; i++) bytes[i] = random.charCodeAt(i);
          return array;
        },
      };
      if (call("trustworthy")) {
        crypto.randomUUID = function randomUUID() {
          const bytes = call("randomBytes", 16);
          let uuid = "";
          for (let i = 0; i < 16; i++) {
            if (i === 4 || i === 6 || i === 8 || i === 10) uuid += "-";
            let byte = bytes.charCodeAt(i);
            if (i === 6) byte = (byte & 15) | 64;
            if (i === 8) byte = (byte & 63) | 128;
            uuid += byte.toString(16).padStart(2, "0");
          }
          return uuid;
        };
      }
      Object.defineProperty(globalThis, "crypto", { configurable: true, enumerable: true, value: crypto });
      return crypto;
    },
  });

  // ---- navigator (HTML §8.10.1, UA Client Hints §5) ----
  //
  // What the browser says it is comes from the engine (`user_agent.rs`),
  // when a script first asks.
  let identity = null;
  const identify = () => {
    if (identity) return identity;
    const [userAgent, platform, hintPlatform, architecture, bitness, mobile, ...brands] = call("userAgent").split("\n");
    return (identity = { userAgent, platform, hintPlatform, architecture, bitness, mobile: mobile === "true", brands: brands.map((brand) => brand.split("\t")) });
  };
  // Made when a script first reads `navigator.userAgentData` or names the interface.
  let uaData = null;
  const makeUAData = () => {
    const KEY = Symbol("made by the engine");
    const brandList = (full) => identify().brands.map(([brand, version]) => ({ brand, version: full ? `${version}.0.0.0` : version }));
    const low = () => ({ brands: brandList(false), mobile: identify().mobile, platform: identify().hintPlatform });
    // UA Client Hints §5.5: the hints that have to be asked for. Like the
    // User-Agent string, they hold no device model and no version of the
    // operating system, and only the major version of the browser.
    const high = {
      architecture: () => identify().architecture,
      bitness: () => identify().bitness,
      formFactors: () => [identify().mobile ? "Mobile" : "Desktop"],
      fullVersionList: () => brandList(true),
      model: () => "",
      platformVersion: () => "",
      uaFullVersion: () => `${identify().brands[0][1]}.0.0.0`,
      wow64: () => false,
    };
    class NavigatorUAData {
      constructor(key) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
      }
      get brands() {
        return Object.freeze(brandList(false).map(Object.freeze));
      }
      get mobile() {
        return identify().mobile;
      }
      get platform() {
        return identify().hintPlatform;
      }
      getHighEntropyValues(hints) {
        try {
          const values = low();
          for (const hint of [...hints].map(String).sort()) if (Object.hasOwn(high, hint)) values[hint] = high[hint]();
          return Promise.resolve(Object.fromEntries(Object.entries(values).sort(([a], [b]) => (a < b ? -1 : 1))));
        } catch (error) {
          return Promise.reject(error);
        }
      }
      toJSON() {
        return low();
      }
    }
    Object.defineProperty(NavigatorUAData.prototype, Symbol.toStringTag, { configurable: true, value: "NavigatorUAData" });
    return { NavigatorUAData, data: new NavigatorUAData(KEY) };
  };
  // Secure Contexts §3.1: `https:`, or this machine.
  const trustworthy = () => locationObject.protocol === "https:" || /^(localhost|.*\.localhost|127(\.\d+){3}|\[::1\])$/.test(locationObject.hostname);
  const navigator = {
    get userAgent() {
      return identify().userAgent;
    },
    // HTML §8.10.1.1: what follows "Mozilla/".
    get appVersion() {
      return identify().userAgent.slice("Mozilla/".length);
    },
    get platform() {
      return identify().platform;
    },
    // Only where Chromium has it: in a secure context.
    get userAgentData() {
      return trustworthy() ? (uaData ??= makeUAData()).data : undefined;
    },
    appCodeName: "Mozilla",
    appName: "Netscape",
    product: "Gecko",
    productSub: "20030107",
    vendor: "Google Inc.",
    vendorSub: "",
    language: "en-US",
    languages: ["en-US"],
    onLine: true,
    cookieEnabled: true,
  };

  const print = (level) => (...values) => {
    const text = values.map((value) => (typeof value === "string" ? value : value instanceof Error ? `${value}\n${value.stack}` : (JSON.stringify(value) ?? String(value))));
    call("log", level, text.join(" "));
  };

  for (const [axis, names] of [["scrollX", "pageXOffset"], ["scrollY", "pageYOffset"]].entries()) {
    for (const name of names) Object.defineProperty(globalThis, name, { configurable: true, enumerable: true, get: () => scrollPosition()[axis] });
  }
  // The window of the document this one is shown in an iframe of, when that
  // is of the same origin (HTML §7.3.1).
  const embedder = call("parentWindow");
  Object.defineProperty(globalThis, "frameElement", {
    configurable: true,
    enumerable: true,
    get: () => (embedder ? embedder.__kasumi.frameElement(globalThis) : null),
  });
  Object.assign(globalThis, {
    window: globalThis,
    self: globalThis,
    top: embedder ? embedder.top : globalThis,
    parent: embedder ?? globalThis,
    frames: globalThis,
    document,
    history: new History(),
    Location,
    History,
    console: { log: print("log"), info: print("info"), warn: print("warn"), error: print("error"), debug: print("debug") },
    navigator,
    innerWidth: VIEWPORT_WIDTH,
    innerHeight: VIEWPORT_HEIGHT,
    outerWidth: 1280,
    outerHeight: 1024,
    devicePixelRatio: 1,
    screen: { width: 1280, height: 1024, availWidth: 1280, availHeight: 1024, colorDepth: 24 },
    addEventListener: (...args) => windowTarget.addEventListener(...args),
    removeEventListener: (...args) => windowTarget.removeEventListener(...args),
    dispatchEvent: (event) => windowTarget.dispatchEvent(event),
    matchMedia: (query) => ({ matches: call("mediaMatches", String(query)), media: String(query), addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }),
    scrollTo: (...args) => scrollDocument(args, false),
    scroll: (...args) => scrollDocument(args, false),
    scrollBy: (...args) => scrollDocument(args, true),
    getComputedStyle,
    getSelection: () => ranges().selection,
    // HTML §7.2.7.1 window.focus(): the keys go to this document. For the
    // document of an iframe, the iframe takes the focus of the document
    // around it, and an iframe of this document gives the focus up.
    focus: () => {
      if (focused()?.localName === "iframe") user().moveFocus(null);
      embedder?.__kasumi.frameFocused(globalThis);
    },
    // Chromium's window.blur() does nothing.
    blur: () => {},
    DOMException,
    NodeList,
    HTMLCollection,
    Event,
    CustomEvent,
    UIEvent,
    MouseEvent,
    PointerEvent,
    KeyboardEvent,
    InputEvent,
    FocusEvent,
    EventTarget,
    Node,
    CharacterData,
    Text,
    Comment,
    DocumentType,
    DocumentFragment,
    Element,
    HTMLElement,
    Document,
    HTMLDocument: Document,
    URL,
    URLSearchParams,
  });

  // HTML §8.3 and Infra §7: binary strings have one code unit per byte.
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  function btoa(data) {
    if (!arguments.length) throw new TypeError("Expected a binary string");
    const input = String(data);
    let result = "";
    for (let i = 0; i < input.length; i += 3) {
      const a = input.charCodeAt(i);
      const b = input.charCodeAt(i + 1);
      const c = input.charCodeAt(i + 2);
      if ((a | b | c) > 255) throw new DOMException("Expected bytes", "InvalidCharacterError");
      // Out-of-range charCodeAt gives NaN, which contributes zero bits.
      result += alphabet[a >> 2] + alphabet[((a & 3) << 4) | (b >> 4)]
        + (i + 1 < input.length ? alphabet[((b & 15) << 2) | (c >> 6)] : "=")
        + (i + 2 < input.length ? alphabet[c & 63] : "=");
    }
    return result;
  }
  function atob(data) {
    if (!arguments.length) throw new TypeError("Expected a base64 string");
    let input = String(data).replace(/[\t\n\f\r ]/g, "");
    if (input.length % 4 === 0) input = input.replace(/={1,2}$/, "");
    if (input.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(input)) {
      throw new DOMException("Invalid base64", "InvalidCharacterError");
    }
    let result = "";
    let bits = 0;
    let buffer = 0;
    for (const ch of input) {
      buffer = (buffer << 6) | alphabet.indexOf(ch);
      bits += 6;
      if (bits >= 8) {
        bits -= 8;
        result += String.fromCharCode((buffer >> bits) & 255);
      }
    }
    return result;
  }
  Object.assign(globalThis, { btoa, atob });

  // ---- Timers (HTML §8.6), on real time ----

  const timers = new Map();
  // The timers that were due together and have not run yet, by id.
  let dueTimers = [];
  let nextTimer = 1;
  const schedule = (callback, delay, repeat, args) => {
    const id = nextTimer++;
    const wait = Math.max(0, Number(delay) || 0);
    // Repeating timers are clamped to 4 ms, as nested timers are in browsers.
    timers.set(id, { callback, time: Date.now() + wait, interval: repeat ? Math.max(wait, 4) : null, args });
    call("setTimer", wait);
    return id;
  };
  // Cooperative Scheduling of Background Tasks: one idle callback per turn
  // after due timers, with a budget bounded by the next timer and 50 ms.
  let idleCallbacks;
  let nextIdle = 1;
  function requestIdleCallback(callback, options) {
    if (typeof callback !== "function") throw new TypeError("Expected a callback");
    const timeout = Number(options?.timeout) >>> 0;
    const id = nextIdle++;
    (idleCallbacks ??= new Map()).set(id, { callback, expires: timeout ? Date.now() + timeout : Infinity });
    call("setTimer", 0);
    return id;
  }
  function cancelIdleCallback(id) {
    if (!arguments.length) throw new TypeError("Expected an idle callback handle");
    idleCallbacks?.delete(Number(id) >>> 0);
  }
  function runIdle(next) {
    const now = Date.now();
    let first;
    for (const [id, task] of idleCallbacks) {
      first ??= id;
      if (task.expires <= now) {
        first = id;
        break;
      }
    }
    const { callback, expires } = idleCallbacks.get(first);
    const late = expires <= now;
    if (!late && next <= now) return;
    idleCallbacks.delete(first);
    const deadline = new (interfaceOf("IdleDeadline"))(KEY, late, Math.min(next, now + 50));
    try {
      callback(deadline);
    } catch (error) {
      reportError(error);
    }
  }

  const started = Date.now();
  Object.assign(globalThis, {
    requestIdleCallback,
    cancelIdleCallback,
    setTimeout: (callback, delay, ...args) => schedule(callback, delay, false, args),
    setInterval: (callback, delay, ...args) => schedule(callback, delay, true, args),
    clearTimeout: (id) => void timers.delete(id),
    clearInterval: (id) => void timers.delete(id),
    queueMicrotask: (callback) => void Promise.resolve().then(callback),
    // Frames are produced on demand, so animation callbacks run at about 1 fps.
    requestAnimationFrame: (callback) => {
      const id = schedule(() => callback(Date.now() - started), 1000, false, []);
      timers.get(id).frame = true;
      return id;
    },
    cancelAnimationFrame: (id) => void timers.delete(id),
  });

  // User Timing §3. Keep the timeline local to this realm. Reading now()
  // alone does not allocate an entry list.
  const makePerformance = () => {
    const now = () => Date.now() - started;
    let entries;
    const timestamp = (value) => {
      const time = Number(value);
      if (!Number.isFinite(time) || time < 0) throw new TypeError("Expected a non-negative time");
      return time;
    };
    const resolve = (value) => {
      if (typeof value === "number") return timestamp(value);
      const name = String(value);
      if (name === "navigationStart") return 0;
      const mark = entries?.findLast((entry) => entry.entryType === "mark" && entry.name === name);
      if (!mark) throw new DOMException("Unknown performance mark", "SyntaxError");
      return mark.startTime;
    };
    const record = (name, entryType, startTime, duration, detail) => {
      const entry = Object.freeze({
        name, entryType, startTime, duration,
        detail: detail == null ? null : deserializeState(serializeState(detail)),
      });
      (entries ??= []).push(entry);
      return entry;
    };
    const clear = (type, name) => {
      if (name !== undefined) name = String(name);
      entries = entries?.filter((e) => e.entryType !== type || (name !== undefined && e.name !== name));
    };
    return {
      now,
      timeOrigin: started,
      mark(name, options) {
        if (!arguments.length) throw new TypeError("Expected a mark name");
        name = String(name);
        if (name === "navigationStart") throw new DOMException("Reserved mark name", "SyntaxError");
        const start = options?.startTime;
        return record(name, "mark", start === undefined ? now() : timestamp(start), 0, options?.detail);
      },
      measure(name, from, to) {
        if (!arguments.length) throw new TypeError("Expected a measure name");
        name = String(name);
        const options = from !== null && typeof from === "object";
        const { start, end, duration, detail } = options ? from : { start: from, end: to };
        const hasStart = start !== undefined;
        const hasEnd = end !== undefined;
        const hasDuration = duration !== undefined;
        if (options && (hasStart || hasEnd || hasDuration || detail !== undefined) &&
            (to !== undefined || (!hasStart && !hasEnd) || (hasStart && hasEnd && hasDuration))) {
          throw new TypeError("Invalid measure options");
        }
        const length = hasDuration ? timestamp(duration) : 0;
        const endMark = hasEnd ? end : to;
        const finish = endMark === undefined ? now() : resolve(endMark);
        const begin = hasStart ? resolve(start) : (hasDuration ? finish - length : 0);
        return record(name, "measure", begin, hasDuration ? length : finish - begin, detail);
      },
      getEntriesByName(name, type) {
        if (!arguments.length) throw new TypeError("Expected an entry name");
        name = String(name);
        if (type !== undefined) type = String(type);
        return (entries ?? []).filter((e) => e.name === name && (type === undefined || e.entryType === type))
          .sort((a, b) => a.startTime - b.startTime);
      },
      clearMarks(name) { clear("mark", name); },
      clearMeasures(name) { clear("measure", name); },
    };
  };
  Object.defineProperty(globalThis, "performance", {
    configurable: true, enumerable: true,
    get() {
      const value = makePerformance();
      Object.defineProperty(globalThis, "performance", { configurable: true, enumerable: true, value });
      return value;
    },
  });

  // ---- fetch (Fetch Standard) ----
  //
  // Made when a script first uses any of it. This side holds what scripts
  // see; whether a request may be made and how much of its response may be
  // read is decided by the engine (net/fetch.rs), out of the page's reach.

  let fetchApi = null;
  const fetching = () => (fetchApi ??= makeFetch());
  const makeFetch = () => {
    const INTERNAL = Symbol("internal");
    const immutable = new WeakSet();
    const TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

    // Fetch §5.2
    class Headers {
      // Pairs of a lowercase name and a value, in the order they were added.
      #list = [];
      constructor(init = undefined) {
        if (init == null) return;
        if (init instanceof Headers) {
          for (const [name, value] of init.#list) this.append(name, value);
        } else if (typeof init[Symbol.iterator] === "function") {
          for (const pair of init) {
            const [name, value, ...rest] = pair;
            if (value === undefined || rest.length > 0) throw new TypeError("Failed to construct 'Headers': Invalid value");
            this.append(name, value);
          }
        } else {
          for (const name of Object.keys(init)) this.append(name, init[name]);
        }
      }
      #check(name, value = "") {
        if (immutable.has(this)) throw new TypeError("Headers are immutable");
        name = String(name);
        if (!TOKEN.test(name)) throw new TypeError(`Invalid name`);
        value = String(value).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
        if (/[\0\n\r]/.test(value)) throw new TypeError(`Invalid value`);
        return [name.toLowerCase(), value];
      }
      append(name, value) {
        this.#list.push(this.#check(name, value));
      }
      delete(name) {
        [name] = this.#check(name);
        this.#list = this.#list.filter(([existing]) => existing !== name);
      }
      get(name) {
        name = String(name).toLowerCase();
        if (!TOKEN.test(name)) throw new TypeError(`Invalid name`);
        const values = this.#list.filter(([existing]) => existing === name).map(([, value]) => value);
        return values.length === 0 ? null : values.join(", ");
      }
      getSetCookie() {
        return this.#list.filter(([name]) => name === "set-cookie").map(([, value]) => value);
      }
      has(name) {
        return this.get(name) !== null;
      }
      set(name, value) {
        [name, value] = this.#check(name, value);
        const first = this.#list.findIndex(([existing]) => existing === name);
        if (first === -1) return void this.#list.push([name, value]);
        this.#list[first][1] = value;
        this.#list = this.#list.filter(([existing], index) => existing !== name || index === first);
      }
      // "sort and combine": by name, the values of one name joined.
      *entries() {
        const names = [...new Set(this.#list.map(([name]) => name))].sort();
        for (const name of names) yield [name, this.get(name)];
      }
      *keys() {
        for (const [name] of this.entries()) yield name;
      }
      *values() {
        for (const [, value] of this.entries()) yield value;
      }
      [Symbol.iterator]() {
        return this.entries();
      }
      forEach(callback, thisArg = undefined) {
        for (const [name, value] of this.entries()) callback.call(thisArg, value, name, this);
      }
    }

    // DOM §3.1, §3.2
    class AbortSignal extends EventTarget {
      #aborted = false;
      #reason = undefined;
      onabort = null;
      constructor(key) {
        if (key !== INTERNAL) throw new TypeError("Illegal constructor");
        super();
      }
      get aborted() {
        return this.#aborted;
      }
      get reason() {
        return this.#reason;
      }
      throwIfAborted() {
        if (this.#aborted) throw this.#reason;
      }
      [INTERNAL](reason) {
        if (this.#aborted) return;
        this.#aborted = true;
        this.#reason = reason === undefined ? new DOMException("signal is aborted without reason", "AbortError") : reason;
        const event = new Event("abort");
        if (typeof this.onabort === "function") this.onabort(event);
        this.dispatchEvent(event);
      }
      static abort(reason = undefined) {
        const signal = new AbortSignal(INTERNAL);
        signal[INTERNAL](reason);
        return signal;
      }
      static timeout(milliseconds) {
        const signal = new AbortSignal(INTERNAL);
        setTimeout(() => signal[INTERNAL](new DOMException("signal timed out", "TimeoutError")), milliseconds);
        return signal;
      }
    }
    class AbortController {
      #signal = new AbortSignal(INTERNAL);
      get signal() {
        return this.#signal;
      }
      abort(reason = undefined) {
        this.#signal[INTERNAL](reason);
      }
    }

    // ---- Bytes ----
    //
    // Between here and the engine, bytes travel as "binary strings": one
    // character for each byte. Bodies are kept that way too.
    const toBinary = (bytes) => {
      let binary = "";
      for (let at = 0; at < bytes.length; at += 8192) binary += String.fromCharCode.apply(null, bytes.subarray(at, at + 8192));
      return binary;
    };
    const fromBinary = (binary) => {
      const bytes = new Uint8Array(binary.length);
      for (let at = 0; at < binary.length; at++) bytes[at] = binary.charCodeAt(at);
      return bytes;
    };
    // The bytes of a BufferSource, as a binary string.
    const binaryOf = (source) => {
      if (source instanceof ArrayBuffer) return toBinary(new Uint8Array(source));
      if (ArrayBuffer.isView(source)) return toBinary(new Uint8Array(source.buffer, source.byteOffset, source.byteLength));
      return null;
    };
    // A surrogate without its other half is encoded as U+FFFD.
    const encodeUtf8 = (text) => call("utf8Encode", String(text).replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, "\ufffd"));
    // Encoding §6 "UTF-8 decode": a byte order mark at the start is dropped.
    const decodeUtf8 = (binary) => call("utf8Decode", binary, false, false);

    // Encoding §8. UTF-8 is the only encoding there is here (the decision of
    // #42), so that is the only label a decoder can be made for.
    class TextEncoder {
      get encoding() {
        return "utf-8";
      }
      encode(text = "") {
        return fromBinary(encodeUtf8(text));
      }
      encodeInto(text, destination) {
        let [read, written] = [0, 0];
        for (const character of String(text)) {
          const bytes = fromBinary(encodeUtf8(character));
          if (written + bytes.length > destination.length) break;
          destination.set(bytes, written);
          written += bytes.length;
          read += character.length;
        }
        return { read, written };
      }
    }
    class TextDecoder {
      #fatal;
      #ignoreBOM;
      // The bytes of a character that has not arrived whole (`stream`).
      #held = "";
      #started = false;
      constructor(label = "utf-8", options = {}) {
        if (!["utf-8", "utf8", "unicode-1-1-utf-8", "unicode11utf8", "unicode20utf8", "x-unicode20utf8"].includes(String(label).trim().toLowerCase())) {
          throw new RangeError(`Failed to construct 'TextDecoder': The encoding label provided ('${label}') is invalid.`);
        }
        this.#fatal = Boolean(options.fatal);
        this.#ignoreBOM = Boolean(options.ignoreBOM);
      }
      get encoding() {
        return "utf-8";
      }
      get fatal() {
        return this.#fatal;
      }
      get ignoreBOM() {
        return this.#ignoreBOM;
      }
      decode(input = undefined, options = {}) {
        let binary = this.#held + (input === undefined ? "" : (binaryOf(input) ?? ""));
        this.#held = "";
        if (options.stream) {
          // Keep back the start of a character whose end is still to come.
          let lead = binary.length - 1;
          while (lead >= 0 && lead > binary.length - 4 && (binary.charCodeAt(lead) & 0xc0) === 0x80) lead--;
          const first = lead >= 0 ? binary.charCodeAt(lead) : 0;
          const needed = first >= 0xf0 ? 4 : first >= 0xe0 ? 3 : first >= 0xc0 ? 2 : 1;
          if (lead >= 0 && binary.length - lead < needed) {
            this.#held = binary.slice(lead);
            binary = binary.slice(0, lead);
          }
        }
        const text = call("utf8Decode", binary, this.#fatal, this.#ignoreBOM || this.#started);
        this.#started = Boolean(options.stream) && (this.#started || binary.length > 0);
        return text;
      }
    }

    // ---- Streams ----
    //
    // Streams §4: default readers, piping, tee and async iteration.
    class ReadableStreamDefaultController {
      #stream;
      constructor(stream) {
        this.#stream = stream;
      }
      get desiredSize() {
        const state = this.#stream[INTERNAL];
        return state.error !== NONE ? null : state.closed ? 0 : state.highWaterMark - state.size;
      }
      enqueue(chunk) {
        const state = this.#stream[INTERNAL];
        if (state.closing || state.error !== NONE) throw new TypeError("Failed to execute 'enqueue' on 'ReadableStreamDefaultController': Cannot enqueue a chunk into a " + (state.error !== NONE ? "errored" : "closed") + " readable stream");
        const waiting = state.reads.shift();
        if (waiting) {
          waiting.resolve({ value: chunk, done: false });
        } else {
          let size = 1;
          try {
            size = Number(state.sizeOf(chunk));
          } catch (error) {
            this.error(error);
            throw error;
          }
          state.queue.push([chunk, size]);
          state.size += size;
        }
        state.pull();
      }
      close() {
        const state = this.#stream[INTERNAL];
        if (state.closing || state.error !== NONE) throw new TypeError("Failed to execute 'close' on 'ReadableStreamDefaultController': Cannot close a " + (state.error !== NONE ? "errored" : "closed") + " readable stream");
        state.closing = true;
        if (state.queue.length === 0) state.finish();
      }
      error(reason) {
        const state = this.#stream[INTERNAL];
        if (state.closed || state.error !== NONE) return;
        state.error = reason;
        state.queue = [];
        state.size = 0;
        for (const read of state.reads.splice(0)) read.reject(reason);
        state.settle?.reject(reason);
      }
    }
    // What no stream has as its error.
    const NONE = Symbol("no error");
    class ReadableStream {
      constructor(source = {}, strategy = {}) {
        if (source === null) throw new TypeError("Failed to construct 'ReadableStream': The provided value is not of type 'UnderlyingSource'.");
        if (source.type !== undefined) throw new TypeError("Failed to construct 'ReadableStream': byte streams are not supported");
        const controller = new ReadableStreamDefaultController(this);
        const state = (this[INTERNAL] = {
          queue: [],
          size: 0,
          highWaterMark: strategy.highWaterMark === undefined ? 1 : Number(strategy.highWaterMark),
          sizeOf: typeof strategy.size === "function" ? strategy.size : () => 1,
          reads: [],
          // The stream will end once its queue is empty; it has; with what error.
          closing: false,
          closed: false,
          error: NONE,
          reader: null,
          disturbed: false,
          started: false,
          pulling: false,
          again: false,
          // Asks the source for more, when more is wanted (Streams §4.9.3).
          pull: () => {
            if (!state.started || state.closing || state.error !== NONE) return;
            if (state.reads.length === 0 && state.highWaterMark - state.size <= 0) return;
            if (state.pulling) return void (state.again = true);
            state.pulling = true;
            let pulled;
            try {
              pulled = source.pull?.(controller);
            } catch (error) {
              return controller.error(error);
            }
            Promise.resolve(pulled).then(
              () => {
                state.pulling = false;
                if (state.again) {
                  state.again = false;
                  state.pull();
                }
              },
              (error) => controller.error(error),
            );
          },
          finish: () => {
            state.closed = true;
            for (const read of state.reads.splice(0)) read.resolve({ value: undefined, done: true });
            state.settle?.resolve(undefined);
          },
          cancel: (reason) => {
            state.disturbed = true;
            if (state.closed) return Promise.resolve(undefined);
            if (state.error !== NONE) return Promise.reject(state.error);
            state.queue = [];
            state.size = 0;
            state.closing = true;
            state.finish();
            return Promise.resolve()
              .then(() => source.cancel?.(reason))
              .then(() => undefined);
          },
        });
        Promise.resolve(source.start?.(controller)).then(
          () => {
            state.started = true;
            state.pull();
          },
          (error) => controller.error(error),
        );
      }
      get locked() {
        return this[INTERNAL].reader !== null;
      }
      cancel(reason = undefined) {
        if (this.locked) return Promise.reject(new TypeError("Failed to execute 'cancel' on 'ReadableStream': Cannot cancel a locked stream"));
        return this[INTERNAL].cancel(reason);
      }
      getReader(options = undefined) {
        if (options?.mode !== undefined) throw new TypeError("Failed to execute 'getReader' on 'ReadableStream': BYOB readers are not supported");
        return new ReadableStreamDefaultReader(this);
      }
      pipeThrough(pair, options = {}) {
        if (!(pair?.readable instanceof ReadableStream) || !(pair.writable instanceof WritableStream)
            || this.locked || pair.writable.locked) throw new TypeError("Invalid or locked stream");
        this.pipeTo(pair.writable, options).catch(() => {});
        return pair.readable;
      }
      async pipeTo(destination, options = {}) {
        if (!(destination instanceof WritableStream) || this.locked || destination.locked)
          throw new TypeError("Expected unlocked streams");
        const { preventClose, preventAbort, preventCancel, signal } = options;
        if (signal !== undefined && !(signal instanceof AbortSignal)) throw new TypeError("Invalid signal");
        const reader = this.getReader();
        const writer = destination.getWriter();
        // Keep only the current wait. Racing every chunk against the same
        // unresolved promise would retain a callback for every past read.
        let interrupt, stopped = NONE;
        const stop = reason => {
          stopped = reason;
          interrupt?.(reason);
        };
        const abort = () => stop(signal.reason);
        const wait = operation => new Promise((resolve, reject) => {
          interrupt = reject;
          operation.then(resolve, reject);
          if (stopped !== NONE) reject(stopped);
        });
        signal?.addEventListener("abort", abort);
        writer.closed.then(() => stop(new TypeError("Destination closed")), stop);
        let reading = true;
        try {
          if (signal?.aborted) throw signal.reason;
          while (true) {
            reading = false;
            await wait(writer.ready);
            reading = true;
            const { value, done } = await wait(reader.read());
            if (done) break;
            reading = false;
            await wait(writer.write(value));
          }
          if (!preventClose) await writer.close();
        } catch (error) {
          const shutdown = [];
          if (!preventCancel && (signal?.aborted || !reading || stopped !== NONE))
            shutdown.push(reader.cancel(error));
          if (!preventAbort && (signal?.aborted || (reading && stopped === NONE))) shutdown.push(writer.abort(error));
          await Promise.all(shutdown);
          throw error;
        } finally {
          interrupt = null;
          signal?.removeEventListener("abort", abort);
          reader.releaseLock();
          writer.releaseLock();
        }
      }
      tee() {
        const reader = this.getReader();
        const controllers = [];
        const cancelled = [false, false];
        let reading = false;
        const pull = () => {
          if (reading) return;
          reading = true;
          reader.read().then(
            ({ value, done }) => {
              reading = false;
              controllers.forEach((controller, index) => {
                if (cancelled[index]) return;
                if (done) controller.close();
                else controller.enqueue(value);
              });
            },
            (error) => controllers.forEach((controller) => controller.error(error)),
          );
        };
        const branch = (index) =>
          new ReadableStream({
            start(controller) {
              controllers[index] = controller;
            },
            pull,
            cancel(reason) {
              cancelled[index] = true;
              if (cancelled[1 - index]) return reader.cancel(reason);
            },
          });
        return [branch(0), branch(1)];
      }
      values(options = {}) {
        const reader = this.getReader();
        const finish = (result) => {
          reader.releaseLock();
          return result;
        };
        return {
          next: () =>
            reader.read().then(
              (result) => (result.done ? finish(result) : result),
              (error) => {
                reader.releaseLock();
                throw error;
              },
            ),
          return: (value) => {
            const done = options.preventCancel ? Promise.resolve() : reader.cancel(value);
            return done.then(() => finish({ value, done: true }));
          },
          [Symbol.asyncIterator]() {
            return this;
          },
        };
      }
      [Symbol.asyncIterator](options) {
        return this.values(options);
      }
      get [Symbol.toStringTag]() {
        return "ReadableStream";
      }
    }
    class ReadableStreamDefaultReader {
      #stream;
      #closed;
      constructor(stream) {
        if (!(stream instanceof ReadableStream)) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': parameter 1 is not of type 'ReadableStream'.");
        if (stream.locked) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': ReadableStreamDefaultReader constructor can only accept readable streams that are not yet locked to a reader");
        const state = stream[INTERNAL];
        this.#stream = stream;
        state.reader = this;
        this.#closed = new Promise((resolve, reject) => {
          if (state.closed) resolve(undefined);
          else if (state.error !== NONE) reject(state.error);
          else state.settle = { resolve, reject };
        });
        this.#closed.catch(() => {});
      }
      get closed() {
        return this.#closed;
      }
      read() {
        if (!this.#stream) return Promise.reject(new TypeError("This readable stream reader has been released and cannot be used to read from its previous owner stream"));
        const state = this.#stream[INTERNAL];
        state.disturbed = true;
        if (state.error !== NONE) return Promise.reject(state.error);
        if (state.queue.length > 0) {
          const [value, size] = state.queue.shift();
          state.size -= size;
          if (state.closing && state.queue.length === 0) state.finish();
          else state.pull();
          return Promise.resolve({ value, done: false });
        }
        if (state.closed) return Promise.resolve({ value: undefined, done: true });
        return new Promise((resolve, reject) => {
          state.reads.push({ resolve, reject });
          state.pull();
        });
      }
      cancel(reason = undefined) {
        if (!this.#stream) return Promise.reject(new TypeError("This readable stream reader has been released and cannot be used to cancel its previous owner stream"));
        return this.#stream[INTERNAL].cancel(reason);
      }
      releaseLock() {
        if (!this.#stream) return;
        const state = this.#stream[INTERNAL];
        const released = new TypeError("Releasing Default reader");
        for (const read of state.reads.splice(0)) read.reject(released);
        if (!state.closed && state.error === NONE) {
          state.settle?.reject(released);
          this.#closed = Promise.reject(released);
          this.#closed.catch(() => {});
        }
        state.settle = null;
        state.reader = null;
        this.#stream = null;
      }
    }

    // Streams §5. A write counts against the high water mark until its
    // promise settles. The sink sees at most one operation at a time.
    const deferred = () => {
      let resolve, reject;
      const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
      promise.catch(() => {});
      return { promise, resolve, reject };
    };
    class WritableStreamDefaultController {
      #abort = new AbortController();
      #fail;
      constructor(fail) { this.#fail = fail; }
      get signal() { return this.#abort.signal; }
      error(reason) { this.#fail(reason); }
      [INTERNAL](reason) { this.#abort.abort(reason); }
    }
    class WritableStream {
      constructor(sink = {}, strategy = {}) {
        if (sink.type !== undefined) throw new RangeError("Unsupported sink type");
        const mark = Number(strategy.highWaterMark ?? 1);
        if (!(mark >= 0)) throw new RangeError("Invalid high water mark");
        const state = this[INTERNAL] = {
          writer: null, size: 0, mark, closed: deferred(), ready: deferred(),
          error: NONE, closing: false, done: false,
        };
        if (mark > 0) state.ready.resolve();
        const fail = reason => {
          if (state.error !== NONE || state.done) return;
          state.error = reason;
          state.closed.reject(reason);
          state.ready.reject(reason);
          state.ready = deferred();
          state.ready.reject(reason);
        };
        const controller = new WritableStreamDefaultController(fail);
        let tail = Promise.resolve(sink.start?.(controller));
        tail.catch(fail);
        const enqueue = operation => {
          tail = tail.then(async () => {
            if (state.error !== NONE) throw state.error;
            await operation();
          });
          tail.catch(fail);
          return tail;
        };
        state.write = chunk => {
          if (state.error !== NONE) return Promise.reject(state.error);
          if (state.closing) return Promise.reject(new TypeError("Stream is closing"));
          let size;
          try {
            size = strategy.size ? Number(strategy.size(chunk)) : 1;
            if (!Number.isFinite(size) || size < 0) throw new RangeError("Invalid chunk size");
          } catch (error) {
            fail(error);
            return Promise.reject(error);
          }
          if (state.size < mark && state.size + size >= mark) state.ready = deferred();
          state.size += size;
          return enqueue(async () => {
            await sink.write?.(chunk, controller);
            state.size -= size;
            if (state.size < mark) state.ready.resolve();
          });
        };
        state.close = () => {
          if (state.error !== NONE) return Promise.reject(state.error);
          if (state.closing) return Promise.reject(new TypeError("Stream is closing"));
          state.closing = true;
          state.ready.resolve();
          return enqueue(async () => {
            await sink.close?.();
            state.done = true;
            state.closed.resolve();
          });
        };
        state.abort = async reason => {
          if (state.done || state.error !== NONE) return;
          controller[INTERNAL](reason);
          fail(reason);
          await tail.catch(() => {});
          await sink.abort?.(reason);
        };
      }
      get locked() { return this[INTERNAL].writer !== null; }
      getWriter() { return new WritableStreamDefaultWriter(this); }
      close() { return this.locked ? Promise.reject(new TypeError("Locked stream")) : this[INTERNAL].close(); }
      abort(reason) { return this.locked ? Promise.reject(new TypeError("Locked stream")) : this[INTERNAL].abort(reason); }
    }
    class WritableStreamDefaultWriter {
      #state;
      constructor(stream) {
        if (!(stream instanceof WritableStream) || stream.locked) throw new TypeError("Expected an unlocked writable stream");
        this.#state = stream[INTERNAL];
        this.#state.writer = this;
      }
      get desiredSize() {
        const s = this.#state;
        if (!s) throw new TypeError("Writer released");
        return s.error !== NONE ? null : s.done ? 0 : s.mark - s.size;
      }
      get ready() { return this.#state?.ready.promise ?? Promise.reject(new TypeError("Writer released")); }
      get closed() { return this.#state?.closed.promise ?? Promise.reject(new TypeError("Writer released")); }
      write(chunk) { return this.#state?.write(chunk) ?? Promise.reject(new TypeError("Writer released")); }
      close() { return this.#state?.close() ?? Promise.reject(new TypeError("Writer released")); }
      abort(reason) { return this.#state?.abort(reason) ?? Promise.reject(new TypeError("Writer released")); }
      releaseLock() {
        if (this.#state) this.#state.writer = this.#state = null;
      }
    }

    // Streams §6: backpressure from the readable side delays the next write.
    class TransformStreamDefaultController {
      #read;
      #write;
      #pressure;
      constructor(read, write, pressure) {
        this.#read = read;
        this.#write = write;
        this.#pressure = pressure;
      }
      get desiredSize() { return this.#read.desiredSize; }
      enqueue(value) {
        this.#read.enqueue(value);
        if (this.desiredSize <= 0) this.#pressure();
      }
      error(reason) { this.#read.error(reason); this.#write.error(reason); this.#pressure(false); }
      terminate() { this.#read.close(); this.#write.error(new TypeError("Transform terminated")); this.#pressure(false); }
    }
    class TransformStream {
      constructor(transformer = {}, writableStrategy = {}, readableStrategy = {}) {
        if (transformer.readableType !== undefined || transformer.writableType !== undefined)
          throw new RangeError("Unsupported transform type");
        let read, controller, pressure = deferred();
        const resume = () => { pressure?.resolve(); pressure = null; };
        this.readable = new ReadableStream({
          start(c) { read = c; },
          pull: resume,
          cancel(reason) { controller.error(reason); return transformer.cancel?.(reason); },
        }, { highWaterMark: 0, ...readableStrategy });
        const run = async operation => {
          try { await operation(); }
          catch (error) { controller.error(error); throw error; }
        };
        this.writable = new WritableStream({
          start(write) {
            controller = new TransformStreamDefaultController(read, write, (block = true) => {
              if (block) pressure ??= deferred();
              else resume();
            });
            write.signal.addEventListener("abort", resume);
            return run(() => transformer.start?.(controller));
          },
          write: chunk => run(async () => {
            if (pressure) await pressure.promise;
            if (transformer.transform) await transformer.transform(chunk, controller);
            else controller.enqueue(chunk);
          }),
          close: () => run(async () => { await transformer.flush?.(controller); read.close(); }),
          abort(reason) { read.error(reason); return transformer.cancel?.(reason); },
        }, writableStrategy);
      }
    }
    // Encoding §7: keep incomplete UTF-8 sequences and surrogate pairs
    // between chunks, flushing the last one when the stream closes.
    class TextDecoderStream {
      constructor(label, options) {
        const decoder = new TextDecoder(label, options);
        const emit = (text, c) => { if (text) c.enqueue(text); };
        const stream = new TransformStream({
          transform(chunk, c) {
            if (binaryOf(chunk) === null) throw new TypeError("Expected a buffer");
            emit(decoder.decode(chunk, { stream: true }), c);
          },
          flush(c) { emit(decoder.decode(), c); },
        });
        Object.assign(this, { readable: stream.readable, writable: stream.writable,
          encoding: decoder.encoding, fatal: decoder.fatal, ignoreBOM: decoder.ignoreBOM });
      }
    }
    class TextEncoderStream {
      constructor() {
        let held = "";
        const encoder = new TextEncoder();
        const stream = new TransformStream({
          transform(value, c) {
            let text = held + String(value);
            held = /[\ud800-\udbff]$/.test(text) ? text.slice(-1) : "";
            if (held) text = text.slice(0, -1);
            if (text) c.enqueue(encoder.encode(text));
          },
          flush(c) { if (held) c.enqueue(encoder.encode("\ufffd")); },
        });
        Object.assign(this, { readable: stream.readable, writable: stream.writable, encoding: encoder.encoding });
      }
    }

    // The bytes of a body, which may still be arriving: the pieces so far,
    // as binary strings, and whoever waits for more. Copies of a body share
    // it, each reading from the start.
    class Source {
      pieces = [];
      closed = false;
      error = NONE;
      #waiting = [];
      constructor(bytes = undefined) {
        if (bytes !== undefined) {
          if (bytes !== "") this.pieces.push(bytes);
          this.closed = true;
        }
      }
      push(piece) {
        this.pieces.push(piece);
        this.#wake();
      }
      close() {
        this.closed = true;
        this.#wake();
      }
      fail(error) {
        if (this.closed || this.error !== NONE) return;
        this.error = error;
        this.#wake();
      }
      #wake() {
        for (const resume of this.#waiting.splice(0)) resume();
      }
      // Resolves when there is something new: a piece after `seen`, the end, or an error.
      more(seen) {
        if (this.pieces.length > seen || this.closed || this.error !== NONE) return Promise.resolve();
        return new Promise((resolve) => this.#waiting.push(resolve));
      }
      // All of it, once it has all arrived.
      async whole() {
        while (!this.closed && this.error === NONE) await this.more(this.pieces.length);
        if (this.error !== NONE) throw this.error;
        return this.pieces.join("");
      }
      // A stream of Uint8Arrays that reads this.
      stream(exclusive = false) {
        let seen = 0;
        return new ReadableStream(
          {
            pull: async (controller) => {
              await this.more(seen);
              if (seen < this.pieces.length) {
                controller.enqueue(fromBinary(this.pieces[seen++]));
                // EventSource owns its response. No clone will need the
                // bytes already consumed on a long-lived connection.
                if (exclusive && seen === this.pieces.length) {
                  this.pieces.length = 0;
                  seen = 0;
                }
              } else if (this.error !== NONE) controller.error(this.error);
              else controller.close();
            },
          },
          { highWaterMark: 0 },
        );
      }
      // The source that a stream of a script's is: its chunks, as they come.
      static of(stream) {
        const source = new Source();
        const reader = stream.getReader();
        const next = () =>
          reader.read().then(({ value, done }) => {
            if (done) return source.close();
            const piece = binaryOf(value);
            if (piece === null) return source.fail(new TypeError("Received non-Uint8Array chunk"));
            source.push(piece);
            return next();
          });
        next().catch((error) => source.fail(error));
        return source;
      }
    }

    // File API §3 and §4.
    class Blob {
      #bytes = "";
      #type = "";
      constructor(parts = [], options = {}) {
        for (const part of parts) {
          if (part instanceof Blob) this.#bytes += part[INTERNAL]();
          else this.#bytes += binaryOf(part) ?? encodeUtf8(part);
        }
        const type = String(options.type ?? "");
        this.#type = /^[\x20-\x7e]*$/.test(type) ? type.toLowerCase() : "";
      }
      get size() {
        return this.#bytes.length;
      }
      get type() {
        return this.#type;
      }
      slice(start = 0, end = this.size, type = "") {
        const copy = new Blob([], { type });
        copy.#bytes = this.#bytes.slice(start, end);
        return copy;
      }
      text() {
        return Promise.resolve(decodeUtf8(this.#bytes));
      }
      arrayBuffer() {
        return Promise.resolve(fromBinary(this.#bytes).buffer);
      }
      bytes() {
        return Promise.resolve(fromBinary(this.#bytes));
      }
      stream() {
        return new Source(this.#bytes).stream();
      }
      [INTERNAL]() {
        return this.#bytes;
      }
      get [Symbol.toStringTag]() {
        return "Blob";
      }
    }
    class File extends Blob {
      #name;
      #lastModified;
      constructor(parts, name, options = {}) {
        if (arguments.length < 2) throw new TypeError("Failed to construct 'File': 2 arguments required.");
        super(parts, options);
        this.#name = String(name);
        this.#lastModified = options.lastModified === undefined ? Date.now() : Number(options.lastModified);
      }
      get name() {
        return this.#name;
      }
      get lastModified() {
        return this.#lastModified;
      }
      get webkitRelativePath() {
        return "";
      }
      get [Symbol.toStringTag]() {
        return "File";
      }
    }

    // XMLHttpRequest §5 Interface FormData.
    class FormData {
      #entries = [];
      constructor(form = undefined, submitter = null) {
        if (form === undefined) return;
        if (!(form instanceof Element) || form.localName !== "form") {
          throw new TypeError("Failed to construct 'FormData': parameter 1 is not of type 'HTMLFormElement'.");
        }
        // The controls that would be sent with the form. Files are not among them yet.
        const entries = JSON.parse(call("formEntries", form[ID], submitter?.[ID] ?? null));
        for (let at = 0; at < entries.length; at += 2) this.#entries.push([entries[at], entries[at + 1]]);
      }
      static #entry(name, value, filename) {
        if (value instanceof Blob && (!(value instanceof File) || filename !== undefined)) {
          value = new File([value], filename ?? (value instanceof File ? value.name : "blob"), { type: value.type });
        }
        return [String(name), value instanceof Blob ? value : String(value)];
      }
      append(name, value, filename = undefined) {
        this.#entries.push(FormData.#entry(name, value, filename));
      }
      set(name, value, filename = undefined) {
        const entry = FormData.#entry(name, value, filename);
        const first = this.#entries.findIndex(([key]) => key === entry[0]);
        if (first < 0) return void this.#entries.push(entry);
        this.#entries = this.#entries.filter(([key], index) => key !== entry[0] || index === first);
        this.#entries[this.#entries.findIndex(([key]) => key === entry[0])] = entry;
      }
      delete(name) {
        this.#entries = this.#entries.filter(([key]) => key !== String(name));
      }
      get(name) {
        return this.#entries.find(([key]) => key === String(name))?.[1] ?? null;
      }
      getAll(name) {
        return this.#entries.filter(([key]) => key === String(name)).map(([, value]) => value);
      }
      has(name) {
        return this.#entries.some(([key]) => key === String(name));
      }
      forEach(callback, thisArg = undefined) {
        for (const [name, value] of this.#entries.slice()) callback.call(thisArg, value, name, this);
      }
      *entries() {
        for (const [name, value] of this.#entries) yield [name, value];
      }
      *keys() {
        for (const [name] of this.#entries) yield name;
      }
      *values() {
        for (const [, value] of this.#entries) yield value;
      }
      [Symbol.iterator]() {
        return this.entries();
      }
      get [Symbol.toStringTag]() {
        return "FormData";
      }
    }
    // HTML §4.10.21.8 Multipart form data.
    const multipart = (form) => {
      let boundary = "----WebKitFormBoundary";
      const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
      for (let count = 0; count < 16; count++) boundary += letters[Math.floor(Math.random() * letters.length)];
      const escape = (name) => encodeUtf8(name.replace(/\r\n|\r|\n/g, "\r\n")).replace(/\n/g, "%0A").replace(/\r/g, "%0D").replace(/"/g, "%22");
      let bytes = "";
      for (const [name, value] of form) {
        bytes += `--${boundary}\r\nContent-Disposition: form-data; name="${escape(name)}"`;
        if (typeof value === "string") bytes += `\r\n\r\n${encodeUtf8(value.replace(/\r\n|\r|\n/g, "\r\n"))}\r\n`;
        else bytes += `; filename="${escape(value.name)}"\r\nContent-Type: ${value.type || "application/octet-stream"}\r\n\r\n${value[INTERNAL]()}\r\n`;
      }
      return { bytes: `${bytes}--${boundary}--\r\n`, type: `multipart/form-data; boundary=${boundary}` };
    };
    // The entries in a body of that type (Fetch §5.3, formData()).
    const parseForm = (bytes, contentType) => {
      const form = new FormData();
      const [essence, ...parameters] = String(contentType ?? "").split(";").map((part) => part.trim());
      if (essence.toLowerCase() === "application/x-www-form-urlencoded") {
        for (const [name, value] of new URLSearchParams(decodeUtf8(bytes))) form.append(name, value);
        return form;
      }
      const boundary = parameters.map((parameter) => /^boundary=("?)(.*)\1$/i.exec(parameter)?.[2]).find(Boolean);
      if (essence.toLowerCase() !== "multipart/form-data" || !boundary) throw new TypeError("Failed to fetch");
      const parts = `\r\n${bytes}`.split(`\r\n--${boundary}`);
      if (parts.length < 2 || !parts[parts.length - 1].startsWith("--")) throw new TypeError("Failed to fetch");
      for (const part of parts.slice(1, -1)) {
        const split = part.indexOf("\r\n\r\n");
        if (split < 0) throw new TypeError("Failed to fetch");
        const head = decodeUtf8(part.slice(0, split));
        const content = part.slice(split + 4);
        const unquote = (text) => text?.replace(/%0A/g, "\n").replace(/%0D/g, "\r").replace(/%22/g, '"');
        const name = unquote(/content-disposition:[^\r\n]*?[; ]name="([^"]*)"/i.exec(head)?.[1]);
        if (name === undefined) throw new TypeError("Failed to fetch");
        const filename = unquote(/content-disposition:[^\r\n]*?[; ]filename="([^"]*)"/i.exec(head)?.[1]);
        if (filename === undefined) {
          form.append(name, decodeUtf8(content));
        } else {
          const type = /content-type:[ \t]*([^\r\n]*)/i.exec(head)?.[1].trim() ?? "text/plain";
          form.append(name, new File([fromBinary(content)], filename, { type }));
        }
      }
      return form;
    };

    // What is a body already: of a response that is arriving, of a copy.
    class Raw {
      constructor(source) {
        this.source = source;
      }
    }
    // Fetch §5.3: what a script can give as a body, as the bytes to send and
    // the Content-Type it implies.
    const extractBody = (body) => {
      const whole = (bytes, type) => ({ source: new Source(bytes), type });
      if (body == null) return { source: null, type: null };
      if (body instanceof Raw) return { source: body.source, type: null };
      if (body instanceof ReadableStream) {
        if (body.locked || body[INTERNAL].disturbed) throw new TypeError("ReadableStream is locked or disturbed");
        return { source: Source.of(body), type: null };
      }
      if (body instanceof Blob) return whole(body[INTERNAL](), body.type || null);
      if (body instanceof FormData) {
        const { bytes, type } = multipart(body);
        return whole(bytes, type);
      }
      if (body instanceof URLSearchParams) return whole(encodeUtf8(String(body)), "application/x-www-form-urlencoded;charset=UTF-8");
      const binary = binaryOf(body);
      if (binary !== null) return whole(binary, null);
      return whole(encodeUtf8(body), "text/plain;charset=UTF-8");
    };

    // Fetch §5.3 "Body mixin". The body is a `Source` of bytes, or null.
    class Body {
      #source;
      #used = false;
      #stream = null;
      constructor(source) {
        this.#source = source;
      }
      get body() {
        if (this.#source === null) return null;
        return (this.#stream ??= this.#source.stream());
      }
      get bodyUsed() {
        return this.#used || Boolean(this.#stream?.[INTERNAL].disturbed);
      }
      // The bytes, once. Rejects like Chromium when they were read before.
      #consume() {
        if (this.bodyUsed || this.#stream?.locked) return Promise.reject(new TypeError("body stream already read"));
        if (this.#source === null) return Promise.resolve("");
        this.#used = true;
        return this.#source.whole();
      }
      text() {
        return this.#consume().then(decodeUtf8);
      }
      json() {
        return this.#consume().then(decodeUtf8).then(JSON.parse);
      }
      arrayBuffer() {
        return this.#consume().then((bytes) => fromBinary(bytes).buffer);
      }
      bytes() {
        return this.#consume().then(fromBinary);
      }
      blob() {
        return this.#consume().then((bytes) => new Blob([fromBinary(bytes)], { type: this.headers.get("content-type") ?? "" }));
      }
      formData() {
        return this.#consume().then((bytes) => parseForm(bytes, this.headers.get("content-type")));
      }
      // Hands the body over: to the engine to send it, or to a copy.
      [INTERNAL](keep = false) {
        if (this.bodyUsed || this.#stream?.locked) throw new TypeError("Cannot construct a Request with a Request object that has already been used.");
        if (!keep) this.#used = this.#source !== null;
        return this.#source;
      }
    }

    // Fetch §5.1, the "request-no-cors" guard: the headers a request to
    // another origin may carry without that origin's consent.
    const isSimpleHeader = (name, value) =>
      ["accept", "accept-language", "content-language"].includes(name) ||
      (name === "content-type" && ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"].includes(value.split(";")[0].trim().toLowerCase()));

    const METHODS = ["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"];

    // Fetch §5.4
    class Request extends Body {
      #url;
      #method;
      #headers;
      #mode;
      #credentials;
      #signal;
      #redirect;
      constructor(input, init = {}) {
        const from = input instanceof Request ? input : null;
        const redirect = init.redirect !== undefined ? String(init.redirect) : (from?.redirect ?? "follow");
        if (!["follow", "error", "manual"].includes(redirect)) {
          throw new TypeError(`Failed to construct 'Request': The provided value '${redirect}' is not a valid enum value of type RequestRedirect.`);
        }
        let method = init.method !== undefined ? String(init.method) : (from?.method ?? "GET");
        if (!TOKEN.test(method) || /^(connect|trace|track)$/i.test(method)) {
          throw new TypeError(`'${method}' HTTP method is unsupported.`);
        }
        if (METHODS.includes(method.toUpperCase())) method = method.toUpperCase();
        const mode = init.mode !== undefined ? String(init.mode) : (from?.mode ?? "cors");
        if (!["cors", "no-cors", "same-origin"].includes(mode)) {
          throw new TypeError(`Failed to construct 'Request': The provided value '${mode}' is not a valid enum value of type RequestMode.`);
        }
        if (mode === "no-cors" && !["GET", "HEAD", "POST"].includes(method)) {
          throw new TypeError(`'${method}' is unsupported in no-cors mode.`);
        }
        const credentials = init.credentials !== undefined ? String(init.credentials) : (from?.credentials ?? "same-origin");
        if (!["omit", "same-origin", "include"].includes(credentials)) {
          throw new TypeError(`Failed to construct 'Request': The provided value '${credentials}' is not a valid enum value of type RequestCredentials.`);
        }
        const headers = new Headers(init.headers !== undefined ? init.headers : from?.headers);
        if (mode === "no-cors") {
          for (const [name, value] of [...headers]) if (!isSimpleHeader(name, value)) headers.delete(name);
        }
        if (init.body instanceof ReadableStream && init.duplex !== "half") {
          throw new TypeError("Failed to construct 'Request': The `duplex` member must be specified for a request with a streaming body");
        }
        const { source: text, type } = init.body != null ? extractBody(init.body) : { source: from ? from[INTERNAL]() : null, type: null };
        if (text !== null && (method === "GET" || method === "HEAD")) {
          throw new TypeError("Request with GET/HEAD method cannot have body.");
        }
        if (type !== null && !headers.has("content-type")) headers.set("content-type", type);
        const signal = init.signal !== undefined ? init.signal : (from?.signal ?? null);
        if (signal !== null && !(signal instanceof AbortSignal)) {
          throw new TypeError("Failed to construct 'Request': member signal is not of type AbortSignal.");
        }
        let url;
        try {
          url = from ? from.url : call("resolve", String(input));
        } catch {
          throw new TypeError(`Failed to parse URL from ${input}`);
        }
        super(text);
        this.#url = url;
        this.#method = method;
        this.#headers = headers;
        this.#mode = mode;
        this.#credentials = credentials;
        this.#redirect = redirect;
        // A request always has a signal of its own, which follows the given one.
        this.#signal = new AbortSignal(INTERNAL);
        if (signal?.aborted) this.#signal[INTERNAL](signal.reason);
        else signal?.addEventListener("abort", () => this.#signal[INTERNAL](signal.reason));
      }
      get url() {
        return this.#url;
      }
      get method() {
        return this.#method;
      }
      get headers() {
        return this.#headers;
      }
      get mode() {
        return this.#mode;
      }
      get credentials() {
        return this.#credentials;
      }
      get signal() {
        return this.#signal;
      }
      get redirect() {
        return this.#redirect;
      }
      get cache() {
        return "default";
      }
      clone() {
        const copy = new Request(this.#url, { method: this.#method, headers: this.#headers, mode: this.#mode, credentials: this.#credentials, redirect: this.#redirect, signal: this.#signal });
        return this[INTERNAL](true) === null ? copy : new Request(copy, { body: new Raw(this[INTERNAL](true)) });
      }
    }

    // Fetch §5.5
    class Response extends Body {
      #type = "default";
      #url = "";
      #redirected = false;
      #status;
      #statusText;
      #headers;
      constructor(body = null, init = {}) {
        const internal = init[INTERNAL];
        const status = init.status !== undefined ? Number(init.status) : 200;
        if (!internal && !(status >= 200 && status <= 599)) {
          throw new RangeError(`Failed to construct 'Response': The status provided (${status}) is outside the range [200, 599].`);
        }
        const statusText = init.statusText !== undefined ? String(init.statusText) : "";
        const headers = new Headers(init.headers);
        const { source: text, type } = extractBody(body);
        if (text !== null && !init[INTERNAL] && [101, 103, 204, 205, 304].includes(status)) {
          throw new TypeError("Failed to construct 'Response': Response with null body status cannot have body");
        }
        if (type !== null && !headers.has("content-type")) headers.set("content-type", type);
        super(text);
        this.#status = status;
        this.#statusText = statusText;
        this.#headers = headers;
        if (internal) {
          this.#type = internal.type;
          this.#url = internal.url;
          this.#redirected = internal.redirected ?? false;
          immutable.add(headers);
        }
      }
      get type() {
        return this.#type;
      }
      get url() {
        return this.#url;
      }
      get redirected() {
        return this.#redirected;
      }
      get status() {
        return this.#status;
      }
      get ok() {
        return this.#status >= 200 && this.#status <= 299;
      }
      get statusText() {
        return this.#statusText;
      }
      get headers() {
        return this.#headers;
      }
      clone() {
        const init = { status: this.#status, statusText: this.#statusText, headers: this.#headers };
        init[INTERNAL] = { type: this.#type, url: this.#url, redirected: this.#redirected };
        const source = this[INTERNAL](true);
        return new Response(source === null ? null : new Raw(source), init);
      }
      static error() {
        const init = { status: 0 };
        init[INTERNAL] = { type: "error", url: "" };
        return new Response(null, init);
      }
      static json(data, init = {}) {
        const headers = new Headers(init.headers);
        if (!headers.has("content-type")) headers.set("content-type", "application/json");
        return new Response(JSON.stringify(data), { ...init, headers });
      }
    }

    // The requests that are under way, by the number the engine knows them by.
    const pending = new Map();
    let lastRequest = 0;

    // Fetch §5.6
    const fetch = (input, init = undefined) =>
      new Promise((resolve, reject) => {
        let request;
        try {
          request = new Request(input, init);
        } catch (error) {
          if (error instanceof TypeError) error.message = `Failed to execute 'fetch' on 'Window': ${error.message}`;
          throw error;
        }
        const signal = request.signal;
        if (signal.aborted) return reject(signal.reason);
        const id = ++lastRequest;
        pending.set(id, { resolve, reject });
        const headers = [...request.headers].map(([name, value]) => `${name}: ${value}\n`).join("");
        // A body that is a stream is sent once it has all been written.
        const source = request[INTERNAL]();
        const send = (bytes) => {
          if (pending.has(id)) call("fetch", id, request.method, request.url, headers, bytes, request.mode, request.credentials, request.redirect);
        };
        if (source === null) send(null);
        else if (source.closed) send(source.pieces.join(""));
        else source.whole().then(send, (error) => pending.delete(id) && reject(error));
        signal.addEventListener("abort", () => {
          // Before the response has begun the promise is rejected; after
          // that, the body breaks off.
          const waiting = pending.delete(id);
          const body = arriving.get(id);
          if (!waiting && !body) return;
          arriving.delete(id);
          call("abortFetch", id);
          if (waiting) reject(signal.reason);
          body?.fail(signal.reason);
        });
      });

    // HTML §9.2: parse an event stream as it arrives. A blank line
    // commits the ID even when there is no message to dispatch.
    class EventSource extends EventTarget {
      #url;
      #credentials;
      #state = 0;
      #retry = 3000;
      #last = "";
      #request;
      #timer;
      constructor(url, options = {}) {
        super();
        try { this.#url = new URL(url, locationObject.href).href; }
        catch { throw new DOMException("Invalid event source URL", "SyntaxError"); }
        this.#credentials = Boolean(options.withCredentials);
        this.#connect();
      }
      get url() { return this.#url; }
      get readyState() { return this.#state; }
      get withCredentials() { return this.#credentials; }
      close() {
        this.#state = 2;
        clearTimeout(this.#timer);
        this.#request?.abort();
      }
      async #connect() {
        this.#request = new AbortController();
        const headers = { Accept: "text/event-stream" };
        if (this.#last) headers["Last-Event-ID"] = this.#last;
        try {
          const response = await fetch(this.#url, {
            headers, signal: this.#request.signal, credentials: this.#credentials ? "include" : "same-origin",
          });
          if (this.#state === 2) return;
          const mime = response.headers.get("content-type")?.split(";")[0].trim().toLowerCase();
          if (response.status !== 200 || mime !== "text/event-stream") {
            this.close();
            this.dispatchEvent(new Event("error"));
            return;
          }
          this.#state = 1;
          this.dispatchEvent(new Event("open"));
          if (this.#state === 2) return;
          const origin = new URL(response.url).origin;
          let id = this.#last, type = "", data = "", pending = "", cr = false;
          const line = text => {
            if (!text) {
              this.#last = id;
              if (data) this.dispatchEvent(new (interfaceOf("MessageEvent"))(type || "message", {
                data: data.slice(0, -1), origin, lastEventId: id,
              }));
              data = type = "";
              return;
            }
            const colon = text.indexOf(":");
            const field = colon < 0 ? text : text.slice(0, colon);
            const value = colon < 0 ? "" : text.slice(colon + 1).replace(/^ /, "");
            if (field === "data") data += value + "\n";
            else if (field === "event") type = value;
            else if (field === "id" && !value.includes("\0")) id = value;
            else if (field === "retry" && /^\d+$/.test(value)) this.#retry = Math.min(Number(value), 2147483647);
          };
          const bytes = response[INTERNAL]().stream(true);
          for await (const chunk of bytes.pipeThrough(new TextDecoderStream())) {
            for (const c of chunk) {
              if (this.#state === 2) return;
              if (c === "\r" || c === "\n") {
                if (!cr || c !== "\n") line(pending);
                pending = "";
              } else pending += c;
              cr = c === "\r";
            }
          }
        } catch {
          // Fetch failures and interrupted responses reconnect just like EOF.
        }
        if (this.#state === 2) return;
        this.#state = 0;
        this.dispatchEvent(new Event("error"));
        if (this.#state !== 2) this.#timer = setTimeout(() => this.#connect(), this.#retry);
      }
    }
    for (const target of [EventSource, EventSource.prototype]) {
      Object.assign(target, { CONNECTING: 0, OPEN: 1, CLOSED: 2 });
    }
    for (const type of ["open", "message"]) {
      Object.defineProperty(EventSource.prototype, "on" + type, {
        configurable: true,
        get() { return currentHandler(this, type); },
        set(value) { handlerSlot(this, type, false).handler = typeof value === "function" ? value : null; },
      });
    }

    // The engine reports the outcome of a request.
    // The bodies of responses that are still arriving, by the same number.
    const arriving = new Map();
    const fetched = (id, type, status, statusText, url, headerLines, redirected) => {
      const request = pending.get(id);
      if (!pending.delete(id)) return;
      if (type === "error") return request.reject(new TypeError("Failed to fetch"));
      const headers = headerLines
        .split("\n")
        .filter((line) => line !== "")
        .map((line) => [line.slice(0, line.indexOf(": ")), line.slice(line.indexOf(": ") + 2)]);
      const init = { status, statusText, headers };
      init[INTERNAL] = { type, url, redirected };
      // Like Chromium, a response from the network has a body to read even
      // when its status says there is none. What scripts may not see has not.
      if (type === "opaque" || type === "opaqueredirect") return request.resolve(new Response(null, init));
      const body = new Source();
      arriving.set(id, body);
      request.resolve(new Response(new Raw(body), init));
    };
    // More of the body of a response has arrived; the body has ended, or
    // has broken off.
    const fetchedBody = (id, piece) => arriving.get(id)?.push(piece);
    const fetchedEnd = (id, failed) => {
      const body = arriving.get(id);
      arriving.delete(id);
      if (failed) body?.fail(new TypeError("network error"));
      else body?.close();
    };

    // ---- XMLHttpRequest (XMLHttpRequest Standard) ----
    //
    // On top of fetch: the same requests, with another way of telling how
    // they go. Not here: synchronous requests (the engine never waits), and
    // responses as documents (`responseXML`, `responseType = "document"`).
    const XHR_EVENTS = ["readystatechange", "loadstart", "progress", "abort", "error", "load", "timeout", "loadend"];
    class XMLHttpRequestEventTarget extends EventTarget {}
    for (const type of XHR_EVENTS) {
      const slot = Symbol(type);
      Object.defineProperty(XMLHttpRequestEventTarget.prototype, `on${type}`, {
        configurable: true,
        enumerable: true,
        get() {
          return this[slot]?.handler ?? null;
        },
        set(handler) {
          if (!this[slot]) {
            const held = (this[slot] = { handler: null });
            this.addEventListener(type, (event) => held.handler?.call(this, event));
          }
          this[slot].handler = typeof handler === "function" ? handler : null;
        },
      });
    }
    class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}
    class XMLHttpRequest extends XMLHttpRequestEventTarget {
      #state = 0;
      #method = "GET";
      #url = "";
      #headers = new Headers();
      #sending = false;
      #controller = null;
      #response = null;
      #received = "";
      #failed = false;
      #type = "";
      #timeout = 0;
      #timer = null;
      #credentials = false;
      #mime = null;
      #upload = new XMLHttpRequestUpload();
      #run = 0;
      get readyState() {
        return this.#state;
      }
      get upload() {
        return this.#upload;
      }
      get status() {
        return this.#response?.status ?? 0;
      }
      get statusText() {
        return this.#response?.statusText ?? "";
      }
      get responseURL() {
        return this.#response?.url ?? "";
      }
      get withCredentials() {
        return this.#credentials;
      }
      set withCredentials(value) {
        if (this.#state > 1 || this.#sending) throw new DOMException("Failed to set the 'withCredentials' property on 'XMLHttpRequest': The value may only be set if the object's state is UNSENT or OPENED.", "InvalidStateError");
        this.#credentials = Boolean(value);
      }
      get timeout() {
        return this.#timeout;
      }
      set timeout(value) {
        this.#timeout = Math.max(0, Number(value) || 0);
      }
      get responseType() {
        return this.#type;
      }
      set responseType(value) {
        if (this.#state >= 3) throw new DOMException("Failed to set the 'responseType' property on 'XMLHttpRequest': The response type cannot be set if the object's state is LOADING or DONE.", "InvalidStateError");
        if (["", "text", "json", "arraybuffer", "blob"].includes(value)) this.#type = value;
        else if (value === "document") console.warn("XMLHttpRequest: the response type \"document\" is not supported");
      }
      get responseText() {
        if (this.#type !== "" && this.#type !== "text") {
          throw new DOMException(`Failed to read the 'responseText' property from 'XMLHttpRequest': The value is only accessible if the object's 'responseType' is '' or 'text' (was '${this.#type}').`, "InvalidStateError");
        }
        return this.#state < 3 || this.#failed ? "" : decodeUtf8(this.#received);
      }
      get responseXML() {
        if (this.#type !== "") throw new DOMException("Failed to read the 'responseXML' property from 'XMLHttpRequest': The value is only accessible if the object's 'responseType' is '' or 'document'.", "InvalidStateError");
        return null;
      }
      get response() {
        if (this.#type === "" || this.#type === "text") return this.responseText;
        if (this.#state !== 4 || this.#failed) return null;
        if (this.#type === "arraybuffer") return fromBinary(this.#received).buffer;
        if (this.#type === "blob") return new Blob([fromBinary(this.#received)], { type: this.#mime ?? this.#response?.headers.get("content-type") ?? "" });
        try {
          return JSON.parse(decodeUtf8(this.#received));
        } catch {
          return null;
        }
      }
      open(method, url, async = true) {
        method = String(method);
        if (!TOKEN.test(method)) throw new DOMException(`Failed to execute 'open' on 'XMLHttpRequest': '${method}' is not a valid HTTP method.`, "SyntaxError");
        if (["CONNECT", "TRACE", "TRACK"].includes(method.toUpperCase())) throw new DOMException(`Failed to execute 'open' on 'XMLHttpRequest': '${method}' HTTP method is unsupported.`, "SecurityError");
        let target;
        try {
          target = call("resolve", String(url));
        } catch {
          throw new DOMException(`Failed to execute 'open' on 'XMLHttpRequest': Invalid URL`, "SyntaxError");
        }
        if (!async) throw new DOMException("Failed to execute 'open' on 'XMLHttpRequest': Synchronous requests are not supported.", "NotSupportedError");
        this.#stop();
        this.#method = METHODS.includes(method.toUpperCase()) ? method.toUpperCase() : method;
        this.#url = target;
        this.#headers = new Headers();
        this.#response = null;
        this.#received = "";
        this.#failed = false;
        this.#sending = false;
        if (this.#state !== 1) this.#change(1);
      }
      setRequestHeader(name, value) {
        if (this.#state !== 1 || this.#sending) throw new DOMException("Failed to execute 'setRequestHeader' on 'XMLHttpRequest': The object's state must be OPENED.", "InvalidStateError");
        try {
          this.#headers.append(name, value);
        } catch {
          throw new DOMException(`Failed to execute 'setRequestHeader' on 'XMLHttpRequest': '${name}' is not a valid HTTP header field name or value.`, "SyntaxError");
        }
      }
      overrideMimeType(mime) {
        if (this.#state >= 3) throw new DOMException("Failed to execute 'overrideMimeType' on 'XMLHttpRequest': MimeType cannot be overridden when the state is LOADING or DONE.", "InvalidStateError");
        this.#mime = String(mime);
      }
      getResponseHeader(name) {
        if (this.#state < 2 || this.#failed) return null;
        try {
          return this.#response?.headers.get(name) ?? null;
        } catch {
          return null;
        }
      }
      getAllResponseHeaders() {
        if (this.#state < 2 || this.#failed || !this.#response) return "";
        return [...this.#response.headers].map(([name, value]) => `${name}: ${value}\r\n`).join("");
      }
      #change(state) {
        this.#state = state;
        this.dispatchEvent(new Event("readystatechange"));
      }
      #progress(target, type, loaded = 0, total = 0, lengthComputable = false) {
        target.dispatchEvent(new (interfaceOf("ProgressEvent"))(type, { loaded, total, lengthComputable }));
      }
      // Gives up what is under way, without telling anybody.
      #stop() {
        this.#run++;
        clearTimeout(this.#timer);
        this.#controller?.abort();
        this.#controller = null;
      }
      // The request has ended badly: with "error", "abort" or "timeout".
      #fail(type) {
        this.#stop();
        this.#failed = true;
        this.#response = null;
        this.#received = "";
        this.#sending = false;
        this.#change(4);
        this.#progress(this, type);
        this.#progress(this, "loadend");
      }
      send(body = null) {
        if (this.#state !== 1 || this.#sending) throw new DOMException("Failed to execute 'send' on 'XMLHttpRequest': The object's state must be OPENED.", "InvalidStateError");
        const hasBody = body !== null && body !== undefined && this.#method !== "GET" && this.#method !== "HEAD";
        const run = ++this.#run;
        const controller = (this.#controller = new AbortController());
        this.#sending = true;
        let request;
        try {
          request = new Request(this.#url, {
            method: this.#method,
            headers: this.#headers,
            body: hasBody ? body : undefined,
            credentials: this.#credentials ? "include" : "same-origin",
            signal: controller.signal,
          });
        } catch (error) {
          this.#sending = false;
          throw error;
        }
        this.#progress(this, "loadstart");
        if (run !== this.#run) return;
        if (hasBody) {
          // When the body has been sent is not known here: the upload is
          // told that it went as soon as it is on its way.
          const size = request[INTERNAL](true)?.pieces.join("").length ?? 0;
          for (const type of ["loadstart", "progress", "load", "loadend"]) this.#progress(this.#upload, type, type === "loadstart" ? 0 : size, size, true);
          if (run !== this.#run) return;
        }
        if (this.#timeout > 0) this.#timer = setTimeout(() => run === this.#run && this.#fail("timeout"), this.#timeout);
        fetch(request).then(
          async (response) => {
            if (run !== this.#run) return;
            this.#response = response;
            this.#change(2);
            const source = response[INTERNAL](true);
            const length = Number(response.headers.get("content-length"));
            const known = response.headers.has("content-length") && !response.headers.has("content-encoding") && Number.isFinite(length);
            let seen = 0;
            while (source !== null && run === this.#run) {
              await source.more(seen);
              if (run !== this.#run) return;
              if (source.error !== NONE) return this.#fail("error");
              if (seen === source.pieces.length) break;
              this.#received += source.pieces.slice(seen).join("");
              seen = source.pieces.length;
              if (this.#state !== 3) this.#state = 3;
              this.dispatchEvent(new Event("readystatechange"));
              if (run !== this.#run) return;
              this.#progress(this, "progress", this.#received.length, known ? length : 0, known);
            }
            if (run !== this.#run) return;
            clearTimeout(this.#timer);
            this.#sending = false;
            this.#controller = null;
            // Like Chromium, a response without a body has no length to tell.
            const computable = known && this.#received.length > 0;
            const [loaded, total] = [this.#received.length, computable ? length : 0];
            this.#change(4);
            this.#progress(this, "load", loaded, total, computable);
            this.#progress(this, "loadend", loaded, total, computable);
          },
          () => run === this.#run && this.#fail("error"),
        );
      }
      abort() {
        const active = this.#sending || this.#state === 2 || this.#state === 3;
        if (active) this.#fail("abort");
        else this.#stop();
        // Without an event: the object is as good as new.
        if (this.#state === 4) this.#state = 0;
      }
    }
    for (const [name, value] of Object.entries({ UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 })) {
      for (const target of [XMLHttpRequest, XMLHttpRequest.prototype]) Object.defineProperty(target, name, { value, enumerable: true });
    }

    return { XMLHttpRequest, XMLHttpRequestUpload, XMLHttpRequestEventTarget, Headers, Request, Response, AbortController, AbortSignal, TextEncoder, TextDecoder, Blob, File, FormData, ReadableStream, ReadableStreamDefaultReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultController, WritableStreamDefaultWriter, TransformStream, TransformStreamDefaultController, TextEncoderStream, TextDecoderStream, EventSource, fetch, fetched, fetchedBody, fetchedEnd };
  };

  Object.defineProperty(globalThis, "fetch", {
    configurable: true,
    writable: true,
    value: (input, init = undefined) => fetching().fetch(input, init),
  });
  for (const name of ["Headers", "Request", "Response", "AbortController", "AbortSignal", "TextEncoder", "TextDecoder", "Blob", "File", "FormData", "ReadableStream", "ReadableStreamDefaultReader", "ReadableStreamDefaultController", "WritableStream", "WritableStreamDefaultController", "WritableStreamDefaultWriter", "TransformStream", "TransformStreamDefaultController", "TextEncoderStream", "TextDecoderStream", "EventSource", "XMLHttpRequest", "XMLHttpRequestUpload", "XMLHttpRequestEventTarget"]) {
    Object.defineProperty(globalThis, name, {
      configurable: true,
      get() {
        const value = fetching()[name];
        Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
        return value;
      },
      set(value) {
        Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
      },
    });
  }

  // ---- What the user does: focus, clicks, keys ----
  //
  // A document nobody acts on needs none of this, so it is made when the
  // first action arrives, or when a script first asks for something that
  // shares its state (focus, the selection of a text control, a click).

  let userActions = null;
  const user = () => (userActions ??= makeUserActions());
  const makeUserActions = () => {
    // ---- Focus (HTML §6.6) ----

    const isDisabled = (element) => ["button", "input", "select", "textarea"].includes(element.localName) && element.hasAttribute("disabled");
    // HTML §6.6.2 focusable areas, for the elements that are focusable by default.
    const isFocusable = (element) => {
      if (!(element instanceof Element) || !element.isConnected || isDisabled(element)) return false;
      if (element.hasAttribute("tabindex")) return true;
      // An editing host (HTML §6.8.1) takes the focus.
      if (element instanceof HTMLElement && editableState(element) !== "inherit" && element.isContentEditable) return true;
      if (element.localName === "a") return element.hasAttribute("href");
      if (element.localName === "input") return element.getAttribute("type")?.toLowerCase() !== "hidden";
      return ["button", "select", "textarea"].includes(element.localName);
    };
    // HTML §6.6.4 focus update steps: blur on what loses the focus, then focus
    // on what gains it.
    const moveFocus = (element) => {
      const old = focused();
      if (element) tabStart = element;
      if (old === element) {
        // The element may have the focus of a document that has none itself.
        if (element) embedder?.__kasumi.frameFocused(globalThis);
        return;
      }
      // A text control that was edited reports it when it loses the focus.
      if (old) commit(old);
      // The document in an iframe that loses the focus is told first.
      innerWindow(old)?.__kasumi.windowFocused(false);
      call("focus", element ? element[ID] : null);
      if (old) {
        old.dispatchEvent(new FocusEvent("blur", { relatedTarget: element }));
        old.dispatchEvent(new FocusEvent("focusout", { bubbles: true, relatedTarget: element }));
      }
      if (element && focused() === element) {
        // In the document around an iframe, the iframe is what has the focus.
        embedder?.__kasumi.frameFocused(globalThis);
        // An iframe passes the focus on to the window of its document.
        innerWindow(element)?.__kasumi.windowFocused(true);
        element.dispatchEvent(new FocusEvent("focus", { relatedTarget: old }));
        element.dispatchEvent(new FocusEvent("focusin", { bubbles: true, relatedTarget: old }));
      }
    };
    // The window the keys go to when this element has the focus: that of the
    // document in it, for an iframe whose document scripts here can reach.
    const innerWindow = (element) => (element?.localName === "iframe" ? call("frameWindow", element[ID]) : null);

    // ---- Activation behavior (DOM §2.7, HTML §6.4.4) ----

    // What a click does to this element by default, if anything: `before` runs
    // ahead of the listeners and returns how to take it back if they cancel the
    // click; `after` runs when they have not.
    const activation = (element) => {
      if (!(element instanceof Element) || isDisabled(element)) return null;
      const changed = () => {
        if (!element.isConnected) return;
        element.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
        element.dispatchEvent(new Event("change", { bubbles: true }));
      };
      switch (element.localName) {
        case "a":
          if (!element.hasAttribute("href")) return null;
          // HTML §4.6.2 Links created by a and area elements. Only navigations
          // of this context are followed.
          return {
            after() {
              const target = (element.getAttribute("target") ?? "").toLowerCase();
              if ((target === "" || target === "_self") && !element.hasAttribute("download")) {
                // A link whose URL does not parse leads nowhere.
                try {
                  go(element.getAttribute("href"));
                } catch {}
              }
            },
          };
        case "input":
          switch (element.getAttribute("type")?.toLowerCase()) {
            // HTML §4.10.5.1.15 Checkbox state
            case "checkbox":
              return {
                before() {
                  const was = element.checked;
                  element.checked = !was;
                  return () => (element.checked = was);
                },
                after: changed,
              };
            // HTML §4.10.5.1.16 Radio Button state
            case "radio":
              return {
                before() {
                  const group = radioGroup(element);
                  const was = group.find((radio) => radio.checked) ?? null;
                  for (const radio of group) radio.checked = radio === element;
                  return () => {
                    for (const radio of group) radio.checked = radio === was;
                  };
                },
                after: changed,
              };
          }
          if (["submit", "image"].includes(element.getAttribute("type")?.toLowerCase())) return { after: () => submit(formOf(element), element) };
          return {};
        case "button":
          // HTML §4.10.6 The button element: a submit button unless it says otherwise.
          if (["reset", "button"].includes((element.getAttribute("type") ?? "").toLowerCase())) return {};
          return { after: () => submit(formOf(element), element) };
        case "label":
          // HTML §4.10.4 The label element: a click on the label is a click on
          // its control, unless it was on interactive content inside the label.
          return {
            after(event) {
              const control = labeledControl(element);
              if (!control || isDisabled(control)) return;
              for (let node = event.target; node && node !== element; node = node.parentNode) {
                if (node === control || ["a", "button", "input", "select", "textarea"].includes(node.localName)) return;
              }
              // The user's click on a label also moves the focus to the control.
              if (event.isTrusted && isFocusable(control)) moveFocus(control);
              control.click();
            },
          };
      }
      return null;
    };
    const formOf = (node) => {
      while (node && node.localName !== "form") node = node.parentNode;
      return node ?? null;
    };
    // HTML §4.10.21.3 Form submission algorithm: the submit event, and
    // unless a listener cancels it, the engine sends the form and navigates
    // (js/form.rs). The controls are not validated first.
    const submit = (form, submitter) => {
      if (!form || !form.isConnected) return;
      if (!form.noValidate && !submitter?.formNoValidate && !validate(form, true)) return;
      const event = new (interfaceOf("SubmitEvent"))("submit", { bubbles: true, cancelable: true, submitter });
      if (fire(form, event)) call("submit", form[ID], submitter?.[ID] ?? null);
    };

    const radioGroup = (radio) => {
      const name = radio.getAttribute("name");
      if (!name) return [radio];
      const form = (node) => {
        while (node && node.localName !== "form") node = node.parentNode;
        return node;
      };
      const owner = form(radio);
      return [...(owner ?? document).querySelectorAll("input")].filter((other) => other.getAttribute("type")?.toLowerCase() === "radio" && other.getAttribute("name") === name && form(other) === owner);
    };
    const labeledControl = (label) => {
      const labelable = "button, input, meter, output, progress, select, textarea";
      if (label.hasAttribute("for")) {
        const control = document.getElementById(label.getAttribute("for"));
        return control?.matches(labelable) ? control : null;
      }
      return [...label.querySelectorAll(labelable)].find((control) => control.getAttribute("type")?.toLowerCase() !== "hidden") ?? null;
    };
    // ---- Pointer input ----

    const POINTER = { pointerId: 1, pointerType: "mouse", isPrimary: true };
    // Track the boundary path separately from the click target.
    let hovered = null;
    let lastClick = null;
    let detail = 1;
    let pressed = null;
    let mirrored = true;
    const mouseInit = (x, y, button, down) => ({
      ...modifiers,
      bubbles: true,
      cancelable: true,
      composed: true,
      view: globalThis,
      detail: 1,
      clientX: x,
      clientY: y,
      screenX: x,
      screenY: y,
      button,
      buttons: down ? [1, 4, 2][button] ?? 0 : 0,
    });
    // Dispatches an event that comes from the user. Returns false if it was cancelled.
    const fire = (target, event) => {
      event.isTrusted = true;
      return target.dispatchEvent(event);
    };

    // ---- Keyboard input ----

    const MODIFIERS = { Shift: "shiftKey", Control: "ctrlKey", Alt: "altKey", Meta: "metaKey" };
    const modifiers = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };
    // The element the space bar went down on.
    let spaced = null;
    // Where Tab continues from: what was last focused or clicked.
    let tabStart = null;
    // The legacy key codes of the keys that have one that is not their character's.
    const KEY_CODES = { Backspace: 8, Tab: 9, Enter: 13, Shift: 16, Control: 17, Alt: 18, Pause: 19, Escape: 27, " ": 32, PageUp: 33, PageDown: 34, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Insert: 45, Delete: 46, Meta: 91 };
    const keyEvent = (type, key, code) => {
      // keypress reports the character; the others the key, where letters count as capitals.
      const character = [...key].length === 1 ? key.codePointAt(0) : 0;
      const keyCode = type === "keypress" ? (key === "Enter" ? 13 : character) : (KEY_CODES[key] ?? (/^[a-z0-9]$/i.test(key) ? key.toUpperCase().charCodeAt(0) : 0));
      return new KeyboardEvent(type, { bubbles: true, cancelable: true, composed: true, view: globalThis, key, code, keyCode, charCode: type === "keypress" ? keyCode : 0, ...modifiers });
    };
    const isButton = (element) => element.localName === "button" || (element.localName === "input" && ["button", "submit", "reset", "image"].includes(element.getAttribute("type")?.toLowerCase()));
    const isToggle = (element) => element.localName === "input" && ["checkbox", "radio"].includes(element.getAttribute("type")?.toLowerCase());
    // The controls that hold text the user can edit (HTML §4.10.5.1.2 onwards).
    const TEXT_TYPES = ["text", "search", "tel", "url", "email", "password", "number"];
    const isTextControl = (element) => {
      if (isDisabled(element)) return false;
      if (element.localName === "textarea") return true;
      return element.localName === "input" && TEXT_TYPES.includes((element.getAttribute("type") ?? "text").toLowerCase() || "text");
    };

    // The selection of each text control, as offsets into its value. Without
    // one, the caret is at the end.
    const selections = new WeakMap();
    const selectionOf = (control) => {
      const length = call("value", control[ID]).length;
      const { start, end } = selections.get(control) ?? { start: length, end: length };
      return { start: Math.min(start, length), end: Math.min(end, length) };
    };
    const select = (control, start, end, anchor = start) => selections.set(control, { start: Math.min(start, end), end, anchor });
    // Clipboard API §8. Only a keyboard action has a private clipboard.
    const shortcut = (control, key) => {
      const value = call("value", control[ID]);
      const { start, end } = selectionOf(control);
      if (key === "a") return select(control, 0, value.length);
      const paste = key === "v";
      if (!paste && control.type === "password") return;
      let text = paste ? call("clipboard") : "";
      if (text === null) return;
      const event = new Event(paste ? "paste" : key === "x" ? "cut" : "copy", {
        bubbles: true, cancelable: true, composed: true,
      });
      const plain = type => /^(text|text\/plain)$/i.test(type);
      event.clipboardData = {
        getData(type) { return plain(type) ? text : ""; },
        setData(type, data) { if (!paste && plain(type)) text = String(data); },
        clearData() { if (!paste) text = ""; },
        get types() { return text ? ["text/plain"] : []; },
      };
      const allowed = fire(control, event);
      if (!paste && (!allowed || start !== end)) call("clipboard", allowed ? value.slice(start, end) : text);
      if (!allowed || control.hasAttribute("readonly")) return;
      if (paste && text) edit(control, text, true, "insertFromPaste");
      if (key === "x" && start !== end) edit(control, "Delete", false, "deleteByCut");
    };
    // The text controls the user has edited since they last reported a change.
    const edited = new WeakSet();
    const commit = (control) => {
      if (!edited.delete(control) || !control.isConnected) return;
      control.dispatchEvent(new Event("change", { bubbles: true }));
    };

    // What a key does in a text control (Input Events §5.1): beforeinput, the
    // change to the value, input.
    const edit = (control, key, typed, action) => {
      const multiline = control.localName === "textarea";
      const value = call("value", control[ID]);
      const { start, end } = selectionOf(control);
      let inputType;
      let next = null;
      let caret = start;
      if (typed) {
        inputType = action ?? "insertText";
        next = value.slice(0, start) + key + value.slice(end);
        caret = start + key.length;
      } else if (key === "Enter") {
        inputType = "insertLineBreak";
        if (multiline) {
          next = `${value.slice(0, start)}\n${value.slice(end)}`;
          caret = start + 1;
        }
      } else if (key === "Backspace" || key === "Delete") {
        inputType = action ?? (key === "Backspace" ? "deleteContentBackward" : "deleteContentForward");
        const from = start !== end || key === "Delete" ? start : Math.max(0, start - 1);
        const to = start !== end || key === "Backspace" ? end : Math.min(value.length, end + 1);
        next = value.slice(0, from) + value.slice(to);
        caret = from;
      } else {
        // Keep the anchor fixed while Shift moves the focus in either direction.
        if (modifiers.shiftKey && ["ArrowLeft", "ArrowRight", "Home", "End"].includes(key)) {
          const anchor = Math.min(selections.get(control)?.anchor ?? start, value.length);
          const focus = anchor === start ? end : start;
          const next = { ArrowLeft: focus - 1, ArrowRight: focus + 1, Home: 0, End: value.length }[key];
          const pos = Math.max(0, Math.min(value.length, next));
          select(control, Math.min(anchor, pos), Math.max(anchor, pos), anchor);
          return;
        }
        // Keys that only move the caret.
        const moved = { ArrowLeft: start !== end ? start : start - 1, ArrowRight: start !== end ? end : end + 1, Home: 0, End: value.length }[key];
        if (moved !== undefined) select(control, Math.max(0, Math.min(value.length, moved)), Math.max(0, Math.min(value.length, moved)));
        return;
      }
      const data = typed ? key : null;
      const allowed = fire(control, new InputEvent("beforeinput", { bubbles: true, cancelable: true, composed: true, inputType, data }));
      const writable = !control.hasAttribute("readonly");
      if (allowed && writable && next !== null && next !== value) {
        call("setValue", control[ID], next);
        if (control.hasAttribute("pattern")) engine.syncPatterns();
        select(control, caret, caret);
        edited.add(control);
        fire(control, new InputEvent("input", { bubbles: true, composed: true, inputType, data }));
      }
      // HTML §4.10.21.2 Implicit submission: Enter in a single-line field.
      if (allowed && key === "Enter" && !multiline) {
        commit(control);
        const form = formOf(control);
        if (!form) return;
        const controls = [...form.querySelectorAll("button, input")];
        const button = controls.find((other) => !isDisabled(other) && (other.localName === "button" ? !["reset", "button"].includes((other.getAttribute("type") ?? "").toLowerCase()) : ["submit", "image"].includes(other.getAttribute("type")?.toLowerCase())));
        if (button) fire(button, new PointerEvent("click", { bubbles: true, cancelable: true, composed: true, view: globalThis, ...modifiers, ...POINTER }));
        else if (controls.filter((other) => other.localName === "input" && isTextControl(other)).length === 1) submit(form, null);
      }
    };

    // What a key does in an editing host (`contenteditable`): beforeinput,
    // the change to the document, input (Input Events §5.2). Only plain
    // text is edited here: characters go in and come out at the caret, and
    // Enter starts a new block. What Chromium does is in
    // tests/bidi/contenteditable.test.ts; merging blocks, formatting and
    // `execCommand` are not there (docs/engine.md, "キーボード").
    const editContent = (target, key, typed) => {
      let host = target;
      while (host.parentNode instanceof HTMLElement && host.parentNode.isContentEditable) host = host.parentNode;
      const selection = ranges().selection;
      const inside = (node) => node && (node === host || host.contains(node));
      // Without a caret in the host, the keys go to its start.
      if (!selection.rangeCount || !inside(selection.anchorNode) || !inside(selection.focusNode)) selection.collapse(host, 0);
      const range = selection.getRangeAt(0);
      const plain = editableState(host) === "plaintext-only";
      const inputType = typed ? "insertText" : { Enter: modifiers.shiftKey || plain ? "insertLineBreak" : "insertParagraph", Backspace: "deleteContentBackward", Delete: "deleteContentForward" }[key];
      if (!inputType) return moveCaret(host, selection, key);
      const data = typed ? key : null;
      const targetRanges = [new (interfaceOf("StaticRange"))({ startContainer: range.startContainer, startOffset: range.startOffset, endContainer: range.endContainer, endOffset: range.endOffset })];
      if (!fire(target, new InputEvent("beforeinput", { bubbles: true, cancelable: true, composed: true, inputType, data, targetRanges }))) return;
      // A listener may have moved the caret, or taken the host away.
      if (!host.isConnected || !selection.rangeCount || !inside(selection.anchorNode)) return;
      const live = selection.getRangeAt(0);
      const selected = !live.collapsed;
      if (selected) live.deleteContents();
      const keepsSpaces = /^(pre|pre-wrap|break-spaces)$/.test(resolvedStyle(host, "white-space"));
      if (inputType === "insertText") insertText(host, selection, key, keepsSpaces);
      else if (inputType === "insertLineBreak") plain ? insertText(host, selection, "\n", true) : insertBreak(host, selection);
      else if (inputType === "insertParagraph") insertParagraph(host, selection);
      else if (!selected && !deleteCharacter(host, selection, inputType === "deleteContentBackward")) return;
      if (inputType.startsWith("delete")) tidy(host, selection);
      fire(target, new InputEvent("input", { bubbles: true, composed: true, inputType, data }));
    };
    const isBreak = (node) => node instanceof Element && node.localName === "br";
    const isText = (node) => node?.nodeType === 3;
    // The text node and offset the caret is at, making a text node where
    // there is none: the caret goes into the elements it is in front of.
    const caretText = (host, selection) => {
      let { anchorNode: node, anchorOffset: offset } = selection;
      if (isText(node)) return [node, offset];
      for (;;) {
        const next = node.childNodes[offset];
        if (!(next instanceof Element) || isBreak(next) || !next.isContentEditable || next.childNodes.length === 0) break;
        node = next;
        offset = 0;
      }
      const before = node.childNodes[offset - 1];
      const after = node.childNodes[offset];
      if (isText(after)) return [after, 0];
      if (isText(before)) return [before, before.data.length];
      // A lone br only keeps an empty block open: the text takes its place.
      if (node.childNodes.length === 1 && isBreak(node.firstChild)) node.firstChild.remove();
      const text = document.createTextNode("");
      node.insertBefore(text, node.childNodes[offset] ?? null);
      return [text, 0];
    };
    const SPACE = /[ \u00a0]/;
    const insertText = (host, selection, text, keepsSpaces) => {
      let [node, offset] = caretText(host, selection);
      // Text that is only white space shows nothing: what is typed replaces it.
      if (!keepsSpaces && /^[ \t\n]+$/.test(node.data)) {
        node.data = "";
        offset = 0;
      }
      node.insertData(offset, text);
      offset += text.length;
      // Spaces that would collapse are kept apart with no-break spaces, as
      // Chromium does: each run next to what was typed alternates, and ends
      // in a plain space, or in a no-break space where no text follows it.
      if (!keepsSpaces) {
        let from = offset - text.length;
        let to = offset;
        while (from > 0 && SPACE.test(node.data[from - 1])) from--;
        while (to < node.data.length && SPACE.test(node.data[to])) to++;
        const fixed = node.data.slice(from, to).replace(/[ \u00a0]+/g, (run, at) => {
          const atEnd = from + at + run.length === node.data.length;
          const atStart = from + at === 0 && !node.previousSibling;
          return [...run].map((_, i) => (((run.length - 1 - i) % 2 === 0) === atEnd || (i === 0 && atStart) ? "\u00a0" : " ")).join("");
        });
        if (fixed !== node.data.slice(from, to)) node.replaceData(from, to - from, fixed);
      }
      selection.collapse(node, offset);
    };
    // Shift+Enter: a br at the caret, and one more where nothing follows it,
    // so that the new line shows.
    const insertBreak = (host, selection) => {
      const range = selection.getRangeAt(0);
      const br = document.createElement("br");
      range.insertNode(br);
      if (!br.nextSibling || (isText(br.nextSibling) && br.nextSibling.data === "" && !br.nextSibling.nextSibling)) br.after(document.createElement("br"));
      selection.collapse(br.parentNode, [...br.parentNode.childNodes].indexOf(br) + 1);
    };
    const BLOCKS = ["p", "div", "li", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre"];
    // Enter: what follows the caret in its block moves to a new block after
    // it. Text right in the host has no block: what follows goes into a div.
    const insertParagraph = (host, selection) => {
      const range = selection.getRangeAt(0);
      let block = range.startContainer;
      while (block !== host && !(block instanceof Element && BLOCKS.includes(block.localName))) block = block.parentNode;
      const rest = document.createRange();
      rest.setStart(range.startContainer, range.startOffset);
      rest.setEnd(block, block.childNodes.length);
      const moved = rest.extractContents();
      const made = document.createElement(block === host ? "div" : block.localName);
      made.appendChild(moved);
      // Splitting a text node at its end leaves empty text on either side.
      while (isText(made.firstChild) && made.firstChild.data === "") made.firstChild.remove();
      if (isText(range.startContainer) && range.startContainer.data === "") range.startContainer.remove();
      const empty = (element) => element.textContent === "" && !element.querySelector("br, img, hr, input, canvas, iframe");
      if (empty(made)) made.replaceChildren(document.createElement("br"));
      if (block === host) host.appendChild(made);
      else {
        if (empty(block)) block.replaceChildren(document.createElement("br"));
        block.after(made);
      }
      let first = made;
      while (first.firstChild && !isBreak(first.firstChild)) first = first.firstChild;
      selection.collapse(first, 0);
    };
    // The text nodes of the host, in tree order.
    const textsOf = (host) => {
      const walker = document.createTreeWalker(host, 4);
      const texts = [];
      while (walker.nextNode()) texts.push(walker.currentNode);
      return texts;
    };
    // Backspace and Delete with nothing selected: one character, or the br
    // next to the caret. Answers whether anything went.
    const deleteCharacter = (host, selection, backward) => {
      let { anchorNode: node, anchorOffset: offset } = selection;
      if (!isText(node)) {
        const next = node.childNodes[backward ? offset - 1 : offset];
        if (isBreak(next) && node.childNodes.length > 1) {
          next.remove();
          selection.collapse(node, backward ? offset - 1 : offset);
          return true;
        }
        if (!isText(next)) return false;
        [node, offset] = [next, backward ? next.data.length : 0];
      }
      if (backward ? offset === 0 : offset === node.data.length) {
        const beside = backward ? node.previousSibling : node.nextSibling;
        if (isBreak(beside)) {
          beside.remove();
          return true;
        }
        // The neighbouring text of the same block; blocks are not merged.
        const texts = textsOf(host);
        const other = texts[texts.indexOf(node) + (backward ? -1 : 1)];
        if (!other || other.parentNode !== node.parentNode || other.data === "") return false;
        [node, offset] = [other, backward ? other.data.length : 0];
      }
      // A character outside the basic plane is two code units.
      const pair = (at) => /[\ud800-\udbff]/.test(node.data[at] ?? "") && /[\udc00-\udfff]/.test(node.data[at + 1] ?? "");
      const count = pair(backward ? offset - 2 : offset) ? 2 : 1;
      const from = backward ? offset - count : offset;
      node.deleteData(from, count);
      selection.collapse(node, from);
      return true;
    };
    // After a deletion: text nodes that are empty go, and a block that is
    // left with nothing gets the br that keeps it open.
    const tidy = (host, selection) => {
      const { anchorNode: node } = selection;
      if (isText(node) && node.data === "") {
        const parent = node.parentNode;
        const at = [...parent.childNodes].indexOf(node);
        node.remove();
        selection.collapse(parent, at);
      }
      const block = selection.anchorNode;
      if (block instanceof Element && block.childNodes.length === 0) {
        block.appendChild(document.createElement("br"));
        selection.collapse(block, 0);
      }
    };
    // The arrow keys, Home and End: the caret moves over the text of the host.
    const moveCaret = (host, selection, key) => {
      if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(key)) return;
      const texts = textsOf(host);
      if (texts.length === 0) return;
      let { anchorNode: node, anchorOffset: offset } = selection;
      if (!selection.isCollapsed && key.startsWith("Arrow")) {
        const range = selection.getRangeAt(0);
        return key === "ArrowLeft" ? selection.collapse(range.startContainer, range.startOffset) : selection.collapse(range.endContainer, range.endOffset);
      }
      if (!isText(node)) {
        const next = node.childNodes[offset];
        const from = texts.find((text) => next && (text === next || next.contains(text))) ?? null;
        [node, offset] = from ? [from, 0] : [texts.at(-1), texts.at(-1).data.length];
      }
      const index = texts.indexOf(node);
      if (key === "Home") return selection.collapse(node, 0);
      if (key === "End") return selection.collapse(node, node.data.length);
      if (key === "ArrowLeft") {
        if (offset > 0) return selection.collapse(node, offset - 1);
        const previous = texts[index - 1];
        if (previous) selection.collapse(previous, previous.data.length);
      } else {
        if (offset < node.data.length) return selection.collapse(node, offset + 1);
        const next = texts[index + 1];
        if (next) selection.collapse(next, 0);
      }
    };

    // HTML §6.6.3 Sequential focus navigation: positive tabindex values first,
    // in their order, then everything else in tree order.
    const moveFocusByTab = (backwards) => {
      const index = (element) => (element.hasAttribute("tabindex") ? Number.parseInt(element.getAttribute("tabindex"), 10) || 0 : 0);
      const all = [...document.querySelectorAll("*")];
      const stops = all.filter((element) => isFocusable(element) && index(element) >= 0);
      const rendered = new Set(ids(call("rendered", stops.map((element) => element[ID]).join(","))));
      const order = stops.filter((element) => rendered.has(element[ID]));
      order.sort((a, b) => (index(a) || Infinity) - (index(b) || Infinity));
      if (backwards) order.reverse();
      let next;
      if (!tabStart || !tabStart.isConnected) next = order[0];
      else if (order.includes(tabStart)) next = order[order.indexOf(tabStart) + 1];
      else {
        // From something that is not a stop itself: the next stop after it in the tree.
        const position = all.indexOf(tabStart);
        next = order.find((element) => index(element) === 0 && (backwards ? all.indexOf(element) < position : all.indexOf(element) > position));
      }
      // Past the last stop, the focus leaves the document; the next Tab starts over.
      moveFocus(next ?? null);
      if (!next) tabStart = null;
      else if (isTextControl(next)) select(next, 0, call("value", next[ID]).length);
    };

    return {
      isFocusable,
      moveFocus,
      activation,
      selectionOf,
      select,
      submit,
      // The wheel turned over the element with this id, or over nothing
      // that is laid out (UI Events §3.7.2). Unless a listener cancels the
      // event, the document scrolls by as much: nothing else scrolls (#67).
      wheel(id, x, y, deltaX, deltaY) {
        const target = id < 0 ? (document.documentElement ?? document) : wrap(id);
        const init = { ...mouseInit(x, y, 0, false), detail: 0, deltaX, deltaY };
        if (fire(target, new (interfaceOf("WheelEvent"))("wheel", init))) scrollDocument([deltaX, deltaY], true);
      },
      // Pointer Events §4.2 and UI Events §3.5. The non-bubbling boundary
      // events visit only the part of each path outside the common ancestor.
      pointerMove(id, x, y, buttons) {
        // Where nothing is laid out, the pointer is over the root element.
        const target = id < 0 ? document.documentElement : wrap(id);
        const from = hovered;
        hovered = target;
        const path = (node, other) => {
          const result = [];
          for (; node && !node.contains(other); node = node.parentElement) result.push(node);
          return result;
        };
        const send = (pointer, element, suffix, relatedTarget = null) => {
          if (!element || (!pointer && buttons && !mirrored)) return;
          const bubbles = suffix !== "enter" && suffix !== "leave";
          const init = { ...mouseInit(x, y, pointer ? -1 : 0, false), buttons, detail: 0,
            bubbles, cancelable: bubbles, composed: bubbles, relatedTarget };
          fire(element, pointer
            ? new PointerEvent("pointer" + suffix, { ...init, ...POINTER, pressure: buttons ? 0.5 : 0 })
            : new MouseEvent("mouse" + suffix, init));
        };
        if (target !== from) {
          const oldPath = path(from, target);
          const newPath = path(target, from).reverse();
          for (const pointer of [true, false]) {
            send(pointer, from, "out", target);
            for (const element of oldPath) send(pointer, element, "leave", target);
            send(pointer, target, "over", from);
            for (const element of newPath) send(pointer, element, "enter", from);
          }
        }
        send(true, target, "move");
        send(false, target, "move");
      },
      // A mouse button went down over the element with this id (HTML §6.6.4
      // Focus, UI Events §3.5 Mouse events, Pointer Events §4.2).
      pointerDown(id, x, y, button) {
        call("keyboardFocus", false);
        const target = wrap(id);
        pressed = target;
        detail = button === 0 && lastClick?.target === target && Date.now() - lastClick.time < 500
          && Math.abs(x - lastClick.x) <= 2 && Math.abs(y - lastClick.y) <= 2 ? lastClick.detail + 1 : 1;
        lastClick = null;
        const init = { ...mouseInit(x, y, button, true), detail };
        // Cancelling pointerdown suppresses the mouse events that mirror the
        // pointer. A disabled control gets the pointer events and nothing else.
        mirrored = fire(target, new PointerEvent("pointerdown", { ...init, ...POINTER, detail: 0, pressure: 0.5 }));
        const focus = mirrored && !isDisabled(target) && fire(target, new MouseEvent("mousedown", init));
        if (button === 2) fire(target, new PointerEvent("contextmenu", { ...init, ...POINTER, detail: 0 }));
        if (!focus) return;
        // By default, the press moves the focus to what was pressed, or away.
        let receiver = target;
        while (receiver && !isFocusable(receiver)) receiver = receiver.parentNode;
        moveFocus(receiver instanceof Element ? receiver : null);
        tabStart = target;
        // The caret goes where the click was; without text geometry, to the end.
        if (receiver instanceof Element && isTextControl(receiver)) selections.delete(receiver);
      },
      // A key went down (UI Events §3.7 Keyboard events, Input Events).
      // `held`: for the document of an iframe, the modifiers that are down
      // according to the document around it. The keys of one keyboard go to
      // whichever document has the focus, so a modifier can go down in one
      // and up in another.
      keyDown(key, code, held) {
        if (held) Object.assign(modifiers, held);
        if (key in MODIFIERS) modifiers[MODIFIERS[key]] = true;
        const target = focused() ?? document.body ?? document.documentElement;
        // The keys of a tab go to the document that has the focus.
        const inner = innerWindow(target);
        if (inner) return inner.__kasumi.keyDown(key, code, modifiers);
        if (!modifiers.ctrlKey && !modifiers.metaKey && !modifiers.altKey) call("keyboardFocus", true);
        spaced = null;
        if (!fire(target, keyEvent("keydown", key, code))) return;
        if (key === "Tab") return moveFocusByTab(modifiers.shiftKey);
        const typed = [...key].length === 1 && !modifiers.ctrlKey && !modifiers.metaKey;
        const link = target.localName === "a" && target.hasAttribute("href");
        // keypress is only for keys that produce characters; Chromium leaves it out for Enter on a link.
        if ((typed || (key === "Enter" && !link)) && !fire(target, keyEvent("keypress", key, code))) return;
        if (isTextControl(target)) {
          if ((modifiers.ctrlKey || modifiers.metaKey) && !modifiers.altKey && /^[acxv]$/i.test(key)) return shortcut(target, key.toLowerCase());
          return edit(target, key, typed);
        }
        if (target.isContentEditable) return editContent(target, key, typed);
        if (key === " ") spaced = target;
        else if (key === "Enter" && (link || isButton(target))) fire(target, new PointerEvent("click", { bubbles: true, cancelable: true, composed: true, view: globalThis, ...modifiers, ...POINTER }));
      },
      keyUp(key, code, held) {
        if (held) Object.assign(modifiers, held);
        if (key in MODIFIERS) modifiers[MODIFIERS[key]] = false;
        const target = focused() ?? document.body ?? document.documentElement;
        const inner = innerWindow(target);
        if (inner) return inner.__kasumi.keyUp(key, code, modifiers);
        fire(target, keyEvent("keyup", key, code));
        // The space bar clicks buttons and toggles when it is released.
        if (key === " " && spaced === target && (isButton(target) || isToggle(target))) {
          fire(target, new PointerEvent("click", { bubbles: true, cancelable: true, composed: true, view: globalThis, ...modifiers, ...POINTER }));
        }
        spaced = null;
      },
      // A mouse button came up over the element with this id. A click follows
      // on the element that saw both the press and the release.
      pointerUp(id, x, y, button) {
        const target = wrap(id);
        // Like Chromium: no click if what was pressed has been taken out of
        // the document since.
        const from = pressed;
        pressed = null;
        const init = { ...mouseInit(x, y, button, false), detail };
        fire(target, new PointerEvent("pointerup", { ...init, ...POINTER, detail: 0 }));
        if (mirrored && !isDisabled(target)) fire(target, new MouseEvent("mouseup", init));
        if (!from) return;
        let common = from;
        while (common && !common.contains(target)) common = common.parentNode;
        if (!(common instanceof Element) || isDisabled(common)) return;
        if (button !== 0) return fire(common, new PointerEvent("auxclick", { ...init, ...POINTER }));
        lastClick = { target: common, time: Date.now(), x, y, detail };
        fire(common, new PointerEvent("click", { ...init, ...POINTER }));
        if (detail === 2) fire(common, new MouseEvent("dblclick", init));
      },
    };
  };

  // What the engine calls into.
  // HTML §4.12.1.1: a script element a script puts into the document runs
  // then, once: an inline one at once, an external one when it has arrived.
  const STARTED = Symbol("already started");
  const runInserted = (nodes) => {
    for (const node of nodes) {
      if (!(node instanceof Element)) continue;
      for (const script of ids(call("scripts", node[ID])).map(wrap)) {
        const type = (script.getAttribute("type") ?? "").trim().toLowerCase();
        const classic = ["", "text/javascript", "application/javascript", "module"].includes(type) && type !== "module";
        if (script[STARTED] || !classic) continue;
        if (script.hasAttribute("src")) {
            script[STARTED] = true;
            call("loadScript", script[ID]);
            continue;
        }
        if (script.textContent === "") continue;
        script[STARTED] = true;
        const outer = internals.currentScript;
        internals.currentScript = script;
        try {
          (0, eval)(script.textContent);
        } catch (error) {
          reportError(error);
        }
        internals.currentScript = outer;
      }
    }
  };

  // ---- Custom elements (HTML §4.13) ----
  //
  // Autonomous custom elements: a page's class becomes the interface of
  // the elements with its name. Made when a script first asks for
  // `customElements`; a page that never does pays nothing on its DOM
  // operations. Customized built-in elements (`extends`), form-associated
  // ones and `adoptedCallback` are not here (#129).
  let customElementsMade = null;
  const customElementsApi = () => (customElementsMade ??= makeCustomElements());
  const makeCustomElements = () => {
    const byName = new Map();
    const byConstructor = new Map();
    // The promises of whenDefined for names not defined yet.
    const waiting = new Map();
    // What each element is: its definition, or "failed" when its constructor threw.
    const states = new WeakMap();
    let selector = "";
    // HTML §4.13.3 valid custom element name.
    const VALID = /^[a-z][-.0-9_a-z\u00b7\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u037d\u037f-\u1fff\u200c\u200d\u203f\u2040\u2070-\u218f\u2c00-\u2fef\u3001-\ud7ff\uf900-\ufdcf\ufdf0-\ufffd]*-[-.0-9_a-z\u00b7\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u037d\u037f-\u1fff\u200c\u200d\u203f\u2040\u2070-\u218f\u2c00-\u2fef\u3001-\ud7ff\uf900-\ufdcf\ufdf0-\ufffd]*$/;
    const RESERVED = ["annotation-xml", "color-profile", "font-face", "font-face-src", "font-face-uri", "font-face-format", "font-face-name", "missing-glyph"];
    const isValid = (name) => VALID.test(name) && !RESERVED.includes(name);
    const fail = (method, message, name) => new DOMException(`Failed to execute '${method}' on 'CustomElementRegistry': ${message}`, name);
    const definitionOf = (element) => (element instanceof HTMLElement && element.namespaceURI === HTML_NAMESPACE ? byName.get(element.localName) : undefined);
    const react = (element, definition, name, args) => {
      const callback = definition.callbacks[name];
      if (!callback) return;
      try {
        callback.apply(element, args);
      } catch (error) {
        reportError(error);
      }
    };
    // Runs the constructor on an element that exists (HTML §4.13.5
    // upgrades): `super()` in it answers with this element.
    const construct = (element, definition) => {
      states.set(element, definition);
      definition.stack.push(element);
      try {
        const made = Reflect.construct(definition.constructor, []);
        if (made !== element) throw new TypeError("The custom element constructor returned a different element.");
        return true;
      } catch (error) {
        states.set(element, "failed");
        Object.setPrototypeOf(element, HTMLElement.prototype);
        reportError(error);
        return false;
      } finally {
        definition.stack.pop();
      }
    };
    const upgrade = (element, definition) => {
      if (states.has(element) || !construct(element, definition)) return;
      for (const name of element.getAttributeNames()) {
        if (definition.observed.has(name)) react(element, definition, "attributeChangedCallback", [name, null, element.getAttribute(name), null]);
      }
      if (element.isConnected) react(element, definition, "connectedCallback", []);
    };
    // The elements with a defined name among `nodes` and what is in them.
    const candidates = (nodes, connectedOnly) => {
      const found = [];
      if (selector === "") return found;
      for (const node of nodes) {
        if (!(node instanceof Element) || (connectedOnly && !node.isConnected)) continue;
        if (byName.has(node.localName)) found.push(node);
        found.push(...node.querySelectorAll(selector));
      }
      return found;
    };
    class CustomElementRegistry {
      constructor(key) {
        if (key !== KEY) throw new TypeError("Illegal constructor");
      }
      define(name, constructor, options) {
        if (typeof constructor !== "function") throw new TypeError("Failed to execute 'define' on 'CustomElementRegistry': parameter 2 is not of type 'Function'.");
        try {
          Reflect.construct(Object, [], constructor);
        } catch {
          throw new TypeError("Failed to execute 'define' on 'CustomElementRegistry': The callback provided as parameter 2 is not a constructor.");
        }
        name = String(name);
        if (!isValid(name)) throw fail("define", `"${name}" is not a valid custom element name`, "SyntaxError");
        if (byName.has(name)) throw fail("define", `the name "${name}" has already been used with this registry`, "NotSupportedError");
        if (byConstructor.has(constructor)) throw fail("define", "this constructor has already been used with this registry", "NotSupportedError");
        // Customized built-in elements are not supported (#129): saying so
        // is better than elements that silently stay what they were.
        if (options?.extends !== undefined) throw fail("define", "customized built-in elements are not supported", "NotSupportedError");
        const prototype = constructor.prototype;
        if (prototype === null || typeof prototype !== "object") throw new TypeError("Failed to execute 'define' on 'CustomElementRegistry': constructor prototype is not an object");
        const callbacks = {};
        for (const callback of ["connectedCallback", "disconnectedCallback", "adoptedCallback", "attributeChangedCallback"]) {
          const value = prototype[callback];
          if (value === undefined) continue;
          if (typeof value !== "function") throw new TypeError(`Failed to execute 'define' on 'CustomElementRegistry': The provided value for '${callback}' is not a function.`);
          callbacks[callback] = value;
        }
        const observed = new Set(callbacks.attributeChangedCallback ? [...(constructor.observedAttributes ?? [])].map(String) : []);
        const definition = { name, constructor, callbacks, observed, stack: [] };
        byName.set(name, definition);
        byConstructor.set(constructor, definition);
        selector = [...byName.keys()].map((defined) => defined.replace(/[^-_a-z0-9]/g, (character) => `\\${character}`)).join(",");
        // The parser stops at elements with this name from now on.
        call("customDefined", name);
        // The elements that are in the document already, in tree order.
        for (const element of document.querySelectorAll(name)) if (definitionOf(element)) upgrade(element, definition);
        waiting.get(name)?.resolve(constructor);
        waiting.delete(name);
      }
      get(name) {
        return byName.get(String(name))?.constructor;
      }
      getName(constructor) {
        return byConstructor.get(constructor)?.name ?? null;
      }
      whenDefined(name) {
        name = String(name);
        if (!isValid(name)) return Promise.reject(fail("whenDefined", `"${name}" is not a valid custom element name`, "SyntaxError"));
        if (byName.has(name)) return Promise.resolve(byName.get(name).constructor);
        if (!waiting.has(name)) {
          const entry = {};
          entry.promise = new Promise((resolve) => (entry.resolve = resolve));
          waiting.set(name, entry);
        }
        return waiting.get(name).promise;
      }
      upgrade(root) {
        if (!(root instanceof Node)) throw new TypeError("Failed to execute 'upgrade' on 'CustomElementRegistry': parameter 1 is not of type 'Node'.");
        api.upgradeTree(root);
      }
      get [Symbol.toStringTag]() {
        return "CustomElementRegistry";
      }
    }
    const api = {
      CustomElementRegistry,
      registry: new CustomElementRegistry(KEY),
      is: (element) => typeof states.get(element) === "object",
      // `new` on a class that extends HTMLElement, and `super()` in the
      // constructor of an element that is being upgraded.
      construct(target) {
        const definition = byConstructor.get(target);
        if (!definition) throw new TypeError("Illegal constructor");
        let element;
        if (definition.stack.length) {
          element = definition.stack.at(-1);
          if (element === null) throw new TypeError("Illegal constructor: this element is already constructed");
          definition.stack[definition.stack.length - 1] = null;
        } else {
          element = wrap(call("createElement", definition.name));
          states.set(element, definition);
        }
        Object.setPrototypeOf(element, target.prototype);
        return element;
      },
      // document.createElement: the constructor runs at once; when it
      // throws, the element is an unknown one.
      created(element) {
        const definition = definitionOf(element);
        if (!definition) return element;
        if (!construct(element, definition)) Object.setPrototypeOf(element, interfaceOf("HTMLUnknownElement").prototype);
        return element;
      },
      upgradeTree(root) {
        for (const element of candidates([root], false)) {
          const definition = definitionOf(element);
          if (definition) upgrade(element, definition);
        }
      },
      // The parser put `element` into the tree with its attributes, and
      // waits before it goes on to what is in it. In HTML §13.2.6.1 the
      // constructor runs first, on an element without attributes that is
      // not in the tree yet, so both are taken back for as long as it runs.
      parsed(element) {
        const definition = definitionOf(element);
        if (!definition || states.has(element)) return;
        const id = element[ID];
        const attributes = element.getAttributeNames().map((name) => [name, call("attributeValue", id, name)]);
        const [parent, next] = [element.parentNode, element.nextSibling];
        call("remove", id);
        for (const [name] of attributes) call("removeAttributeExact", id, name);
        const constructed = construct(element, definition);
        for (const [name, value] of attributes) {
          call("setAttribute", id, name, value);
          if (constructed && definition.observed.has(name)) react(element, definition, "attributeChangedCallback", [name, null, value, null]);
        }
        call("insertBefore", parent[ID], id, next === null ? null : next[ID]);
        if (constructed) react(element, definition, "connectedCallback", []);
      },
      attribute(element, name, oldValue) {
        const definition = states.get(element);
        if (typeof definition !== "object" || !definition.observed.has(name)) return;
        react(element, definition, "attributeChangedCallback", [name, oldValue, element.getAttribute(name), null]);
      },
      // The custom elements that are about to leave the document with `nodes`.
      leaving: (nodes) => candidates(nodes, true).filter((element) => typeof states.get(element) === "object"),
      left(elements) {
        for (const element of elements) react(element, states.get(element), "disconnectedCallback", []);
      },
      // `nodes` were inserted: what is in the document now is told, or upgraded.
      connected(nodes) {
        for (const element of candidates(nodes, true)) {
          const state = states.get(element);
          if (typeof state === "object") react(element, state, "connectedCallback", []);
          else if (state === undefined && definitionOf(element)) upgrade(element, definitionOf(element));
        }
      },
    };
    customs = api;
    return api;
  };
  // Secure Contexts §3.1: https, and this machine. A document without an
  // address of its own (about:blank in an iframe) is what the document
  // around it is.
  Object.defineProperty(globalThis, "isSecureContext", {
    configurable: true,
    enumerable: true,
    get() {
      const { protocol, hostname } = location();
      if (["https:", "wss:", "file:"].includes(protocol)) return true;
      if (protocol === "about:" || protocol === "data:") return Boolean(embedder?.isSecureContext);
      return hostname === "localhost" || hostname.endsWith(".localhost") || /^127(\.\d+){3}$/.test(hostname) || hostname === "[::1]";
    },
  });
  Object.defineProperty(globalThis, "customElements", {
    configurable: true,
    enumerable: true,
    get: () => customElementsApi().registry,
  });

  // Most pages have no transition handlers. Check body attributes as well
  // as listeners before creating the event's interface for this realm.
  const watchesWindow = type => {
    materialize(windowTarget, type);
    return listeners.get(windowTarget)?.has(type) || ("on" + type) in globalThis;
  };
  const engine = {
    // An external script has run (`ok`), or could not be fetched.
    scriptLoaded(id, ok) {
      wrap(id).dispatchEvent(new Event(ok ? "load" : "error"));
    },
    // The style sheet of an inserted link is in (`ok`), or could not be fetched.
    sheetLoaded(id, ok) {
      if (!wrappers.has(id) && call("getAttribute", id, ok ? "onload" : "onerror") === null &&
          !listeners.has(document) && !listeners.has(windowTarget)) return;
      wrap(id).dispatchEvent(new Event(ok ? "load" : "error"));
    },
    // The parser has put a custom element into the tree and waits: its
    // children come after its reactions have run.
    customParsed(id) {
      customs?.parsed(wrap(id));
    },
    parserAdded() {
      const records = ids(call("parserAdditions"));
      if (!records.length) return;
      syncWindowNames();
      for (let i = 0; i < records.length; i += 4) {
        queueRecord(wrap(records[i]), {
          type: "childList", addedNodes: [wrap(records[i + 1])],
          previousSibling: records[i + 2] ? wrap(records[i + 2]) : null,
          nextSibling: records[i + 3] ? wrap(records[i + 3]) : null,
        });
      }
    },
    setCurrentScript(id) {
      if (id !== null) syncWindowNames();
      internals.currentScript = id === null ? null : wrap(id);
      if (id !== null) internals.currentScript[STARTED] = true;
    },
    // HTML §4.2.5.3: schedule the first valid declarative refresh after load.
    refresh() {
      for (const meta of queryAll(document, 'meta[http-equiv="refresh" i][content]')) {
        const match = /^\s*(\d+)(?:\.\d*)?(?:(?:\s*[,;]\s*|\s+)(?:url\s*=\s*)?(.*))?$/i.exec(meta.getAttribute("content"));
        if (!match) continue;
        const delay = Number(match[1]) * 1000;
        if (!Number.isSafeInteger(delay)) continue;
        let url = match[2]?.trim();
        if (url && /^['"]/.test(url)) url = url.slice(1).split(url[0])[0];
        if (url) {
          try { url = new URL(url, locationObject.href); } catch { continue; }
          if (!["http:", "https:"].includes(url.protocol)) continue;
        }
        schedule(() => url ? go(url.href, true) : locationObject.reload(), delay, false, []);
        break;
      }
    },
    // HTML §6.6.7: flush autofocus candidates once stylesheets are ready.
    autofocus() {
      const elements = queryAll(document, "[autofocus]");
      if (!elements.length || focused() || document.querySelector(":target")) return;
      const candidates = elements.filter(element =>
        !element.closest("[inert], dialog:not([open]), [popover]") && user().isFocusable(element));
      if (!candidates.length) return;
      const [first] = ids(call("rendered", candidates.map(element => element[ID]).join(",")));
      if (first !== undefined) user().moveFocus(wrap(first));
    },
    setReadyState(state) {
      if (state === "interactive") syncWindowNames();
      internals.readyState = state;
      document.dispatchEvent(new Event("readystatechange"));
    },
    // Input is followed by a frame, as it is within 16 ms in a browser that
    // draws: the animation callbacks that wait run now, together, as those
    // of one frame do (HTML §8.1.7.3 "update the rendering"). Those they
    // request wait for the next frame. Pages fold what the user did into
    // one change per frame, and would lose all but the first of several
    // keys otherwise.
    produceFrame() {
      const waiting = [...timers].filter(([, timer]) => timer.frame).sort((a, b) => a[0] - b[0]);
      for (const [id, timer] of waiting) {
        if (!timers.delete(id)) continue;
        try {
          timer.callback(...timer.args);
        } catch (error) {
          reportError(error);
        }
      }
      // Keys go on to the document of the iframe that has the focus.
      const element = focused();
      if (element?.localName === "iframe") innerWindow(element)?.__kasumi.produceFrame();
    },
    // Runs one of the timers that are due and returns the milliseconds until
    // the next one, -1 if none is pending, or -2 if more of those that were
    // due together wait: the engine then calls again at once. A timer is a
    // task of its own (HTML §8.1.7.3): the microtasks it queues run when
    // this returns, before the next timer.
    // `frames`: whether animation frames are produced. Without, their
    // callbacks stay pending, as in a tab that is not shown.
    runTimers(frames) {
      // A posted message is a task of its own too.
      if (postedMessages?.length && dueTimers.length === 0) {
        postedMessages.shift()();
        return 0;
      }
      const runs = (timer) => frames || !timer.frame;
      if (dueTimers.length === 0) {
        const now = Date.now();
        const due = [...timers].filter(([, timer]) => timer.time <= now && runs(timer)).sort((a, b) => a[1].time - b[1].time || a[0] - b[0]);
        dueTimers = due.map(([id]) => id);
      }
      while (dueTimers.length > 0) {
        const id = dueTimers.shift();
        const timer = timers.get(id);
        // An earlier callback may have cleared this one.
        if (!timer) continue;
        if (timer.interval === null) timers.delete(id);
        else timer.time = Date.now() + timer.interval;
        try {
          if (typeof timer.callback === "function") timer.callback(...timer.args);
          else (0, eval)(String(timer.callback));
        } catch (error) {
          reportError(error);
        }
        break;
      }
      if (dueTimers.some((id) => timers.has(id))) return -2;
      dueTimers = [];
      let next = Infinity;
      for (const timer of timers.values()) if (runs(timer)) next = Math.min(next, timer.time);
      if (postedMessages?.length) return 0;
      if (idleCallbacks?.size) {
        runIdle(next);
        if (idleCallbacks.size) return 0;
      }
      return next === Infinity ? -1 : Math.max(0, next - Date.now());
    },
    fire(target, type, bubbles) {
      (target === "window" ? windowTarget : document).dispatchEvent(new Event(type, { bubbles }));
    },
    // What a script element's code threw, or the script of a worker.
    uncaught(error) {
      reportError(error);
    },
    // An element of the document in one of this document's iframes has taken
    // the focus: here, the iframe has it now (HTML §6.6.4). The iframe
    // itself is sent no focus event.
    frameFocused(window) {
      const iframe = engine.frameElement(window);
      const old = focused();
      if (!iframe || old === iframe) return;
      if (old?.localName === "iframe") call("frameWindow", old[ID])?.__kasumi.windowFocused(false);
      call("focus", iframe[ID]);
      embedder?.__kasumi.frameFocused(globalThis);
      if (old) {
        old.dispatchEvent(new FocusEvent("blur", { relatedTarget: null }));
        old.dispatchEvent(new FocusEvent("focusout", { bubbles: true, relatedTarget: null }));
      }
      window.__kasumi.windowFocused(true);
    },
    // The iframe this document is shown in has gained or lost the focus of
    // the document around it (HTML §6.6.4): the window is told, and what
    // had the focus in here loses it, as in Chromium.
    windowFocused(on) {
      if (!on && focused()) user().moveFocus(null);
      windowTarget.dispatchEvent(new FocusEvent(on ? "focus" : "blur"));
    },
    // Whether the iframe that shows the document of `window` has the focus.
    frameHasFocus(window) {
      return focused() === engine.frameElement(window) && document.hasFocus();
    },
    // The iframe of this document that shows the document of `window`.
    frameElement(window) {
      for (const iframe of document.getElementsByTagName("iframe")) if (call("frameWindow", iframe[ID]) === window) return iframe;
      return null;
    },
    becomeWorker,
    // In a worker: a message from its owner.
    workerMessage(text) {
      const event = new (interfaceOf("MessageEvent"))("message");
      event.data = deserializeState(text);
      event.isTrusted = true;
      windowTarget.dispatchEvent(event);
    },
    // A worker of this realm has said something (see `makeWorkers`).
    workerSaid(number, kind, text) {
      workers?.said(number, kind, text);
    },
    // The document is shown for another entry of the history now: after a
    // navigation to a fragment, or going back or forward within the
    // document. `state` is what that entry stores. Like Chromium, popstate
    // comes in both cases, and before hashchange.
    traversed(state, from, to) {
      forget();
      historyState = { value: deserializeState(state) };
      windowTarget.dispatchEvent(new (interfaceOf("PopStateEvent"))("popstate", { state: historyState.value }));
      const page = (url) => url.split("#")[0];
      if (from !== to && page(from) === page(to)) {
        windowTarget.dispatchEvent(new (interfaceOf("HashChangeEvent"))("hashchange", { oldURL: from, newURL: to }));
      }
    },
    // The document has been scrolled since it was last told (CSSOM View §5
    // "run the scroll steps"): one event, at the document, however many moves.
    scrolled: () => document.dispatchEvent(new Event("scroll", { bubbles: true })),
    // The document has changed, and it has targets of an observer. As in a
    // rendering update (HTML §8.1.7.3), the sizes come before the intersections.
    checkObservers() {
      resizeApi?.check();
      intersectionApi?.check();
    },
    // HTML §7.4: a replaced document is discarded, never cached.
    beforeUnload() {
      if (watchesWindow("beforeunload")) windowTarget.dispatchEvent(new Event("beforeunload", { cancelable: true }));
    },
    pageHide() {
      if (watchesWindow("pagehide")) {
        windowTarget.dispatchEvent(new (interfaceOf("PageTransitionEvent"))("pagehide", { bubbles: true, cancelable: true }));
      }
      internals.hidden = true;
      if (listeners.get(document)?.has("visibilitychange") || watchesWindow("visibilitychange")) {
        document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
      }
    },
    pageShow() {
      if (watchesWindow("pageshow")) {
        windowTarget.dispatchEvent(new (interfaceOf("PageTransitionEvent"))("pageshow", { bubbles: true, cancelable: true }));
      }
    },
    // Another document has changed a storage area that this one shares.
    storageChanged(session, key, oldValue, newValue, url) {
      const storageArea = session ? globalThis.sessionStorage : globalThis.localStorage;
      windowTarget.dispatchEvent(new (interfaceOf("StorageEvent"))("storage", { key, oldValue, newValue, url, storageArea }));
    },
    pointerMove: (...args) => user().pointerMove(...args),
    pointerDown: (...args) => user().pointerDown(...args),
    pointerUp: (...args) => user().pointerUp(...args),
    wheel: (...args) => user().wheel(...args),
    keyDown: (...args) => user().keyDown(...args),
    keyUp: (...args) => user().keyUp(...args),
    // A request that a script made with `fetch` has ended.
    fetched: (...outcome) => fetching().fetched(...outcome),
    fetchedBody: (...part) => fetching().fetchedBody(...part),
    fetchedEnd: (...end) => fetching().fetchedEnd(...end),
    // Makes what `promise` is fulfilled with (a string) the answer of the
    // helper call that was given `token`. The helper returns undefined.
    later(token, promise) {
      promise.then(
        (answer) => call("answer", token, String(answer)),
        (reason) => call("answer", token, "", String(reason)),
      );
    },
    // The engine's id of a node, or undefined for anything else. With `node`,
    // this lets helpers of the embedder refer to nodes from outside the realm.
    nodeId(value) {
      return value instanceof Node ? value[ID] : undefined;
    },
    // Text locators skip elements with no rendering, including hidden roots.
    renderedText: node => node instanceof HTMLElement ? call("innerText", node[ID]) : null,
    // The elements among `starts` and their descendants that the accessibility
    // tree shows with this role and name (null: any), in tree order.
    accessible(starts, role, name) {
      engine.syncPatterns();
      return ids(call("accessible", starts.map(idOf).join(","), role, name)).map(wrap);
    },
    // Tells the engine which inputs have a value that does not match their
    // `pattern` (HTML §4.10.5.3.6): the accessibility tree reports them as
    // invalid, and regular expressions are compiled here.
    syncPatterns() {
      const compile = (pattern) => {
        for (const flags of ["v", "u"]) {
          try {
            return new RegExp(`^(?:${pattern})$`, flags);
          } catch {}
        }
        // What is not a regular expression is no constraint.
        return null;
      };
      const failing = queryAll(document, "input[pattern]").filter((input) => {
        const value = call("value", input[ID]);
        return value !== "" && compile(input.getAttribute("pattern"))?.test(value) === false;
      });
      call("patternMismatches", failing.map(idOf).join(","));
    },
    // The node with that id, or undefined if there is none.
    node(id) {
      try {
        call("type", id);
      } catch {
        return undefined;
      }
      return wrap(id);
    },
  };

  Object.defineProperty(globalThis, "__kasumi", { value: Object.freeze(engine) });
})();
