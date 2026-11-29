// IndexedDB. -----------------------------------------------------------------
//
// The databases of the page's origin are kept in memory, and each is saved
// whole through the page after a transaction that changed it commits, so
// later runs of the application open them again. Values are stored as
// structured clones. Transactions run their requests in order, one task each,
// and commit once a task ends with none left; transactions whose scopes
// overlap, one of them writing, run one after the other.

const IDB = Symbol('nativeboat.idb');
const idbState = (object) => {
  const state = object && object[IDB];
  if (!state) throw new TypeError('Illegal invocation');
  return state;
};
const idbError = (name, message) => new DOMException(message, name);

// Keys. -----------------------------------------------------------------------

// A key's type, in the order keys of different types sort.
const keyRank = (key) => {
  if (typeof key === 'number') return 1;
  if (key instanceof Date) return 2;
  if (typeof key === 'string') return 3;
  if (key instanceof Uint8Array) return 4;
  return 5;
};
// Compares two valid keys as IndexedDB orders them: -1, 0 or 1.
const compareKeys = (a, b) => {
  const rankA = keyRank(a);
  const rankB = keyRank(b);
  if (rankA !== rankB) return rankA < rankB ? -1 : 1;
  switch (rankA) {
    case 1:
    case 3:
      return a < b ? -1 : a > b ? 1 : 0;
    case 2: {
      const [x, y] = [a.getTime(), b.getTime()];
      return x < y ? -1 : x > y ? 1 : 0;
    }
    case 4: {
      const length = Math.min(a.length, b.length);
      for (let index = 0; index < length; index++) {
        if (a[index] !== b[index]) return a[index] < b[index] ? -1 : 1;
      }
      return a.length === b.length ? 0 : a.length < b.length ? -1 : 1;
    }
    default: {
      const length = Math.min(a.length, b.length);
      for (let index = 0; index < length; index++) {
        const order = compareKeys(a[index], b[index]);
        if (order !== 0) return order;
      }
      return a.length === b.length ? 0 : a.length < b.length ? -1 : 1;
    }
  }
};
// The key a value is, kept apart from the value; `undefined` when the value
// is not a valid key. Binary keys are kept as bytes.
const toKey = (value, seen = new Set()) => {
  if (typeof value === 'number') return Number.isNaN(value) ? undefined : value;
  if (typeof value === 'string') return value;
  if (value instanceof Date) {
    const time = value.getTime();
    return Number.isNaN(time) ? undefined : new Date(time);
  }
  if (value instanceof ArrayBuffer) return new Uint8Array(value.slice(0));
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength));
  if (Array.isArray(value)) {
    if (seen.has(value)) return undefined;
    seen.add(value);
    const keys = [];
    for (let index = 0; index < value.length; index++) {
      const key = toKey(value[index], seen);
      if (key === undefined) return undefined;
      keys.push(key);
    }
    seen.delete(value);
    return keys;
  }
  return undefined;
};
const requireKey = (value) => {
  const key = toKey(value);
  if (key === undefined) throw idbError('DataError', 'The parameter is not a valid key.');
  return key;
};
// A key as scripts see it: binary keys become array buffers.
const keyValue = (key) => {
  if (key instanceof Date) return new Date(key.getTime());
  if (key instanceof Uint8Array) return key.slice().buffer;
  if (Array.isArray(key)) return key.map(keyValue);
  return key;
};

class IDBKeyRange {
  constructor() {
    illegal();
  }

  get lower() {
    return keyValue(idbState(this).lower);
  }

  get upper() {
    return keyValue(idbState(this).upper);
  }

  get lowerOpen() {
    return idbState(this).lowerOpen;
  }

  get upperOpen() {
    return idbState(this).upperOpen;
  }

  includes(key) {
    return inRange(idbState(this), requireKey(key));
  }

  static only(value) {
    const key = requireKey(value);
    return makeRange(key, key, false, false);
  }

  static lowerBound(lower, open = false) {
    return makeRange(requireKey(lower), undefined, !!open, true);
  }

  static upperBound(upper, open = false) {
    return makeRange(undefined, requireKey(upper), true, !!open);
  }

  static bound(lower, upper, lowerOpen = false, upperOpen = false) {
    const [low, high] = [requireKey(lower), requireKey(upper)];
    const order = compareKeys(low, high);
    if (order > 0 || (order === 0 && (lowerOpen || upperOpen))) {
      throw idbError('DataError', 'The lower key is greater than the upper key.');
    }
    return makeRange(low, high, !!lowerOpen, !!upperOpen);
  }
}
const makeRange = (lower, upper, lowerOpen, upperOpen) => {
  const range = Object.create(IDBKeyRange.prototype);
  hidden(range, IDB, { lower, upper, lowerOpen: lower === undefined ? true : lowerOpen, upperOpen: upper === undefined ? true : upperOpen });
  return range;
};
const inRange = (range, key) => {
  if (range.lower !== undefined) {
    const order = compareKeys(range.lower, key);
    if (order > 0 || (order === 0 && range.lowerOpen)) return false;
  }
  if (range.upper !== undefined) {
    const order = compareKeys(key, range.upper);
    if (order > 0 || (order === 0 && range.upperOpen)) return false;
  }
  return true;
};
// A query argument as a range: a key range, a key, or everything.
const toRange = (query, required) => {
  if (query instanceof IDBKeyRange) return idbState(query);
  if (query === undefined || query === null) {
    if (required) throw idbError('DataError', 'No key or key range specified.');
    return { lower: undefined, upper: undefined, lowerOpen: true, upperOpen: true };
  }
  const key = requireKey(query);
  return { lower: key, upper: key, lowerOpen: false, upperOpen: false };
};

// Key paths. ------------------------------------------------------------------

const validKeyPath = (path) => {
  const valid = (text) => text === '' || text.split('.').every((part) => /^[$A-Z_a-zª-￿][$\wª-￿]*$/.test(part));
  if (Array.isArray(path)) return path.length > 0 && path.every((part) => typeof part === 'string' && part !== '' && valid(part));
  return typeof path === 'string' && valid(path);
};
const normalKeyPath = (path) => {
  if (path === undefined || path === null) return null;
  if (Array.isArray(path)) return path.map(String);
  return String(path);
};
// The value at a key path of a value, or `undefined`.
const valueAt = (value, path) => {
  if (Array.isArray(path)) {
    const values = [];
    for (const part of path) {
      const found = valueAt(value, part);
      if (found === undefined) return undefined;
      values.push(found);
    }
    return values;
  }
  if (path === '') return value;
  let current = value;
  for (const part of path.split('.')) {
    if (typeof current === 'string' && part === 'length') current = current.length;
    else if (Array.isArray(current) && part === 'length') current = current.length;
    else if (current instanceof Blob && (part === 'size' || part === 'type')) current = current[part];
    else if (current !== null && typeof current === 'object' && Object.prototype.hasOwnProperty.call(current, part)) current = current[part];
    else return undefined;
  }
  return current;
};
const keyAt = (value, path) => {
  const found = valueAt(value, path);
  return found === undefined ? undefined : toKey(found);
};
// Sets a generated key at a key path, making the objects on the way.
const injectKey = (value, path, key) => {
  const parts = path.split('.');
  let current = value;
  for (const part of parts.slice(0, -1)) {
    if (current[part] === undefined) current[part] = {};
    current = current[part];
    if (current === null || typeof current !== 'object') throw idbError('DataError', 'The key path cannot be set.');
  }
  current[parts[parts.length - 1]] = keyValue(key);
};
const canInjectKey = (value, path) => {
  let current = value;
  for (const part of path.split('.').slice(0, -1)) {
    if (current === null || typeof current !== 'object') return false;
    if (!Object.prototype.hasOwnProperty.call(current, part)) return true;
    current = current[part];
  }
  return current !== null && typeof current === 'object';
};

