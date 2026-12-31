// The Web API surface of a kasumi realm, implemented on top of the engine's
// host function. Nodes are identified by numeric ids on the engine side; this
// file keeps one wrapper object per id so that identity (===) holds.
(() => {
  "use strict";

  const host = globalThis.__kasumi_host;
  delete globalThis.__kasumi_host;

  const ID = Symbol("id");
  const KEY = Symbol("constructor key");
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
      this[EVENT] = { stop: false, stopImmediate: false, path: [] };
    }
    preventDefault() {
      if (this.cancelable) this.defaultPrevented = true;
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
  class MouseEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      for (const key of ["clientX", "clientY", "screenX", "screenY", "button", "buttons"]) this[key] = init[key] ?? 0;
      for (const key of ["ctrlKey", "shiftKey", "altKey", "metaKey"]) this[key] = Boolean(init[key]);
      this.relatedTarget = init.relatedTarget ?? null;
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
      for (const key of ["ctrlKey", "shiftKey", "altKey", "metaKey", "repeat"]) this[key] = Boolean(init[key]);
    }
  }
  class InputEvent extends UIEvent {
    constructor(type, init = {}) {
      super(type, init);
      this.data = init.data ?? null;
      this.inputType = init.inputType ?? "";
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

  const invoke = (target, event, phase) => {
    const list = listeners.get(target)?.get(event.type);
    if (!list) return;
    event.currentTarget = target === windowTarget ? globalThis : target;
    event.eventPhase = phase;
    // Listeners added during dispatch do not run for this event (DOM §2.10).
    for (const listener of [...list]) {
      if (event[EVENT].stopImmediate) break;
      if (!list.includes(listener)) continue;
      if (phase === 1 && !listener.capture) continue;
      if (phase === 3 && listener.capture) continue;
      if (listener.once) list.splice(list.indexOf(listener), 1);
      try {
        if (typeof listener.callback === "function") listener.callback.call(event.currentTarget, event);
        else listener.callback.handleEvent(event);
      } catch (error) {
        console.error(error?.stack ? `${error}\n${error.stack}` : String(error));
      }
    }
  };

  class EventTarget {
    addEventListener(type, callback, options) {
      if (callback == null) return;
      const capture = typeof options === "boolean" ? options : Boolean(options?.capture);
      let byType = listeners.get(this);
      if (!byType) listeners.set(this, (byType = new Map()));
      let list = byType.get(type);
      if (!list) byType.set(type, (list = []));
      if (list.some((l) => l.callback === callback && l.capture === capture)) return;
      list.push({ callback, capture, once: Boolean(options?.once) });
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

  // Event handler IDL attributes (HTML §8.1.8.1): `target.onclick = fn`.
  const HANDLERS = Symbol("handlers");
  for (const type of ["click", "load", "error", "input", "change", "submit", "keydown", "keyup", "focus", "blur", "DOMContentLoaded", "popstate", "hashchange"]) {
    Object.defineProperty(EventTarget.prototype, `on${type.toLowerCase()}`, {
      configurable: true,
      get() {
        return this[HANDLERS]?.[type] ?? null;
      },
      set(handler) {
        const handlers = (this[HANDLERS] ??= {});
        if (handlers[type]) this.removeEventListener(type, handlers[type]);
        handlers[type] = typeof handler === "function" ? handler : null;
        if (handlers[type]) this.addEventListener(type, handlers[type]);
      },
    });
  }

  // ---- Nodes (DOM §4) ----

  class Node extends EventTarget {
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
      return this === document ? null : document;
    }
    get parentNode() {
      return wrap(call("parent", this[ID]));
    }
    get parentElement() {
      const parent = this.parentNode;
      return parent instanceof Element ? parent : null;
    }
    get childNodes() {
      return nodeList(ids(call("children", this[ID])).map(wrap));
    }
    get firstChild() {
      return this.childNodes[0] ?? null;
    }
    get lastChild() {
      return this.childNodes.at(-1) ?? null;
    }
    get nextSibling() {
      const siblings = this.parentNode?.childNodes ?? [];
      return siblings[siblings.indexOf(this) + 1] ?? null;
    }
    get previousSibling() {
      const siblings = this.parentNode?.childNodes ?? [];
      return siblings[siblings.indexOf(this) - 1] ?? null;
    }
    get isConnected() {
      return document.contains(this);
    }
    get nodeValue() {
      return call("data", this[ID]);
    }
    set nodeValue(value) {
      call("setData", this[ID], String(value ?? ""));
    }
    get textContent() {
      const type = this.nodeType;
      if (type === 3 || type === 8) return call("data", this[ID]);
      if (type === 9 || type === 10) return null;
      return this.childNodes.map((child) => (child.nodeType === 8 ? "" : child.textContent)).join("");
    }
    set textContent(value) {
      const type = this.nodeType;
      if (type === 3 || type === 8) return void call("setData", this[ID], String(value ?? ""));
      for (const child of this.childNodes) call("remove", child[ID]);
      const text = String(value ?? "");
      if (text !== "") this.appendChild(document.createTextNode(text));
    }
    hasChildNodes() {
      return call("children", this[ID]) !== "";
    }
    contains(other) {
      for (let node = other; node; node = node.parentNode) if (node === this) return true;
      return false;
    }
    appendChild(child) {
      return this.insertBefore(child, null);
    }
    insertBefore(child, reference) {
      call("insertBefore", this[ID], idOf(child), reference == null ? null : idOf(reference));
      return child;
    }
    removeChild(child) {
      if (idOf(child) == null || child.parentNode !== this) {
        throw new DOMException("The node to be removed is not a child of this node.", "NotFoundError");
      }
      call("remove", child[ID]);
      return child;
    }
    replaceChild(child, old) {
      if (old.parentNode !== this) {
        throw new DOMException("The node to be replaced is not a child of this node.", "NotFoundError");
      }
      this.insertBefore(child, old);
      call("remove", old[ID]);
      return old;
    }
    cloneNode(deep = false) {
      return wrap(call("clone", this[ID], Boolean(deep)));
    }
    isSameNode(other) {
      return this === other;
    }
    getRootNode() {
      let node = this;
      while (node.parentNode) node = node.parentNode;
      return node;
    }
    // ChildNode
    remove() {
      call("remove", this[ID]);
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
      call("remove", this[ID]);
      parent.insertBefore(toFragment(nodes), next);
    }
  }
  Object.assign(Node, { ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11 });
  Object.assign(Node.prototype, { ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11 });

  // Collections are static arrays; live collections are not implemented.
  const nodeList = (nodes) => {
    nodes.item = (index) => nodes[index] ?? null;
    return nodes;
  };

  class CharacterData extends Node {
    get data() {
      return call("data", this[ID]);
    }
    set data(value) {
      call("setData", this[ID], String(value ?? ""));
    }
    get length() {
      return this.data.length;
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
      return "html";
    }
  }

  // ParentNode, shared by Document, DocumentFragment and Element.
  const ParentNode = {
    children: {
      get() {
        return nodeList(this.childNodes.filter((node) => node instanceof Element));
      },
    },
    firstElementChild: {
      get() {
        return this.children[0] ?? null;
      },
    },
    lastElementChild: {
      get() {
        return this.children.at(-1) ?? null;
      },
    },
    childElementCount: {
      get() {
        return this.children.length;
      },
    },
    querySelector: {
      value(selector) {
        return wrap(ids(call("query", this[ID], String(selector), false))[0]);
      },
    },
    querySelectorAll: {
      value(selector) {
        return nodeList(ids(call("query", this[ID], String(selector), true)).map(wrap));
      },
    },
    getElementsByTagName: {
      value(name) {
        return this.querySelectorAll(name === "*" ? "*" : String(name).toLowerCase());
      },
    },
    getElementsByClassName: {
      value(names) {
        const classes = String(names).split(/\s+/).filter(Boolean);
        return nodeList(this.querySelectorAll("*").filter((e) => classes.every((c) => e.classList.contains(c))));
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
        for (const child of this.childNodes) call("remove", child[ID]);
        if (nodes.length) this.appendChild(toFragment(nodes));
      },
    },
  };

  class DocumentFragment extends Node {
    getElementById(id) {
      return this.querySelectorAll("*").find((element) => element.id === id) ?? null;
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
      call("setAttribute", this[ID], String(name), String(value));
    }
    removeAttribute(name) {
      call("removeAttribute", this[ID], String(name));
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
      return this.getAttributeNames().map((name) => ({ name, value: this.getAttribute(name) }));
    }
    get classList() {
      const element = this;
      const tokens = () => (element.getAttribute("class") ?? "").split(/\s+/).filter(Boolean);
      const write = (list) => element.setAttribute("class", list.join(" "));
      return {
        get length() {
          return tokens().length;
        },
        get value() {
          return element.getAttribute("class") ?? "";
        },
        item: (index) => tokens()[index] ?? null,
        contains: (token) => tokens().includes(token),
        add: (...added) => write([...new Set([...tokens(), ...added])]),
        remove: (...removed) => write(tokens().filter((token) => !removed.includes(token))),
        toggle(token, force) {
          const on = force ?? !tokens().includes(token);
          on ? this.add(token) : this.remove(token);
          return on;
        },
        replace(old, token) {
          if (!tokens().includes(old)) return false;
          write(tokens().map((t) => (t === old ? token : t)));
          return true;
        },
        forEach: (callback) => tokens().forEach(callback),
        [Symbol.iterator]: () => tokens()[Symbol.iterator](),
        toString: () => element.getAttribute("class") ?? "",
      };
    }
    get innerHTML() {
      return call("innerHTML", this[ID]);
    }
    set innerHTML(markup) {
      call("setInnerHTML", this[ID], String(markup ?? ""));
    }
    get outerHTML() {
      return call("outerHTML", this[ID]);
    }
    insertAdjacentHTML(position, markup) {
      const container = document.createElement("div");
      container.innerHTML = markup;
      this.insertAdjacentElement(position, toFragment(container.childNodes));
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
      return call("matches", this[ID], String(selector));
    }
    closest(selector) {
      for (let node = this; node instanceof Element; node = node.parentNode) {
        if (node.matches(selector)) return node;
      }
      return null;
    }
    get nextElementSibling() {
      const siblings = this.parentNode?.children ?? [];
      return siblings[siblings.indexOf(this) + 1] ?? null;
    }
    get previousElementSibling() {
      const siblings = this.parentNode?.children ?? [];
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
    // The layout only runs for screenshots; its boxes do not reach scripts yet.
    getBoundingClientRect() {
      return { x: 0, y: 0, width: 0, height: 0, top: 0, right: 0, bottom: 0, left: 0 };
    }
    getClientRects() {
      return [];
    }
    scrollIntoView() {}
    click() {
      this.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, composed: true, view: globalThis }));
    }
    focus() {
      if (user().isFocusable(this)) user().moveFocus(this);
    }
    blur() {
      if (focused() === this) user().moveFocus(null);
    }
  }
  Object.defineProperties(Element.prototype, ParentNode);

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
    get innerText() {
      return this.textContent;
    }
    set innerText(value) {
      this.textContent = value;
    }
  }
  reflect(HTMLElement, [["title"], ["lang"], ["dir"], ["hidden", "boolean"], ["tabIndex", "number"], ["accessKey"]]);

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
      case "img":
        return "HTMLImageElement";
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
        return null;
    }
  };

  const htmlElement = (name, properties = []) => {
    const type = { [name]: class extends HTMLElement {} }[name];
    reflect(type, properties);
    return type;
  };

  // Form controls (HTML §4.10).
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
    switch (name) {
      case "HTMLInputElement": {
        const type = htmlElement(name, [...control, ["value"], ["type"], ["defaultValue", "string", "value"], ["defaultChecked", "boolean", "checked"], ["placeholder"], ["readOnly", "boolean"], ["min"], ["max"], ["step"]]);
        stateful(type, "value", "value", "setValue", (value) => String(value ?? ""));
        stateful(type, "checked", "checked", "setChecked", Boolean);
        selectable(type);
        return type;
      }
      case "HTMLTextAreaElement": {
        const type = htmlElement(name, [...control, ["placeholder"], ["readOnly", "boolean"]]);
        stateful(type, "value", "value", "setValue", (value) => String(value ?? ""));
        selectable(type);
        return type;
      }
      case "HTMLButtonElement":
        return htmlElement(name, [...control, ["value"], ["type"]]);
      case "HTMLSelectElement":
        return htmlElement(name, [...control, ["value"], ["multiple", "boolean"]]);
      default:
        return htmlElement(name, [["value"], ["selected", "boolean"], ["disabled", "boolean"], ["label"]]);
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
        tHead: { get() { return this.children.find((e) => e.localName === "thead") ?? null; } },
        tFoot: { get() { return this.children.find((e) => e.localName === "tfoot") ?? null; } },
        caption: { get() { return this.children.find((e) => e.localName === "caption") ?? null; } },
        tBodies: { get() { return nodeList(this.children.filter((e) => e.localName === "tbody")); } },
        rows: {
          get() {
            const sections = this.children.filter((e) => ["thead", "tbody", "tfoot"].includes(e.localName));
            const direct = this.children.filter((e) => e.localName === "tr");
            return nodeList([...sections.flatMap((section) => section.children.filter((e) => e.localName === "tr")), ...direct]);
          },
        },
        insertRow: {
          value(index = -1) {
            const rows = this.rows;
            if (rows.length === 0) {
              const body = this.tBodies.at(-1) ?? this.appendChild(document.createElement("tbody"));
              return body.appendChild(document.createElement("tr"));
            }
            const parent = (index === -1 || index === rows.length ? rows.at(-1) : rows[index])?.parentNode ?? this;
            return insertAt(parent, index === rows.length ? [] : rows, index === rows.length ? -1 : index, document.createElement("tr"));
          },
        },
      });
    } else if (name === "HTMLTableSectionElement") {
      Object.defineProperties(type.prototype, {
        rows: { get() { return nodeList(this.children.filter((e) => e.localName === "tr")); } },
        insertRow: { value(index = -1) { return insertAt(this, this.rows, index, document.createElement("tr")); } },
        deleteRow: { value(index) { this.rows.at(index)?.remove(); } },
      });
    } else if (name === "HTMLTableRowElement") {
      Object.defineProperties(type.prototype, {
        cells: { get() { return nodeList(this.children.filter((e) => e.localName === "td" || e.localName === "th")); } },
        insertCell: { value(index = -1) { return insertAt(this, this.cells, index, document.createElement("td")); } },
        rowIndex: { get() { return this.closest("table")?.rows.indexOf(this) ?? -1; } },
      });
    }
    return type;
  };

  const makeInterface = (name) => {
    switch (name) {
      case "HTMLAnchorElement":
        return htmlElement(name, [["href", "url"], ["target"], ["rel"], ["download"]]);
      case "HTMLImageElement":
        return htmlElement(name, [["src", "url"], ["alt"], ["width", "number"], ["height", "number"]]);
      case "HTMLLinkElement":
        return htmlElement(name, [["href", "url"], ["rel"], ["media"], ["type"]]);
      case "HTMLScriptElement":
        return htmlElement(name, [["src", "url"], ["type"], ["async", "boolean"], ["defer", "boolean"]]);
      case "HTMLStyleElement":
        return htmlElement(name, [["media"], ["type"]]);
      case "HTMLFormElement": {
        const type = htmlElement(name, [["action", "url"], ["method"], ["name"]]);
        Object.defineProperties(type.prototype, {
          // HTML §4.10.3: submit() sends the form without a submit event.
          submit: { configurable: true, writable: true, value() { if (this.isConnected) call("submit", this[ID], null); } },
          requestSubmit: { configurable: true, writable: true, value(submitter = null) { user().submit(this, submitter); } },
        });
        return type;
      }
      case "HTMLLabelElement":
        return htmlElement(name, [["htmlFor", "string", "for"]]);
      case "HTMLInputElement":
      case "HTMLButtonElement":
      case "HTMLSelectElement":
      case "HTMLOptionElement":
      case "HTMLTextAreaElement":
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

  const interfaces = new Map();
  const interfaceOf = (name) => {
    let type = interfaces.get(name);
    if (!type) interfaces.set(name, (type = makeInterface(name)));
    return type;
  };
  for (const name of [
    "HTMLAnchorElement",
    "HTMLImageElement",
    "HTMLLinkElement",
    "HTMLScriptElement",
    "HTMLStyleElement",
    "HTMLFormElement",
    "HTMLLabelElement",
    "HTMLInputElement",
    "HTMLButtonElement",
    "HTMLSelectElement",
    "HTMLOptionElement",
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
    "HTMLTemplateElement",
    "HTMLTableElement",
    "HTMLTableSectionElement",
    "HTMLTableRowElement",
    "HTMLTableCellElement",
    "SVGElement",
    "MathMLElement",
    "SubmitEvent",
    "PopStateEvent",
    "HashChangeEvent",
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

  class Document extends Node {
    get documentElement() {
      return this.children[0] ?? null;
    }
    get head() {
      return this.documentElement?.children.find((e) => e.localName === "head") ?? null;
    }
    get body() {
      return this.documentElement?.children.find((e) => e.localName === "body") ?? null;
    }
    get title() {
      return (this.querySelector("title")?.textContent ?? "").replace(/\s+/g, " ").trim();
    }
    set title(value) {
      let title = this.querySelector("title");
      if (!title) title = this.head?.appendChild(this.createElement("title"));
      if (title) title.textContent = value;
    }
    get readyState() {
      return internals.readyState;
    }
    get location() {
      return location();
    }
    set location(value) {
      go(value);
    }
    get defaultView() {
      return globalThis;
    }
    get URL() {
      return location().href;
    }
    get documentURI() {
      return location().href;
    }
    get compatMode() {
      return "CSS1Compat";
    }
    // Pages are never told that nobody is looking: their behaviour, and with
    // it the accessibility tree, stays what it would be in the foreground.
    get visibilityState() {
      return "visible";
    }
    get hidden() {
      return false;
    }
    get activeElement() {
      return focused() ?? this.body;
    }
    get cookie() {
      return "";
    }
    set cookie(_) {}
    get scripts() {
      return this.querySelectorAll("script");
    }
    get forms() {
      return this.querySelectorAll("form");
    }
    get images() {
      return this.querySelectorAll("img");
    }
    get links() {
      return this.querySelectorAll("a[href], area[href]");
    }
    getElementById(id) {
      return wrap(call("getElementById", String(id)));
    }
    createElement(name) {
      return wrap(call("createElement", String(name)));
    }
    createElementNS(namespace, name) {
      return wrap(call("createElement", String(name), String(namespace)));
    }
    createTextNode(data) {
      return wrap(call("createText", String(data)));
    }
    createComment(data) {
      return wrap(call("createComment", String(data)));
    }
    createDocumentFragment() {
      return wrap(call("createFragment"));
    }
    createEvent() {
      const event = new Event("");
      event.initEvent = (type, bubbles, cancelable) => Object.assign(event, { type, bubbles: !!bubbles, cancelable: !!cancelable });
      return event;
    }
    hasFocus() {
      return true;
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
        return new (name ? interfaceOf(name) : HTMLElement)(KEY, id);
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
    append(name, value) {
      this.#pairs.push([String(name), String(value)]);
    }
    delete(name) {
      this.#pairs = this.#pairs.filter(([key]) => key !== name);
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
      this.delete(name);
      this.#pairs.splice(index < 0 ? this.#pairs.length : index, 0, [String(name), String(value)]);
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

  class URL {
    constructor(input, base) {
      let href = String(input);
      if (!/^[a-z][a-z0-9+.-]*:/i.test(href)) {
        if (base === undefined) throw new TypeError(`Invalid URL: ${href}`);
        const b = new URL(base);
        if (href.startsWith("//")) href = b.protocol + href;
        else if (href.startsWith("/")) href = b.origin + href;
        else if (href.startsWith("?")) href = b.origin + b.pathname + href;
        else if (href.startsWith("#") || href === "") href = b.origin + b.pathname + b.search + href;
        else href = b.origin + b.pathname.replace(/[^/]*$/, "") + href;
      }
      const match = /^([a-z][a-z0-9+.-]*:)(?:\/\/([^/?#]*))?([^?#]*)(\?[^#]*)?(#.*)?$/i.exec(href);
      if (!match) throw new TypeError(`Invalid URL: ${href}`);
      const [, protocol, host = "", path, search = "", hash = ""] = match;
      const segments = [];
      for (const segment of path.split("/").slice(1)) {
        if (segment === "..") segments.pop();
        else if (segment !== ".") segments.push(segment);
      }
      this.protocol = protocol.toLowerCase();
      this.host = host.toLowerCase();
      [this.hostname, this.port = ""] = this.host.split(":");
      this.pathname = host === "" && !path.startsWith("/") ? path : `/${segments.join("/")}`;
      this.search = search === "?" ? "" : search;
      this.hash = hash === "#" ? "" : hash;
      this.searchParams = new URLSearchParams(this.search);
    }
    get origin() {
      return this.host === "" ? "null" : `${this.protocol}//${this.host}`;
    }
    get href() {
      return `${this.protocol}${this.host === "" ? "" : `//${this.host}`}${this.pathname}${this.search}${this.hash}`;
    }
    toString() {
      return this.href;
    }
    toJSON() {
      return this.href;
    }
  }

  // ---- The global object ----

  const internals = { readyState: "loading" };
  const windowTarget = new EventTarget();
  const document = wrap(0);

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

  // What pushState stores has to outlive the document, so it is kept as
  // text: JSON, with ["tag", ...] for what JSON cannot say. Functions, symbols
  // and nodes cannot be stored, as the structured clone algorithm has it; a
  // cycle cannot either, and objects of other classes (RegExp, typed arrays,
  // errors) come back as plain objects, which is less than it does.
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
  // Documents do not scroll (there is nothing to restore), so this is only
  // remembered.
  let scrollRestoration = "auto";
  class History {
    get length() {
      return call("historyLength");
    }
    get state() {
      return (historyState ??= { value: deserializeState(call("historyState")) }).value;
    }
    get scrollRestoration() {
      return scrollRestoration;
    }
    set scrollRestoration(value) {
      if (value === "auto" || value === "manual") scrollRestoration = value;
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

  const print = (level) => (...values) => {
    const text = values.map((value) => (typeof value === "string" ? value : value instanceof Error ? String(value) : (JSON.stringify(value) ?? String(value))));
    call("log", level, text.join(" "));
  };

  Object.assign(globalThis, {
    window: globalThis,
    self: globalThis,
    top: globalThis,
    parent: globalThis,
    frames: globalThis,
    document,
    history: new History(),
    Location,
    History,
    console: { log: print("log"), info: print("info"), warn: print("warn"), error: print("error"), debug: print("debug") },
    navigator: { userAgent: "kasumi", language: "en-US", languages: ["en-US"], onLine: true, cookieEnabled: false, platform: "" },
    innerWidth: 1280,
    innerHeight: 1024,
    outerWidth: 1280,
    outerHeight: 1024,
    devicePixelRatio: 1,
    scrollX: 0,
    scrollY: 0,
    pageXOffset: 0,
    pageYOffset: 0,
    screen: { width: 1280, height: 1024, availWidth: 1280, availHeight: 1024, colorDepth: 24 },
    addEventListener: (...args) => windowTarget.addEventListener(...args),
    removeEventListener: (...args) => windowTarget.removeEventListener(...args),
    dispatchEvent: (event) => windowTarget.dispatchEvent(event),
    matchMedia: (query) => ({ matches: call("mediaMatches", String(query)), media: String(query), addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }),
    scrollTo() {},
    scroll() {},
    DOMException,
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

  // ---- Timers (HTML §8.6), on real time ----

  const timers = new Map();
  let nextTimer = 1;
  const schedule = (callback, delay, repeat, args) => {
    const id = nextTimer++;
    const wait = Math.max(0, Number(delay) || 0);
    // Repeating timers are clamped to 4 ms, as nested timers are in browsers.
    timers.set(id, { callback, time: Date.now() + wait, interval: repeat ? Math.max(wait, 4) : null, args });
    call("setTimer", wait);
    return id;
  };
  const started = Date.now();
  Object.assign(globalThis, {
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
    performance: { now: () => Date.now() - started, timeOrigin: started },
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

    // Fetch §5.3: what a script can give as a body, as the text to send and
    // the Content-Type it implies.
    const extractBody = (body) => {
      if (body == null) return { text: null, type: null };
      if (body instanceof URLSearchParams) return { text: String(body), type: "application/x-www-form-urlencoded;charset=UTF-8" };
      return { text: String(body), type: "text/plain;charset=UTF-8" };
    };

    // Fetch §5.3 "Body mixin", for bodies that are text.
    class Body {
      #text;
      #used = false;
      constructor(text) {
        this.#text = text;
      }
      get bodyUsed() {
        return this.#used;
      }
      // The text, once. Rejects like Chromium when it was read before.
      #consume() {
        if (this.#used) return Promise.reject(new TypeError("body stream already read"));
        this.#used = this.#text !== null;
        return Promise.resolve(this.#text ?? "");
      }
      text() {
        return this.#consume();
      }
      json() {
        return this.#consume().then(JSON.parse);
      }
      // Hands the body over: to the engine to send it, or to a copy.
      [INTERNAL](keep = false) {
        if (this.#used) throw new TypeError("Cannot construct a Request with a Request object that has already been used.");
        if (!keep) this.#used = this.#text !== null;
        return this.#text;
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
        const { text, type } = init.body != null ? extractBody(init.body) : { text: from ? from[INTERNAL]() : null, type: null };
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
        return this[INTERNAL](true) === null ? copy : new Request(copy, { body: this[INTERNAL](true) });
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
        const { text, type } = extractBody(body);
        if (text !== null && [101, 103, 204, 205, 304].includes(status)) {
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
        return new Response(this[INTERNAL](true), init);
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
        call("fetch", id, request.method, request.url, headers, request[INTERNAL](), request.mode, request.credentials, request.redirect);
        signal.addEventListener("abort", () => {
          if (!pending.delete(id)) return;
          call("abortFetch", id);
          reject(signal.reason);
        });
      });

    // The engine reports the outcome of a request.
    const fetched = (id, type, status, statusText, url, headerLines, body, redirected) => {
      const request = pending.get(id);
      if (!pending.delete(id)) return;
      if (type === "error") return request.reject(new TypeError("Failed to fetch"));
      const headers = headerLines
        .split("\n")
        .filter((line) => line !== "")
        .map((line) => [line.slice(0, line.indexOf(": ")), line.slice(line.indexOf(": ") + 2)]);
      const init = { status, statusText, headers };
      init[INTERNAL] = { type, url, redirected };
      const empty = [101, 103, 204, 205, 304].includes(status) || type === "opaque" || type === "opaqueredirect";
      request.resolve(new Response(empty ? null : body, init));
    };

    return { Headers, Request, Response, AbortController, AbortSignal, fetch, fetched };
  };

  Object.defineProperty(globalThis, "fetch", {
    configurable: true,
    writable: true,
    value: (input, init = undefined) => fetching().fetch(input, init),
  });
  for (const name of ["Headers", "Request", "Response", "AbortController", "AbortSignal"]) {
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
      if (element.localName === "a") return element.hasAttribute("href");
      if (element.localName === "input") return element.getAttribute("type")?.toLowerCase() !== "hidden";
      return ["button", "select", "textarea"].includes(element.localName);
    };
    // HTML §6.6.4 focus update steps: blur on what loses the focus, then focus
    // on what gains it.
    const moveFocus = (element) => {
      const old = focused();
      if (element) tabStart = element;
      if (old === element) return;
      // A text control that was edited reports it when it loses the focus.
      if (old) commit(old);
      call("focus", element ? element[ID] : null);
      if (old) {
        old.dispatchEvent(new FocusEvent("blur", { relatedTarget: element }));
        old.dispatchEvent(new FocusEvent("focusout", { bubbles: true, relatedTarget: element }));
      }
      if (element && focused() === element) {
        element.dispatchEvent(new FocusEvent("focus", { relatedTarget: old }));
        element.dispatchEvent(new FocusEvent("focusin", { bubbles: true, relatedTarget: old }));
      }
    };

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
    // The element the primary button went down on, and whether that press was
    // mirrored by mouse events.
    let pressed = null;
    let mirrored = true;
    const mouseInit = (x, y, button, down) => ({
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
    const select = (control, start, end) => selections.set(control, { start: Math.min(start, end), end });
    // The text controls the user has edited since they last reported a change.
    const edited = new WeakSet();
    const commit = (control) => {
      if (!edited.delete(control) || !control.isConnected) return;
      control.dispatchEvent(new Event("change", { bubbles: true }));
    };

    // What a key does in a text control (Input Events §5.1): beforeinput, the
    // change to the value, input.
    const edit = (control, key, typed) => {
      const multiline = control.localName === "textarea";
      const value = call("value", control[ID]);
      const { start, end } = selectionOf(control);
      let inputType;
      let next = null;
      let caret = start;
      if (typed) {
        inputType = "insertText";
        next = value.slice(0, start) + key + value.slice(end);
        caret = start + key.length;
      } else if (key === "Enter") {
        inputType = "insertLineBreak";
        if (multiline) {
          next = `${value.slice(0, start)}\n${value.slice(end)}`;
          caret = start + 1;
        }
      } else if (key === "Backspace" || key === "Delete") {
        inputType = key === "Backspace" ? "deleteContentBackward" : "deleteContentForward";
        const from = start !== end || key === "Delete" ? start : Math.max(0, start - 1);
        const to = start !== end || key === "Backspace" ? end : Math.min(value.length, end + 1);
        next = value.slice(0, from) + value.slice(to);
        caret = from;
      } else {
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
        if (button) fire(button, new PointerEvent("click", { bubbles: true, cancelable: true, composed: true, view: globalThis, ...POINTER }));
        else if (controls.filter((other) => other.localName === "input" && isTextControl(other)).length === 1) submit(form, null);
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
      // A mouse button went down over the element with this id (HTML §6.6.4
      // Focus, UI Events §3.5 Mouse events, Pointer Events §4.2).
      pointerDown(id, x, y, button) {
        const target = wrap(id);
        pressed = target;
        const init = mouseInit(x, y, button, true);
        // Cancelling pointerdown suppresses the mouse events that mirror the
        // pointer. A disabled control gets the pointer events and nothing else.
        mirrored = fire(target, new PointerEvent("pointerdown", { ...init, ...POINTER, pressure: 0.5 }));
        if (!mirrored || isDisabled(target) || !fire(target, new MouseEvent("mousedown", init))) return;
        // By default, the press moves the focus to what was pressed, or away.
        let receiver = target;
        while (receiver && !isFocusable(receiver)) receiver = receiver.parentNode;
        moveFocus(receiver instanceof Element ? receiver : null);
        tabStart = target;
        // The caret goes where the click was; without text geometry, to the end.
        if (receiver instanceof Element && isTextControl(receiver)) selections.delete(receiver);
      },
      // A key went down (UI Events §3.7 Keyboard events, Input Events).
      keyDown(key, code) {
        if (key in MODIFIERS) modifiers[MODIFIERS[key]] = true;
        const target = focused() ?? document.body ?? document.documentElement;
        spaced = null;
        if (!fire(target, keyEvent("keydown", key, code))) return;
        if (key === "Tab") return moveFocusByTab(modifiers.shiftKey);
        const typed = [...key].length === 1 && !modifiers.ctrlKey && !modifiers.metaKey;
        const link = target.localName === "a" && target.hasAttribute("href");
        // keypress is only for keys that produce characters; Chromium leaves it out for Enter on a link.
        if ((typed || (key === "Enter" && !link)) && !fire(target, keyEvent("keypress", key, code))) return;
        if (isTextControl(target)) return edit(target, key, typed);
        if (key === " ") spaced = target;
        else if (key === "Enter" && (link || isButton(target))) fire(target, new PointerEvent("click", { bubbles: true, cancelable: true, composed: true, view: globalThis, ...POINTER }));
      },
      keyUp(key, code) {
        if (key in MODIFIERS) modifiers[MODIFIERS[key]] = false;
        const target = focused() ?? document.body ?? document.documentElement;
        fire(target, keyEvent("keyup", key, code));
        // The space bar clicks buttons and toggles when it is released.
        if (key === " " && spaced === target && (isButton(target) || isToggle(target))) {
          fire(target, new PointerEvent("click", { bubbles: true, cancelable: true, composed: true, view: globalThis, ...POINTER }));
        }
        spaced = null;
      },
      // A mouse button came up over the element with this id. A click follows
      // on the element that saw both the press and the release.
      pointerUp(id, x, y, button) {
        const target = wrap(id);
        const from = pressed;
        pressed = null;
        const init = mouseInit(x, y, button, false);
        fire(target, new PointerEvent("pointerup", { ...init, ...POINTER }));
        if (mirrored && !isDisabled(target)) fire(target, new MouseEvent("mouseup", init));
        if (button !== 0 || !from) return;
        let common = from;
        while (common && !common.contains(target)) common = common.parentNode;
        if (common instanceof Element && !isDisabled(common)) fire(common, new PointerEvent("click", { ...init, ...POINTER }));
      },
    };
  };

  // What the engine calls into.
  const engine = {
    setReadyState(state) {
      internals.readyState = state;
      document.dispatchEvent(new Event("readystatechange"));
    },
    // Runs the timers that are due and returns the milliseconds until the
    // next one, or -1 if none is pending.
    // `frames`: whether animation frames are produced. Without, their
    // callbacks stay pending, as in a tab that is not shown.
    runTimers(frames) {
      const now = Date.now();
      const runs = (timer) => frames || !timer.frame;
      const due = [...timers].filter(([, timer]) => timer.time <= now && runs(timer)).sort((a, b) => a[1].time - b[1].time || a[0] - b[0]);
      for (const [id, timer] of due) {
        // An earlier callback may have cleared this one.
        if (!timers.has(id)) continue;
        if (timer.interval === null) timers.delete(id);
        else timer.time = now + timer.interval;
        try {
          if (typeof timer.callback === "function") timer.callback(...timer.args);
          else (0, eval)(String(timer.callback));
        } catch (error) {
          console.error(String(error));
        }
      }
      let next = Infinity;
      for (const timer of timers.values()) if (runs(timer)) next = Math.min(next, timer.time);
      return next === Infinity ? -1 : Math.max(0, next - Date.now());
    },
    fire(target, type, bubbles) {
      (target === "window" ? windowTarget : document).dispatchEvent(new Event(type, { bubbles }));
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
    pointerDown: (...args) => user().pointerDown(...args),
    pointerUp: (...args) => user().pointerUp(...args),
    keyDown: (...args) => user().keyDown(...args),
    keyUp: (...args) => user().keyUp(...args),
    // A request that a script made with `fetch` has ended.
    fetched: (...outcome) => fetching().fetched(...outcome),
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
    // The elements among `starts` and their descendants that the accessibility
    // tree shows with this role and name (null: any), in tree order.
    accessible(starts, role, name) {
      return ids(call("accessible", starts.map(idOf).join(","), role, name)).map(wrap);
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
