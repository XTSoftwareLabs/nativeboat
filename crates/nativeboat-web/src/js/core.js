// Core of the web prelude: node wrappers, DOMException and collections.
//
// The document lives in Rust; `native` operates on it by node id. Every node
// has one wrapper object, created on first use and cached, so properties that
// libraries attach to nodes (React's fiber links, for example) persist.

const ID = Symbol('nativeboat.node');
const HTML_NAMESPACE = 'http://www.w3.org/1999/xhtml';
const SVG_NAMESPACE = 'http://www.w3.org/2000/svg';
const global = globalThis;
const wrappers = new Map();
// The runtime keeps of the wrappers only those a script could still reach:
// of nodes in a document, or of detached trees a script holds a node of.
if (typeof native.wrapperTable === 'function') native.wrapperTable(wrappers);
// The shadow roots attached so far, by id; until there is one, events and
// focus need no retargeting.
const shadowRootIds = [];
const own = (object, key) => Object.prototype.hasOwnProperty.call(object, key);
const hidden = (target, name, value) =>
  Object.defineProperty(target, name, { value, writable: true, configurable: true, enumerable: false });
const illegal = () => {
  throw new TypeError('Illegal constructor');
};

// Native DOM errors carry the exception name in front of the message.
const call = (operation, ...args) => {
  try {
    return native[operation](...args);
  } catch (error) {
    const match = /^(\w+Error): ([\s\S]*)$/.exec(error && error.message);
    if (match && new DOMException('', match[1]).code !== 0) throw new DOMException(match[2], match[1]);
    throw error;
  }
};

const idOf = (node) => {
  if (node === null || typeof node !== 'object' || !(ID in node)) {
    throw new TypeError('The value is not a node');
  }
  return node[ID];
};

const isNode = (value) => value !== null && typeof value === 'object' && ID in value;

let prototypeOf = () => null;
const wrap = (id) => {
  if (id === null || id === undefined) return null;
  let node = wrappers.get(id);
  if (node) return node;
  node = Object.create(prototypeOf(id));
  Object.defineProperty(node, ID, { value: id });
  wrappers.set(id, node);
  return node;
};
const adopt = (id, object) => {
  Object.defineProperty(object, ID, { value: id });
  wrappers.set(id, object);
  return object;
};

// Collections. ---------------------------------------------------------------

// Collection traps run for every child access. Recognize digit keys without
// allocating and compiling a RegExp for each lookup (including named keys).
const collectionIndex = (key) => {
  if (typeof key !== 'string' || key.length === 0) return null;
  for (let index = 0; index < key.length; index++) {
    const code = key.charCodeAt(index);
    if (code < 48 || code > 57) return null;
  }
  return Number(key);
};
// `assign`, when given, sets an index, as HTMLOptionsCollection's setter.
const indexed = (target, read, count = () => read().length, at = (index) => read()[index], assign = null) =>
  new Proxy(target, {
    set(object, key, value, receiver) {
      const index = assign && collectionIndex(key);
      if (index !== null && index !== false) {
        assign(index, value);
        return true;
      }
      return Reflect.set(object, key, value, receiver);
    },
    get(object, key, receiver) {
      const index = collectionIndex(key);
      if (index !== null) return at(index) ?? undefined;
      return Reflect.get(object, key, receiver);
    },
    has(object, key) {
      const index = collectionIndex(key);
      if (index !== null) return index < count();
      return Reflect.has(object, key);
    },
    ownKeys(object) {
      return Array.from({ length: count() }, (_, index) => String(index)).concat(Reflect.ownKeys(object));
    },
    getOwnPropertyDescriptor(object, key) {
      const index = collectionIndex(key);
      if (index !== null && index < count()) {
        return { value: at(index), enumerable: true, configurable: true, writable: false };
      }
      return Reflect.getOwnPropertyDescriptor(object, key);
    },
  });

class NodeList {
  constructor() {
    illegal();
  }

  get length() {
    return this[LIST_COUNT]();
  }

  item(index) {
    return this[LIST]()[index] ?? null;
  }
}
const LIST = Symbol('nativeboat.list');
const LIST_COUNT = Symbol('nativeboat.listCount');
// A list's items as they are now, read at once, for the page's own walks
// that do not change what they walk.
const snapshot = (list) => list[LIST]();

class HTMLCollection {
  constructor() {
    illegal();
  }

  get length() {
    return this[LIST_COUNT]();
  }

  item(index) {
    return this[LIST]()[index] ?? null;
  }