// Saving. ---------------------------------------------------------------------

const toBase64 = (bytes) => {
  let text = '';
  for (let index = 0; index < bytes.length; index += 0x8000) text += String.fromCharCode(...bytes.subarray(index, index + 0x8000));
  return btoa(text);
};
const fromBase64 = (text) => Uint8Array.from(atob(text), (char) => char.charCodeAt(0));
const typedArrays = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array };
// A structured-clonable value as JSON: objects are tagged, shared and cyclic
// ones refer to their first place.
const encodeValue = (value) => {
  const seen = new Map();
  const encode = (item) => {
    if (item === null || typeof item === 'boolean' || typeof item === 'string') return item;
    if (typeof item === 'number') return Number.isFinite(item) && !Object.is(item, -0) ? item : { $: 'n', v: String(Object.is(item, -0) ? '-0' : item) };
    if (item === undefined) return { $: 'u' };
    if (typeof item === 'bigint') return { $: 'b', v: String(item) };
    if (typeof item !== 'object') return { $: 'u' };
    if (seen.has(item)) return { $: 'ref', i: seen.get(item) };
    const id = seen.size;
    seen.set(item, id);
    if (item instanceof Date) return { $: 'd', i: id, v: item.getTime() };
    if (item instanceof RegExp) return { $: 'r', i: id, s: item.source, f: item.flags };
    if (item instanceof ArrayBuffer) return { $: 'ab', i: id, v: toBase64(new Uint8Array(item)) };
    if (ArrayBuffer.isView(item)) {
      const bytes = new Uint8Array(item.buffer, item.byteOffset, item.byteLength);
      return { $: 'ta', i: id, t: item instanceof DataView ? 'DataView' : item.constructor.name, v: toBase64(bytes) };
    }
    if (item instanceof Blob) {
      const bytes = item._bytes instanceof Uint8Array ? item._bytes : new Uint8Array(0);
      const file = item instanceof File ? { n: item.name, m: item.lastModified } : {};
      return { $: 'blob', i: id, t: item.type, v: toBase64(bytes), ...file };
    }
    if (item instanceof Map) return { $: 'm', i: id, v: [...item].map(([key, entry]) => [encode(key), encode(entry)]) };
    if (item instanceof Set) return { $: 's', i: id, v: [...item].map(encode) };
    if (item instanceof Error) return { $: 'e', i: id, n: item.name, m: item.message };
    if (item instanceof Boolean || item instanceof Number || item instanceof String) return { $: 'w', i: id, v: encode(item.valueOf()) };
    if (Array.isArray(item)) {
      const entries = {};
      for (const key of Object.keys(item)) entries[key] = encode(item[key]);
      return { $: 'a', i: id, l: item.length, v: entries };
    }
    const entries = {};
    for (const key of Object.keys(item)) entries[key] = encode(item[key]);
    return { $: 'o', i: id, v: entries };
  };
  return encode(value);
};
const decodeValue = (data) => {
  const made = [];
  const decode = (item) => {
    if (item === null || typeof item !== 'object') return item;
    let value;
    switch (item.$) {
      case 'n': return item.v === '-0' ? -0 : Number(item.v);
      case 'u': return undefined;
      case 'b': return BigInt(item.v);
      case 'ref': return made[item.i];
      case 'd': value = new Date(item.v); break;
      case 'r': value = new RegExp(item.s, item.f); break;
      case 'ab': value = fromBase64(item.v).buffer; break;
      case 'ta': {
        const buffer = fromBase64(item.v).buffer;
        value = item.t === 'DataView' ? new DataView(buffer) : new (typedArrays[item.t] || Uint8Array)(buffer);
        break;
      }
      case 'blob':
        value = item.n !== undefined ? new File([fromBase64(item.v)], item.n, { type: item.t, lastModified: item.m }) : new Blob([fromBase64(item.v)], { type: item.t });
        break;
      case 'm':
        value = new Map();
        made[item.i] = value;
        for (const [key, entry] of item.v) value.set(decode(key), decode(entry));
        return value;
      case 's':
        value = new Set();
        made[item.i] = value;
        for (const entry of item.v) value.add(decode(entry));
        return value;
      case 'e': {
        const Kind = { EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError }[item.n] || Error;
        value = new Kind(item.m);
        break;
      }
      case 'w': value = Object(decode(item.v)); break;
      case 'a':
        value = new Array(item.l);
        made[item.i] = value;
        for (const key of Object.keys(item.v)) value[key] = decode(item.v[key]);
        return value;
      default:
        value = {};
        made[item.i] = value;
        for (const key of Object.keys(item.v || {})) value[key] = decode(item.v[key]);
        return value;
    }
    made[item.i] = value;
    return value;
  };
  return decode(data);
};
const encodeKey = (key) => {
  if (key instanceof Date) return { d: key.getTime() };
  if (key instanceof Uint8Array) return { b: toBase64(key) };
  if (Array.isArray(key)) return { a: key.map(encodeKey) };
  return key;
};
const decodeKey = (data) => {
  if (data === null || typeof data !== 'object') return data;
  if ('d' in data) return new Date(data.d);
  if ('b' in data) return fromBase64(data.b);
  return data.a.map(decodeKey);
};

