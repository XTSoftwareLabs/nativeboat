// Microtask ordering of await forms against a counter that logs one line
// per tick, and a tree refresh (VS Code's AsyncDataTree._updateChildren)
// that waits for a render event fired one microtask after it subscribes.
const lines = [];
const log = [];
const out = (text) => log.push(text);
function ticks(name, count) {
  let n = 0;
  const step = () => { out(name + ' tick ' + n); if (++n < count) Promise.resolve().then(step); };
  Promise.resolve().then(step);
}
async function plain() { return 1; }
async function awaited() { await null; return 2; }
async function returnsPromise() { return Promise.resolve(3); }
async function returnsAsync() { return awaited(); }
async function finallyAwait() { try { await null; return 4; } finally { out('finally ran'); } }
async function tryFinallyAwait() { try { await awaited(); } finally { out('cleared'); } return 5; }
const cases = [
  ['await value', async () => await 7],
  ['await resolved', async () => await Promise.resolve(8)],
  ['await plain()', async () => await plain()],
  ['await awaited()', async () => await awaited()],
  ['await returnsPromise()', async () => await returnsPromise()],
  ['await returnsAsync()', async () => await returnsAsync()],
  ['await finallyAwait()', async () => await finallyAwait()],
  ['await tryFinallyAwait()', async () => await tryFinallyAwait()],
  ['then chain', () => Promise.resolve(9).then((v) => v)],
  ['thenable', async () => await { then(resolve) { resolve(10); } }],
];
async function run() {
  for (const [name, start] of cases) {
    log.length = 0;
    ticks('c', 8);
    const value = await start();
    out(name + ' = ' + value);
    await new Promise((resolve) => setTimeout(resolve, 1));
    lines.push(log.join(' | '));
  }
}
class TreeError extends Error { constructor(user, message) { super(`TreeError [${user}] ${message}`); } }
class Emitter {
  constructor() { this.listeners = []; }
  get event() { return (listener) => { this.listeners.push(listener); }; }
  fire(value) { const listeners = this.listeners; this.listeners = []; for (const listener of listeners) listener(value); }
}
const toPromise = (event) => new Promise((resolve) => event(resolve));
class Inner {
  rerender(node) { this.find(node); }
  find(node) { if (!node.inTree) throw new TreeError('FileExplorer', 'Tree element not found: ' + node); }
}
class Tree {
  constructor() { this.root = { element: 'input', refreshPromise: undefined, inTree: false }; this.tree = new Inner(); this.rendered = new Emitter(); }
  async refreshNode(node) {
    node.refreshPromise = this.doRefresh(node);
    try { await node.refreshPromise; } finally { node.refreshPromise = undefined; }
  }
  async doRefresh(node) { await null; await Promise.all([Promise.resolve(1), (async () => 2)()]); }
  async refreshAndRenderNode(node) {
    await this.refreshNode(node);
    out('render');
    this.rendered.fire();
  }
  async _updateChildren(element = this.root.element, recursive = true, rerender = false) {
    if (typeof this.root.element === 'undefined') throw new TreeError('FileExplorer', 'Tree input not set');
    if (this.root.refreshPromise) {
      await this.root.refreshPromise;
      out('waiting for render');
      await toPromise(this.rendered.event);
      out('rendered');
    }
    await this.refreshAndRenderNode(this.root, recursive);
    if (rerender) {
      try { this.tree.rerender(this.root); } catch { out('missing node is fine'); }
    }
  }
  updateChildren(element, recursive, rerender) { return this._updateChildren(element, recursive, rerender); }
}
const tree = new Tree();
async function setEditable() {
  await null;
  await tree.updateChildren('input', false, true);
  out('highlight');
}
async function race() {
  log.length = 0;
  const first = tree.refreshAndRenderNode(tree.root);
  const second = (async () => { try { await setEditable(); } catch (error) { out('rejected ' + error.message); } })();
  await Promise.all([first, second]);
  out('done');
  lines.push(log.join(' | '));
}
(async () => { await run(); await race(); })();
export const result = { toString() { return lines.join('\n'); } };