  namedItem(name) {
    return this[LIST]().find((node) => node.id === name || node.getAttribute('name') === name) ?? null;
  }
}
// An iterable with an indexed getter iterates with the array methods
// themselves (WebIDL), which read the list as it is at each step: removing
// the item iterated moves the next one into its place, which is skipped, as
// `for (const name of element.classList) element.classList.remove(name)`
// leaves every other class in browsers. Lists without `forEach` and the
// rest only get the iterator.
const iteratesLive = (prototype, methods = []) => {
  for (const name of methods) {
    Object.defineProperty(prototype, name, {
      value: Array.prototype[name],
      writable: true,
      enumerable: true,
      configurable: true,
    });
  }
  Object.defineProperty(prototype, Symbol.iterator, {
    value: Array.prototype.values,
    writable: true,
    configurable: true,
  });
};
const ARRAY_METHODS = ['entries', 'keys', 'values', 'forEach'];
iteratesLive(NodeList.prototype, ARRAY_METHODS);
iteratesLive(HTMLCollection.prototype);
// A live list's query, run again only once the document has changed: each
// step of a live iteration reads the length and an item.
const liveQuery = (query) => {
  let version = -1;
  let nodes = [];
  return () => {
    const now = native.domVersion();
    if (now !== version) {
      nodes = query();
      version = now;
    }
    return nodes;
  };
};

// A live (or, for a fixed array, static) list of nodes.
const collection = (constructor, read, count = () => read().length, at = (index) => read()[index], assign = null) => {
  const list = Object.create(constructor.prototype);
  hidden(list, LIST, read);
  hidden(list, LIST_COUNT, count);
  return indexed(list, read, count, at, assign);
};
const nodeList = (read, count, at) => collection(NodeList, read, count, at);
const staticNodeList = (nodes) => nodeList(() => nodes);
const htmlCollection = (read, count, at) => collection(HTMLCollection, read, count, at);
const wrapAll = (ids) => ids.map(wrap);

class DOMTokenList {
  constructor() {
    illegal();
  }

  get [Symbol.toStringTag]() {
    return 'DOMTokenList';
  }

  get length() {
    return this[TOKENS]().length;
  }

  get value() {
    return this[ELEMENT].getAttribute(this[ATTRIBUTE]) ?? '';
  }

  set value(text) {
    this[ELEMENT].setAttribute(this[ATTRIBUTE], text);
  }

  item(index) {
    return this[TOKENS]()[index] ?? null;
  }

  contains(token) {
    return this[TOKENS]().includes(String(token));
  }

  add(...tokens) {
    const current = this[TOKENS]();
    for (const token of tokens.map(checkToken)) if (!current.includes(token)) current.push(token);
    this[ELEMENT].setAttribute(this[ATTRIBUTE], current.join(' '));
  }

  remove(...tokens) {
    const removed = tokens.map(checkToken);
    const current = this[TOKENS]().filter((token) => !removed.includes(token));
    this[ELEMENT].setAttribute(this[ATTRIBUTE], current.join(' '));
  }

  toggle(token, force) {
    const name = checkToken(token);
    const present = this.contains(name);
    const wanted = force === undefined ? !present : !!force;
    if (wanted && !present) this.add(name);
    if (!wanted && present) this.remove(name);
    return wanted;
  }

  replace(token, replacement) {
    const current = this[TOKENS]();
    const index = current.indexOf(checkToken(token));
    if (index < 0) return false;
    current[index] = checkToken(replacement);
    this[ELEMENT].setAttribute(this[ATTRIBUTE], [...new Set(current)].join(' '));
    return true;
  }

  supports() {
    return true;
  }

  toString() {
    return this.value;
  }
}
iteratesLive(DOMTokenList.prototype, ARRAY_METHODS);
const ELEMENT = Symbol('nativeboat.element');
const ATTRIBUTE = Symbol('nativeboat.attribute');
const TOKENS = Symbol('nativeboat.tokens');
const checkToken = (token) => {
  const text = String(token);
  if (text === '') throw new DOMException('The token must not be empty.', 'SyntaxError');
  if (/\s/.test(text)) throw new DOMException('The token must not contain whitespace.', 'InvalidCharacterError');
  return text;
};
const tokenLists = new WeakMap();
const tokenList = (element, attribute) => {
  const key = `${attribute}`;
  let lists = tokenLists.get(element);
  if (!lists) tokenLists.set(element, (lists = {}));
  if (!lists[key]) {
    const list = Object.create(DOMTokenList.prototype);
    hidden(list, ELEMENT, element);
    hidden(list, ATTRIBUTE, attribute);
    // An ordered set: a token given twice counts once.
    hidden(list, TOKENS, () => [...new Set((element.getAttribute(attribute) ?? '').split(/\s+/).filter(Boolean))]);
    lists[key] = indexed(list, list[TOKENS]);
  }
  return lists[key];
};