// The page's database files are keyed by origin and name; the list of names
// has its own.
const databaseFile = (name) => `${location.origin}\n${name}`;
const namesFile = () => `${location.origin}\n`;
const canSave = () => typeof page.loadDatabase === 'function';
const loadSaved = (file) => {
  if (!canSave()) return null;
  try {
    const text = page.loadDatabase(file);
    return text ? JSON.parse(text) : null;
  } catch {
    return null;
  }
};
const savedNames = () => {
  const names = loadSaved(namesFile());
  return Array.isArray(names) ? names.map(String) : [];
};
const saveDatabase = (database) => {
  if (!canSave()) return;
  const stores = [...database.stores.values()].map((store) => ({
    name: store.name,
    keyPath: store.keyPath,
    autoIncrement: store.autoIncrement,
    current: store.current,
    indexes: [...store.indexes.values()].map(({ name, keyPath, unique, multiEntry }) => ({ name, keyPath, unique, multiEntry })),
    records: store.records.map((record) => [encodeKey(record.key), encodeValue(record.value)]),
  }));
  page.saveDatabase(databaseFile(database.name), JSON.stringify({ version: database.version, stores }));
  const names = savedNames();
  if (!names.includes(database.name)) page.saveDatabase(namesFile(), JSON.stringify([...names, database.name]));
};
const forgetDatabase = (name) => {
  if (!canSave()) return;
  page.saveDatabase(databaseFile(name), '');
  page.saveDatabase(namesFile(), JSON.stringify(savedNames().filter((known) => known !== name)));
};

// Databases. ------------------------------------------------------------------

const databases = new Map();
const newStore = (name, keyPath, autoIncrement) => ({ name, keyPath, autoIncrement, current: 1, records: [], indexes: new Map(), revision: 0, deleted: false });
// The database of a name, read from its file the first time.
const databaseNamed = (name) => {
  let database = databases.get(name);
  if (database) return database;
  database = { name, version: 0, stores: new Map(), connections: new Set(), queue: [] };
  const saved = loadSaved(databaseFile(name));
  if (saved && Array.isArray(saved.stores)) {
    database.version = Number(saved.version) || 0;
    for (const stored of saved.stores) {
      const store = newStore(stored.name, stored.keyPath, stored.autoIncrement);
      store.current = stored.current;
      for (const index of stored.indexes) store.indexes.set(index.name, { ...index, deleted: false });
      store.records = stored.records.map(([key, value]) => ({ key: decodeKey(key), value: decodeValue(value) }));
      database.stores.set(store.name, store);
    }
  }
  databases.set(name, database);
  return database;
};
const exists = (database) => database.version > 0;

// Records of a store: sorted by key; found by binary search.
const findRecord = (store, key) => {
  let low = 0;
  let high = store.records.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (compareKeys(store.records[middle].key, key) < 0) low = middle + 1;
    else high = middle;
  }
  return low;
};
const recordsIn = (store, range) => store.records.filter((record) => inRange(range, record.key));
// The entries of an index, sorted by index key then primary key; kept until
// the store changes.
const indexEntries = (store, index) => {
  if (index.cache && index.cache.revision === store.revision) return index.cache.entries;
  const entries = [];
  for (const record of store.records) {
    for (const key of indexKeys(index, record.value)) entries.push({ key, primaryKey: record.key, value: record.value });
  }
  entries.sort((a, b) => compareKeys(a.key, b.key) || compareKeys(a.primaryKey, b.primaryKey));
  index.cache = { revision: store.revision, entries };
  return entries;
};
const indexKeys = (index, value) => {
  const found = valueAt(value, index.keyPath);
  if (found === undefined) return [];
  if (index.multiEntry && Array.isArray(found)) {
    const keys = [];
    for (const item of found) {
      const key = toKey(item);
      if (key !== undefined && !keys.some((known) => compareKeys(known, key) === 0)) keys.push(key);
    }
    return keys;
  }
  const key = toKey(found);
  return key === undefined ? [] : [key];
};

// Stores a record: the operation of `put` and `add`.
const storeRecord = (store, value, key, noOverwrite) => {
  if (key === undefined && store.autoIncrement) {
    if (store.current > 2 ** 53) throw idbError('ConstraintError', 'The key generator has reached its maximum value.');
    key = store.current;
    store.current += 1;
    if (store.keyPath !== null) injectKey(value, store.keyPath, key);
  } else if (store.autoIncrement && typeof key === 'number' && key >= store.current) {
    store.current = Math.min(Math.floor(key) + 1, 2 ** 53 + 1);
  }
  const at = findRecord(store, key);
  const present = at < store.records.length && compareKeys(store.records[at].key, key) === 0;
  if (present && noOverwrite) throw idbError('ConstraintError', 'Key already exists in the object store.');
  for (const index of store.indexes.values()) {
    if (!index.unique) continue;
    for (const indexKey of indexKeys(index, value)) {
      const clash = store.records.some((record) => compareKeys(record.key, key) !== 0 && indexKeys(index, record.value).some((other) => compareKeys(other, indexKey) === 0));
      if (clash) throw idbError('ConstraintError', `Unable to add key to index '${index.name}': at least one key does not satisfy the uniqueness requirements.`);
    }
  }
  if (present) store.records[at] = { key, value };
  else store.records.splice(at, 0, { key, value });
  store.revision += 1;
  return key;
};
const deleteRecords = (store, range) => {
  const kept = store.records.filter((record) => !inRange(range, record.key));
  if (kept.length !== store.records.length) {
    store.records = kept;
    store.revision += 1;
  }
};

// Requests. -------------------------------------------------------------------

class IDBRequest extends EventTarget {
  constructor() {
    super();
    illegal();
  }

  get result() {
    const state = idbState(this);
    if (state.readyState !== 'done') throw idbError('InvalidStateError', 'The request has not finished.');
    return state.result;
  }

  get error() {
    const state = idbState(this);
    if (state.readyState !== 'done') throw idbError('InvalidStateError', 'The request has not finished.');
    return state.error;
  }

  get source() {
    return idbState(this).source;
  }

  get transaction() {
    return idbState(this).transaction;
  }

  get readyState() {
    return idbState(this).readyState;
  }
}
defineHandlers(IDBRequest.prototype, ['success', 'error']);
class IDBOpenDBRequest extends IDBRequest {}
defineHandlers(IDBOpenDBRequest.prototype, ['blocked', 'upgradeneeded']);
const makeRequest = (prototype, source, transaction) => {
  const request = Object.create(prototype);
  adopt(native.createTarget(), request);
  hidden(request, IDB, { source, transaction, readyState: 'pending', result: undefined, error: null });
  return request;
};

class IDBVersionChangeEvent extends Event {
  constructor(type, init = {}) {
    super(type, init);
    hidden(this, '_oldVersion', init.oldVersion === undefined ? 0 : Number(init.oldVersion));
    hidden(this, '_newVersion', init.newVersion === undefined || init.newVersion === null ? null : Number(init.newVersion));
  }

  get oldVersion() {
    return this._oldVersion;
  }

  get newVersion() {
    return this._newVersion;
  }
}

// Fires an event whose listeners may throw: whether one did.
const fireChecked = (target, constructor, type, init) => {
  const before = listenerErrors();
  const { event, allowed } = fire(target, constructor, type, init);
  return { event, allowed, threw: listenerErrors() !== before };
};

// Transactions. ---------------------------------------------------------------

class IDBTransaction extends EventTarget {
  constructor() {
    super();
    illegal();
  }

