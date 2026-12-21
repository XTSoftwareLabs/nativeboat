// What a window the page opens blank inherits of the page's global: the
// globals the runtime defines, as they are once it has defined them all, and
// not those the page's own scripts add. A new window in a browser has a global
// of its own, without the opener's expando properties, which pages tell their
// windows apart by (VS Code's `vscodeWindowId`). This part comes last.
// --------------------------------------------------------------------------

const openedGlobals = Object.create(Object.getPrototypeOf(global));
for (const key of Reflect.ownKeys(global)) {
  Object.defineProperty(openedGlobals, key, Object.getOwnPropertyDescriptor(global, key));
}