// Attributes are nodes of their elements: the same Attr for an attribute
// each time a script asks, with the value its element has now, and no
// element once removed. Sanitizers such as DOMPurify remove attributes
// through the nodes `element.attributes` gives them.
const ATTR = Symbol('nativeboat.attr');
class Attr {
  constructor() {
    illegal();
  }

  get [Symbol.toStringTag]() {
    return 'Attr';
  }

  get nodeType() {
    return 2;
  }

  get name() {
    return this[ATTR].name;
  }

  get localName() {
    return this[ATTR].name;
  }

  get nodeName() {
    return this[ATTR].name;
  }

  get namespaceURI() {
    return null;
  }

  get prefix() {
    return null;
  }

  get specified() {
    return true;
  }

  get ownerElement() {
    return attached(this) ? this[ATTR].element : null;
  }

  get value() {
    const state = this[ATTR];
    if (attached(this)) state.value = state.element.getAttribute(state.name);
    return state.value;
  }

  set value(text) {
    const state = this[ATTR];
    if (attached(this)) state.element.setAttribute(state.name, String(text));
    else state.value = String(text);
  }

  get nodeValue() {
    return this.value;
  }

  set nodeValue(text) {
    this.value = text;
  }

  get textContent() {
    return this.value;
  }

  set textContent(text) {
    this.value = text;
  }
}
// The Attrs of each element, by name.
const attrNodes = new WeakMap();
const attached = (attr) => {
  const { element, name } = attr[ATTR];
  return !!element && attrNodes.get(element)?.get(name) === attr && element.getAttribute(name) !== null;
};
const newAttr = (element, name, value) => {
  const attr = Object.create(Attr.prototype);
  hidden(attr, ATTR, { element, name, value });
  return attr;
};
const attribute = (element, name, value) => {
  let nodes = attrNodes.get(element);
  if (!nodes) attrNodes.set(element, (nodes = new Map()));
  let attr = nodes.get(name);
  if (!attr) nodes.set(name, (attr = newAttr(element, name, value)));
  attr[ATTR].value = value;
  return attr;
};
// Makes an element's attribute node its own.
const adoptAttr = (element, attr) => {
  let nodes = attrNodes.get(element);
  if (!nodes) attrNodes.set(element, (nodes = new Map()));
  nodes.set(attr[ATTR].name, attr);
  attr[ATTR].element = element;
};
// Lets go of the node of an attribute about to be removed: it keeps the
// value it had, without an element.
const detachAttr = (element, name) => {
  const nodes = attrNodes.get(element);
  const key = nodes?.has(name) ? name : String(name).toLowerCase();
  const attr = nodes?.get(key);
  if (!attr) return null;
  attr[ATTR].value = element.getAttribute(key) ?? attr[ATTR].value;
  attr[ATTR].element = null;
  nodes.delete(key);
  return attr;
};

const MAP_ELEMENT = Symbol('nativeboat.mapElement');
class NamedNodeMap {
  constructor() {
    illegal();
  }

  get length() {
    return this[LIST]().length;
  }

  item(index) {
    return this[LIST]()[index] ?? null;
  }

  // Names match as given, then in lower case, as HTML elements match them.
  getNamedItem(name) {
    const list = this[LIST]();
    const key = String(name);
    return list.find((attr) => attr.name === key) ?? list.find((attr) => attr.name === key.toLowerCase()) ?? null;
  }

  getNamedItemNS(namespace, name) {
    return this.getNamedItem(name);
  }

  setNamedItem(attr) {
    return this[MAP_ELEMENT].setAttributeNode(attr);
  }

  setNamedItemNS(attr) {
    return this.setNamedItem(attr);
  }

  removeNamedItem(name) {
    const attr = this.getNamedItem(name);
    if (!attr) throw new DOMException(`No item with name '${name}' was found.`, 'NotFoundError');
    return this[MAP_ELEMENT].removeAttributeNode(attr);
  }

  removeNamedItemNS(namespace, name) {
    return this.removeNamedItem(name);
  }
}
iteratesLive(NamedNodeMap.prototype);
// One map for each element.
const nodeMaps = new WeakMap();
const namedNodeMap = (element) => {
  let map = nodeMaps.get(element);
  if (!map) {
    map = collection(NamedNodeMap, liveQuery(() =>
      native.attributes(idOf(element)).map(([name, value]) => attribute(element, name, value)),
    ));
    hidden(map, MAP_ELEMENT, element);
    nodeMaps.set(element, map);
  }
  return map;
};

class DOMRectReadOnly {
  constructor(x = 0, y = 0, width = 0, height = 0) {
    Object.assign(this, { x: +x, y: +y, width: +width, height: +height });
  }