  get objectStoreNames() {
    return stringList(idbState(this).scope);
  }

  get mode() {
    return idbState(this).mode;
  }

  get durability() {
    return idbState(this).durability;
  }

  get db() {
    return idbState(this).connection;
  }

  get error() {
    return idbState(this).error;
  }

  objectStore(name) {
    const state = idbState(this);
    if (state.finished) throw idbError('InvalidStateError', 'The transaction has finished.');
    const store = state.database.stores.get(String(name));
    if (!store || !state.scope.includes(String(name))) throw idbError('NotFoundError', 'The specified object store was not found.');
    return storeObject(store, this);
  }

  abort() {
    const state = idbState(this);
    if (state.finished || state.committing) throw idbError('InvalidStateError', 'The transaction has finished.');
    abortTransaction(this, null);
  }

  commit() {
    const state = idbState(this);
    if (state.finished || state.committing) throw idbError('InvalidStateError', 'The transaction has finished.');
    if (!state.active) throw idbError('TransactionInactiveError', 'The transaction is not active.');
    state.commitRequested = true;
  }
}
defineHandlers(IDBTransaction.prototype, ['abort', 'complete', 'error']);

const running = [];
const makeTransaction = (connection, scope, mode, durability) => {
  const database = idbState(connection).database;
  const transaction = Object.create(IDBTransaction.prototype);
  adopt(native.createTarget(), transaction);
  const state = {
    connection,
    database,
    scope: [...scope].sort(),
    mode,
    durability,
    requests: [],
    active: true,
    started: false,
    finished: false,
    committing: false,
    commitRequested: false,
    error: null,
    snapshot: mode === 'versionchange' ? snapshotOf(database, [...database.stores.keys()]) : null,
    changed: false,
    stores: new Map(),
  };
  hidden(transaction, IDB, state);
  eventParents.set(transaction, connection);
  running.push(transaction);
  // A transaction is active in the task that made it, and its requests
  // start in later tasks.
  setTimeout(() => step(transaction), 0);
  return transaction;
};
// Whether an earlier transaction still has to finish first.
const waits = (transaction) => {
  const state = idbState(transaction);
  for (const other of running) {
    if (other === transaction) return false;
    const earlier = idbState(other);
    if (earlier.database !== state.database || earlier.finished) continue;
    if (earlier.mode === 'versionchange' || state.mode === 'versionchange') return true;
    if (earlier.mode === 'readonly' && state.mode === 'readonly') continue;
    if (earlier.scope.some((name) => state.scope.includes(name))) return true;
  }
  return false;
};
const snapshotOf = (database, names) => {
  const stores = new Map();
  for (const name of names) {
    const store = database.stores.get(name);
    if (store) stores.set(name, { store, records: store.records, current: store.current, indexes: new Map(store.indexes), name: store.name, indexNames: [...store.indexes.values()].map((index) => [index, index.name]) });
  }
  return { stores, all: new Map(database.stores), version: database.version };
};
// Runs a transaction's next request, or commits it when none is left.
const step = (transaction) => {
  const state = idbState(transaction);
  if (state.finished) return;
  // Requests are made while the transaction is active: in the task of the
  // last event and the microtasks after it, as browsers allow.
  state.active = false;
  if (!state.started) {
    if (waits(transaction)) {
      setTimeout(() => step(transaction), 1);
      return;
    }
    state.started = true;
    if (state.mode === 'readwrite') state.snapshot = snapshotOf(state.database, state.scope);
  }
  const next = state.requests.shift();
  if (!next) {
    if (state.pending) return;
    commitTransaction(transaction);
    return;
  }
  const request = next.request;
  const requestState = idbState(request);
  let result;
  let error = null;
  try {
    result = next.operation();
    if (state.mode !== 'readonly' && next.writes) state.changed = true;
  } catch (thrown) {
    if (!(thrown instanceof DOMException)) throw thrown;
    error = thrown;
  }
  requestState.readyState = 'done';
  state.active = true;
  if (error) {
    requestState.result = undefined;
    requestState.error = error;
    const { allowed, threw } = fireChecked(request, Event, 'error', { bubbles: true, cancelable: true });
    if (!state.finished && (allowed || threw)) abortTransaction(transaction, threw ? idbError('AbortError', 'An event listener threw.') : error);
  } else {
    requestState.result = result;
    requestState.error = null;
    if (next.after) next.after();
    const { threw } = fireChecked(request, Event, 'success', {});
    if (!state.finished && threw) abortTransaction(transaction, idbError('AbortError', 'An event listener threw.'));
  }
  if (!state.finished) setTimeout(() => step(transaction), 0);
};
const queueRequest = (transaction, source, operation, options = {}) => {
  const state = idbState(transaction);
  if (state.finished) throw idbError('TransactionInactiveError', 'The transaction has finished.');
  if (!state.active) throw idbError('TransactionInactiveError', 'The transaction is not active.');
  const request = options.request || makeRequest(IDBRequest.prototype, source, transaction);
  if (options.request) idbState(request).readyState = 'pending';
  eventParents.set(request, transaction);
  state.requests.push({ request, operation, writes: !!options.writes, after: options.after });
  return request;
};
const finish = (transaction) => {
  const state = idbState(transaction);
  state.finished = true;
  state.active = false;
  const at = running.indexOf(transaction);
  if (at >= 0) running.splice(at, 1);
};
const commitTransaction = (transaction) => {
  const state = idbState(transaction);
  state.committing = true;
  if (state.changed || state.mode === 'versionchange') saveDatabase(state.database);
  finish(transaction);
  fire(transaction, Event, 'complete', {});
  if (state.onFinish) state.onFinish(false);
};
const abortTransaction = (transaction, error) => {
  const state = idbState(transaction);
  if (state.finished) return;
  // Changes are undone.
  if (state.snapshot) {
    const database = state.database;
    if (state.mode === 'versionchange') {
      database.stores = state.snapshot.all;
      database.version = state.snapshot.version;
    }
    for (const [name, saved] of state.snapshot.stores) {
      saved.store.records = saved.records;
      saved.store.current = saved.current;
      saved.store.indexes = saved.indexes;
      for (const [index, name] of saved.indexNames) {
        index.deleted = false;
        index.name = name;
      }
      saved.store.name = saved.name;
      saved.store.deleted = false;
      saved.store.revision += 1;
      if (state.mode === 'versionchange') database.stores.set(name, saved.store);
    }
  }
  state.error = error;
  const pending = state.requests.splice(0);
  finish(transaction);
  for (const { request } of pending) {
    const requestState = idbState(request);
    requestState.readyState = 'done';
    requestState.result = undefined;
    requestState.error = idbError('AbortError', 'The transaction was aborted.');
    fire(request, Event, 'error', { bubbles: true, cancelable: true });
  }
  fire(transaction, Event, 'abort', { bubbles: true });
  if (state.onFinish) state.onFinish(true);
};

// Object stores and indexes. --------------------------------------------------

const stringList = (names) => {
  const list = [...names].sort();
  return Object.freeze(Object.assign(Object.create(DOMStringList.prototype), list, { length: list.length }));
};
class DOMStringList {
  constructor() {
    illegal();
  }

  item(index) {
    return this[index] ?? null;
  }

  contains(name) {
    return Array.prototype.includes.call(this, String(name));
  }

  [Symbol.iterator]() {
    return Array.prototype[Symbol.iterator].call(this);
  }
}

const storeObject = (store, transaction) => {
  const state = idbState(transaction);
  let object = state.stores.get(store);
  if (!object) {
    object = Object.create(IDBObjectStore.prototype);
    hidden(object, IDB, { store, transaction, indexes: new Map() });
    state.stores.set(store, object);
  }
  return object;
};
const usable = (object) => {
  const state = idbState(object);
  const transactionState = idbState(state.transaction);
  if (state.store.deleted || (state.index && state.index.deleted)) throw idbError('InvalidStateError', 'The object store or index has been deleted.');
  if (transactionState.finished || !transactionState.active) throw idbError('TransactionInactiveError', 'The transaction is not active.');
  return state;
};
const writable = (object) => {
  const state = usable(object);
  if (idbState(state.transaction).mode === 'readonly') throw idbError('ReadOnlyError', 'The transaction is read-only.');
  return state;
};
const cloneValue = (value) => {
  try {
    return structuredClone(value);
  } catch (error) {
    throw error instanceof DOMException ? error : idbError('DataCloneError', String(error && error.message));
  }
};
const resultList = (records, count, pick) => {
  const limit = count === undefined || count === 0 ? Infinity : count;
  return records.slice(0, limit).map(pick);
};
const countArgument = (count) => {
  if (count === undefined) return undefined;
  const number = Number(count);
  if (!Number.isFinite(number) || number < 0 || number > 2 ** 32 - 1) throw new TypeError('The count is out of range.');
  return Math.floor(number);
};

class IDBObjectStore {
  constructor() {
    illegal();
  }

  get name() {
    return idbState(this).store.name;
  }

  set name(value) {
    const state = idbState(this);
    const transactionState = idbState(state.transaction);
    if (transactionState.mode !== 'versionchange') throw idbError('InvalidStateError', 'Object stores are renamed in upgrades.');
    const name = String(value);
    if (name === state.store.name) return;
    const stores = transactionState.database.stores;
    if (stores.has(name)) throw idbError('ConstraintError', 'An object store with the name already exists.');
    stores.delete(state.store.name);
    state.store.name = name;
    stores.set(name, state.store);
    transactionState.scope = [...stores.keys()].sort();
  }

  get keyPath() {
    const path = idbState(this).store.keyPath;
    return Array.isArray(path) ? [...path] : path;
  }

  get indexNames() {
    return stringList(idbState(this).store.indexes.keys());
  }

  get transaction() {
    return idbState(this).transaction;
  }

  get autoIncrement() {
    return idbState(this).store.autoIncrement;
  }

  put(value, key) {
    return this._store(value, key, false);
  }

  add(value, key) {
    return this._store(value, key, true);
  }

  _store(value, key, noOverwrite) {
    const state = writable(this);
    const store = state.store;
    if (store.keyPath !== null && key !== undefined) throw idbError('DataError', 'The object store uses in-line keys and the key parameter was provided.');
    if (store.keyPath === null && !store.autoIncrement && key === undefined) throw idbError('DataError', 'The object store uses out-of-line keys and has no key generator and the key parameter was not provided.');
    let explicit = key === undefined ? undefined : requireKey(key);
    const clone = cloneValue(value);
    if (store.keyPath !== null) {
      const found = keyAt(clone, store.keyPath);
      if (found === undefined && valueAt(clone, store.keyPath) !== undefined) throw idbError('DataError', 'Evaluating the object store\'s key path yielded a value that is not a valid key.');
      if (found === undefined && !store.autoIncrement) throw idbError('DataError', 'Evaluating the object store\'s key path did not yield a value.');
      if (found === undefined && !canInjectKey(clone, store.keyPath)) throw idbError('DataError', 'A generated key could not be inserted into the value.');
      explicit = found;
    }
    return queueRequest(state.transaction, this, () => keyValue(storeRecord(store, clone, explicit, noOverwrite)), { writes: true });
  }

  delete(query) {
    const state = writable(this);
    const range = toRange(query, true);
    return queueRequest(state.transaction, this, () => {
      deleteRecords(state.store, range);
      return undefined;
    }, { writes: true });
  }

  clear() {
    const state = writable(this);
    return queueRequest(state.transaction, this, () => {
      state.store.records = [];
      state.store.revision += 1;
      return undefined;
    }, { writes: true });
  }

  get(query) {
    const state = usable(this);
    const range = toRange(query, true);
    return queueRequest(state.transaction, this, () => {
      const record = state.store.records.find((item) => inRange(range, item.key));
      return record ? cloneValue(record.value) : undefined;
    });
  }

  getKey(query) {
    const state = usable(this);
    const range = toRange(query, true);
    return queueRequest(state.transaction, this, () => {
      const record = state.store.records.find((item) => inRange(range, item.key));
      return record ? keyValue(record.key) : undefined;
    });
  }

  getAll(query, count) {
    const state = usable(this);
    const range = toRange(query, false);
    const limit = countArgument(count);
    return queueRequest(state.transaction, this, () => resultList(recordsIn(state.store, range), limit, (record) => cloneValue(record.value)));
  }

  getAllKeys(query, count) {
    const state = usable(this);
    const range = toRange(query, false);
    const limit = countArgument(count);
    return queueRequest(state.transaction, this, () => resultList(recordsIn(state.store, range), limit, (record) => keyValue(record.key)));
  }

  count(query) {
    const state = usable(this);
    const range = toRange(query, false);
    return queueRequest(state.transaction, this, () => recordsIn(state.store, range).length);
  }

  openCursor(query, direction = 'next') {
    return openCursor(this, query, direction, true);
  }

  openKeyCursor(query, direction = 'next') {
    return openCursor(this, query, direction, false);
  }

  index(name) {
    const state = idbState(this);
    if (state.store.deleted) throw idbError('InvalidStateError', 'The object store has been deleted.');
    if (idbState(state.transaction).finished) throw idbError('InvalidStateError', 'The transaction has finished.');
    const index = state.store.indexes.get(String(name));
    if (!index) throw idbError('NotFoundError', 'The specified index was not found.');
    let object = state.indexes.get(index);
    if (!object) {
      object = Object.create(IDBIndex.prototype);
      hidden(object, IDB, { store: state.store, index, transaction: state.transaction, objectStore: this });
      state.indexes.set(index, object);
    }
    return object;
  }