  get top() {
    return Math.min(this.y, this.y + this.height);
  }

  get bottom() {
    return Math.max(this.y, this.y + this.height);
  }

  get left() {
    return Math.min(this.x, this.x + this.width);
  }

  get right() {
    return Math.max(this.x, this.x + this.width);
  }

  toJSON() {
    const { x, y, width, height, top, right, bottom, left } = this;
    return { x, y, width, height, top, right, bottom, left };
  }

  static fromRect(rect = {}) {
    return new this(rect.x, rect.y, rect.width, rect.height);
  }
}
class DOMRect extends DOMRectReadOnly {}

class DOMRectList {
  constructor() {
    illegal();
  }

  get length() {
    return this[LIST]().length;
  }

  item(index) {
    return this[LIST]()[index] ?? null;
  }
}
iteratesLive(DOMRectList.prototype);

// The text of a script template's substitution that stands for an
// expression, evaluated as the script it was put in runs: literals, arrays,
// objects, globals, members, calls and `!`, as pages put values in the
// scripts they build.
const evaluateTemplateHole = (text) => {
  const source = String(text);
  let at = 0;
  const fail = () => {
    throw new SyntaxError(`a script template's substitution is not an expression a page can run: ${source}`);
  };
  const space = () => {
    while (at < source.length && /\s/.test(source[at])) at += 1;
  };
  const take = (char) => {
    space();
    if (source[at] !== char) return false;
    at += 1;
    return true;
  };
  const expect = (char) => {
    if (!take(char)) fail();
  };
  const string = () => {
    const quote = source[at];
    at += 1;
    let value = '';
    while (at < source.length && source[at] !== quote) {
      let char = source[at];
      if (char === '\\') {
        at += 1;
        const escape = source[at];
        const simple = { n: '\n', r: '\r', t: '\t', b: '\b', f: '\f', v: '\v', 0: '\0' };
        if (escape === 'u') {
          char = String.fromCharCode(parseInt(source.slice(at + 1, at + 5), 16));
          at += 4;
        } else if (escape === 'x') {
          char = String.fromCharCode(parseInt(source.slice(at + 1, at + 3), 16));
          at += 2;
        } else {
          char = simple[escape] ?? escape;
        }
      }
      value += char;
      at += 1;
    }
    if (source[at] !== quote) fail();
    at += 1;
    return value;
  };
  const list = (close, item) => {
    const items = [];
    if (take(close)) return items;
    do items.push(item()); while (take(','));
    expect(close);
    return items;
  };
  const primary = () => {
    space();
    const char = source[at];
    if (char === '"' || char === "'" || char === '`') return string();
    if (char === '(') {
      at += 1;
      const value = expression();
      expect(')');
      return value;
    }
    if (char === '!') {
      at += 1;
      return !postfix(primary());
    }
    if (char === '[') {
      at += 1;
      return list(']', expression);
    }
    if (char === '{') {
      at += 1;
      return Object.fromEntries(list('}', () => {
        space();
        let key;
        if (/["'`]/.test(source[at])) {
          key = string();
        } else {
          key = (/^[\w$]+/.exec(source.slice(at)) || fail())[0];
          at += key.length;
        }
        expect(':');
        return [key, expression()];
      }));
    }
    const number = /^-?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/.exec(source.slice(at));
    if (number) {
      at += number[0].length;
      return Number(number[0]);
    }
    const name = /^[A-Za-z_$][\w$]*/.exec(source.slice(at));
    if (!name) fail();
    at += name[0].length;
    const words = { true: true, false: false, null: null, undefined: undefined, NaN: NaN, Infinity: Infinity };
    if (Object.prototype.hasOwnProperty.call(words, name[0])) return words[name[0]];
    if (!(name[0] in globalThis)) throw new ReferenceError(`${name[0]} is not defined`);
    return globalThis[name[0]];
  };
  // Members and calls after a value, a method called on its object.
  const postfix = (value) => {
    let object;
    for (;;) {
      if (take('.')) {
        space();
        const name = (/^[\w$]+/.exec(source.slice(at)) || fail())[0];
        at += name.length;
        object = value;
        value = value[name];
      } else if (take('[')) {
        const key = expression();
        expect(']');
        object = value;
        value = value[key];
      } else if (take('(')) {
        const args = list(')', expression);
        value = value.apply(object, args);
        object = undefined;
      } else {
        return value;
      }
    }
  };
  const expression = () => postfix(primary());
  const value = expression();
  space();
  if (at !== source.length) fail();
  return value;
};
hidden(global, '__nbTemplateHole', evaluateTemplateHole);