  createIndex(name, keyPath, options = {}) {
    const state = idbState(this);
    const transactionState = idbState(state.transaction);
    if (transactionState.mode !== 'versionchange') throw idbError('InvalidStateError', 'Indexes are created in upgrades.');
    if (state.store.deleted) throw idbError('InvalidStateError', 'The object store has been deleted.');
    if (!transactionState.active) throw idbError('TransactionInactiveError', 'The transaction is not active.');
    name = String(name);
    if (state.store.indexes.has(name)) throw idbError('ConstraintError', 'An index with the name already exists.');
    const path = normalKeyPath(keyPath);
    if (!validKeyPath(path)) throw idbError('SyntaxError', 'The key path is not valid.');
    const multiEntry = !!(options && options.multiEntry);
    if (multiEntry && Array.isArray(path)) throw idbError('InvalidAccessError', 'A multi-entry index cannot have an array key path.');
    const index = { name, keyPath: path, unique: !!(options && options.unique), multiEntry, deleted: false };
    if (index.unique) {
      const seen = [];
      for (const entry of indexEntries(state.store, index)) {
        if (seen.length && compareKeys(seen[seen.length - 1], entry.key) === 0) {
          // An upgrade whose new unique index has duplicates aborts.
          setTimeout(() => abortTransaction(state.transaction, idbError('ConstraintError', 'The index has duplicate keys.')), 0);
          break;
        }
        seen.push(entry.key);
      }
    }
    state.store.indexes.set(name, index);
    transactionState.changed = true;
    return this.index(name);
  }

  deleteIndex(name) {
    const state = idbState(this);
    const transactionState = idbState(state.transaction);
    if (transactionState.mode !== 'versionchange') throw idbError('InvalidStateError', 'Indexes are deleted in upgrades.');
    const index = state.store.indexes.get(String(name));
    if (!index) throw idbError('NotFoundError', 'The specified index was not found.');
    index.deleted = true;
    state.store.indexes.delete(String(name));
    transactionState.changed = true;
  }
}

class IDBIndex {
  constructor() {
    illegal();
  }

  get name() {
    return idbState(this).index.name;
  }

  set name(value) {
    const state = idbState(this);
    if (idbState(state.transaction).mode !== 'versionchange') throw idbError('InvalidStateError', 'Indexes are renamed in upgrades.');
    const name = String(value);
    if (name === state.index.name) return;
    if (state.store.indexes.has(name)) throw idbError('ConstraintError', 'An index with the name already exists.');
    state.store.indexes.delete(state.index.name);
    state.index.name = name;
    state.store.indexes.set(name, state.index);
  }

  get objectStore() {
    return idbState(this).objectStore;
  }

  get keyPath() {
    const path = idbState(this).index.keyPath;
    return Array.isArray(path) ? [...path] : path;
  }

  get multiEntry() {
    return idbState(this).index.multiEntry;
  }

  get unique() {
    return idbState(this).index.unique;
  }

  get(query) {
    const state = usable(this);
    const range = toRange(query, true);
    return queueRequest(state.transaction, this, () => {
      const entry = indexEntries(state.store, state.index).find((item) => inRange(range, item.key));
      return entry ? cloneValue(entry.value) : undefined;
    });
  }

  getKey(query) {
    const state = usable(this);
    const range = toRange(query, true);
    return queueRequest(state.transaction, this, () => {
      const entry = indexEntries(state.store, state.index).find((item) => inRange(range, item.key));
      return entry ? keyValue(entry.primaryKey) : undefined;
    });
  }

  getAll(query, count) {
    const state = usable(this);
    const range = toRange(query, false);
    const limit = countArgument(count);
    return queueRequest(state.transaction, this, () => resultList(indexEntries(state.store, state.index).filter((entry) => inRange(range, entry.key)), limit, (entry) => cloneValue(entry.value)));
  }

  getAllKeys(query, count) {
    const state = usable(this);
    const range = toRange(query, false);
    const limit = countArgument(count);
    return queueRequest(state.transaction, this, () => resultList(indexEntries(state.store, state.index).filter((entry) => inRange(range, entry.key)), limit, (entry) => keyValue(entry.primaryKey)));
  }

  count(query) {
    const state = usable(this);
    const range = toRange(query, false);
    return queueRequest(state.transaction, this, () => indexEntries(state.store, state.index).filter((entry) => inRange(range, entry.key)).length);
  }

  openCursor(query, direction = 'next') {
    return openCursor(this, query, direction, true);
  }

  openKeyCursor(query, direction = 'next') {
    return openCursor(this, query, direction, false);
  }
}

// Cursors. --------------------------------------------------------------------

class IDBCursor {
  constructor() {
    illegal();
  }

  get source() {
    return idbState(this).source;
  }

  get direction() {
    return idbState(this).direction;
  }

  get key() {
    const state = idbState(this);
    return state.position === undefined ? undefined : keyValue(state.position);
  }

  get primaryKey() {
    const state = idbState(this);
    return state.primaryKey === undefined ? undefined : keyValue(state.primaryKey);
  }

  get request() {
    return idbState(this).request;
  }

  advance(count) {
    const number = Number(count);
    if (!Number.isFinite(number) || number < 1 || number > 2 ** 32 - 1) throw new TypeError('The count must be positive.');
    this._next(Math.floor(number), undefined, undefined);
  }

  continue(key) {
    const state = idbState(this);
    let target;
    if (key !== undefined) {
      target = requireKey(key);
      const order = compareKeys(target, state.position);
      if (state.direction.startsWith('next') ? order <= 0 : order >= 0) throw idbError('DataError', 'The key is not past the cursor position.');
    }
    this._next(1, target, undefined);
  }

  continuePrimaryKey(key, primaryKey) {
    const state = idbState(this);
    if (!state.index) throw idbError('InvalidAccessError', 'The cursor is not an index cursor.');
    if (state.direction.endsWith('unique')) throw idbError('InvalidAccessError', 'The cursor direction is unique.');
    const target = requireKey(key);
    const primary = requireKey(primaryKey);
    const order = compareKeys(target, state.position) || compareKeys(primary, state.primaryKey);
    if (state.direction === 'next' ? order <= 0 : order >= 0) throw idbError('DataError', 'The key is not past the cursor position.');
    this._next(1, target, primary);
  }

  _next(count, target, primary) {
    const state = idbState(this);
    usable(state.holder);
    if (!state.gotValue) throw idbError('InvalidStateError', 'The cursor is being iterated or has iterated past its end.');
    state.gotValue = false;
    queueRequest(state.transaction, state.source, () => iterate(this, count, target, primary), { request: state.request });
  }

  update(value) {
    const state = idbState(this);
    const holder = writable(state.holder);
    if (!state.gotValue || !state.withValue) throw idbError('InvalidStateError', 'The cursor is being iterated or has no value.');
    const store = holder.store;
    const clone = cloneValue(value);
    if (store.keyPath !== null) {
      const found = keyAt(clone, store.keyPath);
      if (found === undefined || compareKeys(found, state.primaryKey) !== 0) throw idbError('DataError', 'The key path of the new value does not match the cursor.');
    }
    const primaryKey = state.primaryKey;
    return queueRequest(state.transaction, this, () => keyValue(storeRecord(store, clone, primaryKey, false)), { writes: true });
  }

  delete() {
    const state = idbState(this);
    const holder = writable(state.holder);
    if (!state.gotValue || !state.withValue) throw idbError('InvalidStateError', 'The cursor is being iterated or has no value.');
    const key = state.primaryKey;
    return queueRequest(state.transaction, this, () => {
      deleteRecords(holder.store, { lower: key, upper: key, lowerOpen: false, upperOpen: false });
      return undefined;
    }, { writes: true });
  }
}
class IDBCursorWithValue extends IDBCursor {
  get value() {
    return idbState(this).value;
  }
}

const directions = ['next', 'nextunique', 'prev', 'prevunique'];
const openCursor = (holder, query, direction, withValue) => {
  const state = usable(holder);
  const range = toRange(query, false);
  direction = String(direction);
  if (!directions.includes(direction)) throw new TypeError(`The direction '${direction}' is not valid.`);
  const cursor = Object.create((withValue ? IDBCursorWithValue : IDBCursor).prototype);
  const cursorState = {
    source: holder,
    holder,
    store: state.store,
    index: state.index || null,
    transaction: state.transaction,
    direction,
    range,
    withValue,
    position: undefined,
    primaryKey: undefined,
    value: undefined,
    gotValue: false,
    request: null,
  };
  hidden(cursor, IDB, cursorState);
  cursorState.request = queueRequest(state.transaction, holder, () => iterate(cursor, 1, undefined, undefined));
  return cursorState.request;
};
// Where an entry sorts against a key and, if given, a primary key.
const entryOrder = (entry, isIndex, key, primary) => {
  const order = compareKeys(entry.key, key);
  if (order !== 0 || primary === undefined) return order;
  return compareKeys(isIndex ? entry.primaryKey : entry.key, primary);
};
// The first entry past (`strict`) or at a key and primary key.
const entryAt = (entries, isIndex, key, primary, strict) => {
  let low = 0;
  let high = entries.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    const order = entryOrder(entries[middle], isIndex, key, primary);
    if (strict ? order <= 0 : order < 0) low = middle + 1;
    else high = middle;
  }
  return low;
};
// Moves a cursor `count` entries on, to `target` (and `primary`) if given:
// the cursor, or null past the end.
const iterate = (cursor, count, target, primary) => {
  const state = idbState(cursor);
  const forward = state.direction.startsWith('next');
  const unique = state.direction.endsWith('unique');
  const isIndex = !!state.index;
  const entries = isIndex ? indexEntries(state.store, state.index) : state.store.records;
  const range = state.range;
  let position = state.position;
  let positionPrimary = isIndex && !unique ? state.primaryKey : undefined;
  let found = null;
  for (let remaining = count; remaining > 0; remaining--) {
    found = null;
    let at;
    if (forward) {
      at = 0;
      if (position !== undefined) at = Math.max(at, entryAt(entries, isIndex, position, positionPrimary, true));
      if (target !== undefined) at = Math.max(at, entryAt(entries, isIndex, target, primary, false));
      if (range.lower !== undefined) at = Math.max(at, entryAt(entries, isIndex, range.lower, undefined, range.lowerOpen));
    } else {
      at = entries.length - 1;
      if (position !== undefined) at = Math.min(at, entryAt(entries, isIndex, position, positionPrimary, false) - 1);
      if (target !== undefined) at = Math.min(at, entryAt(entries, isIndex, target, primary, true) - 1);
      if (range.upper !== undefined) at = Math.min(at, entryAt(entries, isIndex, range.upper, undefined, !range.upperOpen) - 1);
      // A unique backward cursor stops at the first entry of a key.
      if (unique) {
        while (at > 0 && compareKeys(entries[at - 1].key, entries[at].key) === 0) at--;
      }
    }
    const entry = entries[at];
    if (!entry || !inRange(range, entry.key)) break;
    found = entry;
    position = found.key;
    positionPrimary = isIndex && !unique ? found.primaryKey : undefined;
    target = undefined;
    primary = undefined;
  }
  if (!found) {
    state.position = undefined;
    state.primaryKey = undefined;
    state.value = undefined;
    return null;
  }
  state.position = found.key;
  state.primaryKey = isIndex ? found.primaryKey : found.key;
  state.value = state.withValue ? cloneValue(found.value) : undefined;
  state.gotValue = true;
  return cursor;
};

// Connections. ----------------------------------------------------------------

class IDBDatabase extends EventTarget {
  constructor() {
    super();
    illegal();
  }

  get name() {
    return idbState(this).database.name;
  }

  get version() {
    return idbState(this).version;
  }

  get objectStoreNames() {
    const state = idbState(this);
    return stringList(state.upgrade ? state.database.stores.keys() : state.names);
  }

  createObjectStore(name, options = {}) {
    const state = idbState(this);
    const upgrade = state.upgrade;
    if (!upgrade) throw idbError('InvalidStateError', 'Object stores are created in upgrades.');
    if (!idbState(upgrade).active) throw idbError('TransactionInactiveError', 'The transaction is not active.');
    name = String(name);
    const keyPath = normalKeyPath(options && options.keyPath);
    const autoIncrement = !!(options && options.autoIncrement);
    if (keyPath !== null && !validKeyPath(keyPath)) throw idbError('SyntaxError', 'The key path is not valid.');
    if (state.database.stores.has(name)) throw idbError('ConstraintError', 'An object store with the name already exists.');
    if (autoIncrement && (keyPath === '' || Array.isArray(keyPath))) throw idbError('InvalidAccessError', 'A key generator needs a non-empty, non-array key path.');
    const store = newStore(name, keyPath, autoIncrement);
    state.database.stores.set(name, store);
    const transactionState = idbState(upgrade);
    transactionState.scope = [...state.database.stores.keys()].sort();
    transactionState.changed = true;
    return storeObject(store, upgrade);
  }

  deleteObjectStore(name) {
    const state = idbState(this);
    const upgrade = state.upgrade;
    if (!upgrade) throw idbError('InvalidStateError', 'Object stores are deleted in upgrades.');
    if (!idbState(upgrade).active) throw idbError('TransactionInactiveError', 'The transaction is not active.');
    const store = state.database.stores.get(String(name));
    if (!store) throw idbError('NotFoundError', 'The specified object store was not found.');
    store.deleted = true;
    state.database.stores.delete(String(name));
    const transactionState = idbState(upgrade);
    transactionState.scope = [...state.database.stores.keys()].sort();
    transactionState.changed = true;
  }

  transaction(names, mode = 'readonly', options = {}) {
    const state = idbState(this);
    if (state.closePending) throw idbError('InvalidStateError', 'The database connection is closing.');
    if (state.upgrade && !idbState(state.upgrade).finished) throw idbError('InvalidStateError', 'A version change transaction is running.');
    const list = typeof names === 'string' ? [names] : [...names].map(String);
    const scope = [...new Set(list)];
    for (const name of scope) {
      if (!state.database.stores.has(name)) throw idbError('NotFoundError', 'One of the specified object stores was not found.');
    }
    if (scope.length === 0) throw idbError('InvalidAccessError', 'The transaction needs at least one object store.');
    if (mode !== 'readonly' && mode !== 'readwrite') throw new TypeError(`The mode '${mode}' is not valid.`);
    const durability = (options && options.durability) || 'default';
    return makeTransaction(this, scope, mode, durability);
  }

  close() {
    const state = idbState(this);
    state.closePending = true;
    state.database.connections.delete(this);
  }
}
defineHandlers(IDBDatabase.prototype, ['abort', 'close', 'error', 'versionchange']);

const makeConnection = (database) => {
  const connection = Object.create(IDBDatabase.prototype);
  adopt(native.createTarget(), connection);
  hidden(connection, IDB, { database, version: database.version, names: [...database.stores.keys()], closePending: false, upgrade: null });
  database.connections.add(connection);
  return connection;
};

// Opening and deleting run one at a time per database, each once the other
// connections closed after `versionchange`.
const runQueued = (database) => {
  const next = database.queue[0];
  if (!next || next.running) return;
  next.running = true;
  setTimeout(() => next.run(() => {
    database.queue.shift();
    runQueued(database);
  }), 0);
};
const settleRequest = (request, result, error) => {
  const state = idbState(request);
  state.readyState = 'done';
  state.result = result;
  state.error = error;
  if (error) fire(request, Event, 'error', { bubbles: true, cancelable: true });
  else fire(request, Event, 'success', {});
};
// Asks the other connections to close, then calls `then` once they have.
const closeOthers = (database, request, oldVersion, newVersion, then) => {
  const others = [...database.connections].filter((connection) => !idbState(connection).closePending);
  for (const connection of others) fire(connection, IDBVersionChangeEvent, 'versionchange', { oldVersion, newVersion });
  const open = () => [...database.connections].some((connection) => !idbState(connection).closePending);
  if (!open()) {
    then();
    return;
  }
  fire(request, IDBVersionChangeEvent, 'blocked', { oldVersion, newVersion });
  const wait = () => (open() ? setTimeout(wait, 5) : then());
  setTimeout(wait, 5);
};

const openDatabase = (request, name, version) => (done) => {
  const database = databaseNamed(name);
  const target = version === undefined ? database.version || 1 : version;
  if (target < database.version) {
    settleRequest(request, undefined, idbError('VersionError', `The requested version (${target}) is less than the existing version (${database.version}).`));
    done();
    return;
  }
  if (target === database.version) {
    settleRequest(request, makeConnection(database), null);
    done();
    return;
  }
  const oldVersion = database.version;
  closeOthers(database, request, oldVersion, target, () => {
    const connection = makeConnection(database);
    const connectionState = idbState(connection);
    const upgrade = makeTransaction(connection, [...database.stores.keys()], 'versionchange', 'default');
    database.version = target;
    connectionState.version = target;
    const upgradeState = idbState(upgrade);
    connectionState.upgrade = upgrade;
    upgradeState.pending = true;
    upgradeState.onFinish = (aborted) => {
      connectionState.upgrade = null;
      connectionState.names = [...database.stores.keys()];
      const requestState = idbState(request);
      requestState.transaction = null;
      if (aborted) {
        connectionState.version = oldVersion;
        connection.close();
        if (oldVersion === 0) databases.delete(name);
        settleRequest(request, undefined, idbError('AbortError', 'The version change transaction was aborted.'));
      } else settleRequest(request, connection, null);
      done();
    };
    const requestState = idbState(request);
    requestState.readyState = 'done';
    requestState.result = connection;
    requestState.transaction = upgrade;
    eventParents.set(request, null);
    const { threw } = fireChecked(request, IDBVersionChangeEvent, 'upgradeneeded', { oldVersion, newVersion: target });
    upgradeState.pending = false;
    if (threw) abortTransaction(upgrade, idbError('AbortError', 'An upgradeneeded listener threw.'));
  });
};

class IDBFactory {
  constructor() {
    illegal();
  }

  open(name, version) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'open' on 'IDBFactory': 1 argument required, but only 0 present.");
    let target;
    if (version !== undefined) {
      target = Number(version);
      if (!Number.isFinite(target) || target < 1 || target > 2 ** 53 - 1) throw new TypeError(`The version provided must be a positive integer: ${version}`);
      target = Math.floor(target);
    }
    name = String(name);
    const request = makeRequest(IDBOpenDBRequest.prototype, null, null);
    const database = databaseNamed(name);
    database.queue.push({ run: openDatabase(request, name, target) });
    runQueued(database);
    return request;
  }

  deleteDatabase(name) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'deleteDatabase' on 'IDBFactory': 1 argument required, but only 0 present.");
    name = String(name);
    const request = makeRequest(IDBOpenDBRequest.prototype, null, null);
    const database = databaseNamed(name);
    database.queue.push({
      run: (done) => {
        const oldVersion = database.version;
        closeOthers(database, request, oldVersion, null, () => {
          for (const store of database.stores.values()) store.deleted = true;
          database.stores = new Map();
          database.version = 0;
          if (oldVersion > 0) forgetDatabase(name);
          const state = idbState(request);
          state.readyState = 'done';
          state.result = undefined;
          fire(request, IDBVersionChangeEvent, 'success', { oldVersion, newVersion: null });
          done();
        });
      },
    });
    runQueued(database);
    return request;
  }

  databases() {
    const names = new Set(savedNames());
    for (const [name, database] of databases) if (exists(database)) names.add(name);
    const list = [];
    for (const name of names) {
      const database = databaseNamed(name);
      if (exists(database)) list.push({ name, version: database.version });
    }
    return Promise.resolve(list);
  }

  cmp(first, second) {
    return compareKeys(requireKey(first), requireKey(second));
  }
}
const indexedDB = Object.create(IDBFactory.prototype);

for (const [name, value] of Object.entries({
  indexedDB,
  IDBFactory,
  IDBDatabase,
  IDBTransaction,
  IDBObjectStore,
  IDBIndex,
  IDBCursor,
  IDBCursorWithValue,
  IDBKeyRange,
  IDBRequest,
  IDBOpenDBRequest,
  IDBVersionChangeEvent,
  DOMStringList,
})) {
  hidden(global, name, value);
}
