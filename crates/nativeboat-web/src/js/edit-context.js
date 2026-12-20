// EditContext: text input an element takes without being editable. The page
// keeps the text and draws it; typing, deleting and IME compositions edit the
// context's copy and tell the page with textupdate events, as Chromium's do.
// --------------------------------------------------------------------------

const EDIT_CONTEXT = Symbol('nativeboat.editContext');
// The context each element is associated with.
const editContexts = new WeakMap();
// The elements an EditContext can be associated with: those that can host a
// shadow tree, and canvas.
const editContextHosts = new Set([
  'article', 'aside', 'blockquote', 'body', 'div', 'footer', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6',
  'header', 'main', 'nav', 'p', 'section', 'span', 'canvas',
]);

// Tells the page where the focused element's context takes text input, so
// an IME shows its candidates there: the selection bounds, from the corner of
// the element's border box so that they scroll with it.
const showInputBounds = (context) => {
  const { element, selectionBounds: bounds } = context[EDIT_CONTEXT];
  if (!element || native.focused() !== element[ID]) return;
  const box = element.getBoundingClientRect();
  native.inputBounds(element[ID], bounds.x - box.x, bounds.y - box.y, bounds.width, bounds.height);
};

const offsetIn = (value, length) => Math.min(Math.max(0, Math.trunc(Number(value)) || 0), length);
const requireRect = (rect, method) => {
  if (!(rect instanceof DOMRectReadOnly)) {
    throw new TypeError(`Failed to execute '${method}' on 'EditContext': parameter 1 is not of type 'DOMRect'.`);
  }
  return new DOMRect(rect.x, rect.y, rect.width, rect.height);
};

class TextFormat {
  constructor(init = {}) {
    init ??= {};
    hidden(this, '_rangeStart', Number(init.rangeStart ?? 0));
    hidden(this, '_rangeEnd', Number(init.rangeEnd ?? 0));
    hidden(this, '_underlineStyle', String(init.underlineStyle ?? 'none'));
    hidden(this, '_underlineThickness', String(init.underlineThickness ?? 'none'));
  }
  get rangeStart() { return this._rangeStart; }
  get rangeEnd() { return this._rangeEnd; }
  get underlineStyle() { return this._underlineStyle; }
  get underlineThickness() { return this._underlineThickness; }
}

const TextUpdateEvent = eventClass('TextUpdateEvent', Event, {
  updateRangeStart: 0, updateRangeEnd: 0, text: '', selectionStart: 0, selectionEnd: 0,
});
class TextFormatUpdateEvent extends Event {
  constructor(type, init = {}) {
    init ??= {};
    super(type, init);
    hidden(this, '_formats', [...(init.textFormats ?? [])]);
  }
  getTextFormats() {
    return [...this._formats];
  }
}
const CharacterBoundsUpdateEvent = eventClass('CharacterBoundsUpdateEvent', Event, { rangeStart: 0, rangeEnd: 0 });

class EditContext extends EventTarget {
  constructor(init = {}) {
    super();
    init ??= {};
    const text = init.text === undefined ? '' : String(init.text);
    const start = offsetIn(init.selectionStart ?? 0, text.length);
    hidden(this, EDIT_CONTEXT, {
      text,
      selectionStart: start,
      selectionEnd: offsetIn(init.selectionEnd ?? start, text.length),
      element: null,
      // The composition's range while an IME composes.
      composition: null,
      controlBounds: new DOMRect(),
      selectionBounds: new DOMRect(),
      characterBoundsRangeStart: 0,
      characterBounds: [],
      handlers: {},
    });
  }

  get text() { return this[EDIT_CONTEXT].text; }
  get selectionStart() { return this[EDIT_CONTEXT].selectionStart; }
  get selectionEnd() { return this[EDIT_CONTEXT].selectionEnd; }
  get characterBoundsRangeStart() { return this[EDIT_CONTEXT].characterBoundsRangeStart; }

  updateText(rangeStart, rangeEnd, text) {
    const state = this[EDIT_CONTEXT];
    let start = offsetIn(rangeStart, state.text.length), end = offsetIn(rangeEnd, state.text.length);
    if (start > end) [start, end] = [end, start];
    state.text = state.text.slice(0, start) + String(text) + state.text.slice(end);
    state.selectionStart = Math.min(state.selectionStart, state.text.length);
    state.selectionEnd = Math.min(state.selectionEnd, state.text.length);
  }

  updateSelection(start, end) {
    const state = this[EDIT_CONTEXT];
    state.selectionStart = offsetIn(start, state.text.length);
    state.selectionEnd = offsetIn(end, state.text.length);
  }

  updateControlBounds(controlBounds) {
    this[EDIT_CONTEXT].controlBounds = requireRect(controlBounds, 'updateControlBounds');
  }

  updateSelectionBounds(selectionBounds) {
    this[EDIT_CONTEXT].selectionBounds = requireRect(selectionBounds, 'updateSelectionBounds');
    showInputBounds(this);
  }

  updateCharacterBounds(rangeStart, characterBounds) {
    const state = this[EDIT_CONTEXT];
    state.characterBoundsRangeStart = Math.max(0, Math.trunc(Number(rangeStart)) || 0);
    state.characterBounds = [...characterBounds].map((rect) => requireRect(rect, 'updateCharacterBounds'));
  }

  characterBounds() {
    return this[EDIT_CONTEXT].characterBounds.map((rect) => new DOMRect(rect.x, rect.y, rect.width, rect.height));
  }

  attachedElements() {
    const { element } = this[EDIT_CONTEXT];
    return element ? [element] : [];
  }
}

// The event handler properties of an EditContext.
for (const type of ['textupdate', 'textformatupdate', 'characterboundsupdate', 'compositionstart', 'compositionend']) {
  Object.defineProperty(EditContext.prototype, `on${type}`, {
    get() {
      return this[EDIT_CONTEXT].handlers[type]?.handler ?? null;
    },
    set(handler) {
      const handlers = this[EDIT_CONTEXT].handlers;
      if (handlers[type]) this.removeEventListener(type, handlers[type].listener);
      delete handlers[type];
      if (typeof handler !== 'function') return;
      const listener = function (event) {
        const result = handler.call(this, event);
        if (result === false) event.preventDefault();
      };
      handlers[type] = { handler, listener };
      this.addEventListener(type, listener);
    },
    configurable: true,
    enumerable: true,
  });
}

Object.defineProperty(HTMLElement.prototype, 'editContext', {
  get() {
    return editContexts.get(this) ?? null;
  },
  set(context) {
    if (context === null || context === undefined) {
      const previous = editContexts.get(this);
      if (previous) previous[EDIT_CONTEXT].element = null;
      editContexts.delete(this);
      native.inputBounds(null);
      return;
    }
    if (!(context instanceof EditContext)) {
      throw new TypeError("Failed to set the 'editContext' property on 'HTMLElement': The provided value is not of type 'EditContext'.");
    }
    const name = this.localName;
    if (!editContextHosts.has(name) && !name.includes('-')) {
      throw new DOMException(`Failed to set the 'editContext' property on 'HTMLElement': This element does not support EditContext.`, 'NotSupportedError');
    }
    const state = context[EDIT_CONTEXT];
    if (state.element === this) return;
    if (state.element) {
      throw new DOMException("Failed to set the 'editContext' property on 'HTMLElement': The EditContext is already associated with another element.", 'NotSupportedError');
    }
    const previous = editContexts.get(this);
    if (previous) previous[EDIT_CONTEXT].element = null;
    state.element = this;
    editContexts.set(this, context);
    showInputBounds(context);
  },
  configurable: true,
  enumerable: true,
});

// The context of the focused element, which takes the text the user types.
const focusedEditContext = () => {
  const target = wrap(native.focused());
  const context = target && editContexts.get(target);
  return context && target.isConnected ? context : null;
};

// Replaces the context's text from `start` to `end` with `text`, leaving the
// selection at `caret`, and tells the page.
const editContextReplace = (context, start, end, text, caret = start + text.length) => {
  const state = context[EDIT_CONTEXT];
  state.text = state.text.slice(0, start) + text + state.text.slice(end);
  state.selectionStart = state.selectionEnd = caret;
  fire(context, TextUpdateEvent, 'textupdate', {
    updateRangeStart: start, updateRangeEnd: end, text, selectionStart: caret, selectionEnd: caret,
  });
};

const editContextSelection = (context) => {
  const { selectionStart, selectionEnd } = context[EDIT_CONTEXT];
  return [Math.min(selectionStart, selectionEnd), Math.max(selectionStart, selectionEnd)];
};

// Text typed or pasted into the focused element's context: a cancelable
// beforeinput at the element, then the edit.
const editContextInsert = (context, text, inputType = 'insertText') => {
  const element = context[EDIT_CONTEXT].element;
  const data = inputType === 'insertText' ? text : null;
  const init = { bubbles: true, composed: true, cancelable: true, inputType, data };
  if (!fire(element, InputEvent, 'beforeinput', init).allowed || context[EDIT_CONTEXT].element !== element) return;
  const [start, end] = editContextSelection(context);
  editContextReplace(context, start, end, text);
};

// Enter: a beforeinput the page handles, as Chromium leaves line breaks to it.
const editContextBreak = (context, lineBreak) => {
  const element = context[EDIT_CONTEXT].element;
  fire(element, InputEvent, 'beforeinput', {
    bubbles: true, composed: true, cancelable: true, inputType: lineBreak ? 'insertLineBreak' : 'insertParagraph', data: null,
  });
};

// Backspace and Delete delete the selection, else a character or a word
// before or after the caret.
const editContextDelete = (context, forward, word) => {
  const element = context[EDIT_CONTEXT].element;
  const inputType = `delete${word ? 'Word' : 'Content'}${forward ? 'Forward' : 'Backward'}`;
  if (!fire(element, InputEvent, 'beforeinput', { bubbles: true, composed: true, cancelable: true, inputType, data: null }).allowed) return;
  const { text } = context[EDIT_CONTEXT];
  let [start, end] = editContextSelection(context);
  if (start === end) {
    if (word) {
      const pattern = /[\p{L}\p{N}_]/u;
      if (forward) {
        while (end < text.length && !pattern.test(text[end])) end++;
        while (end < text.length && pattern.test(text[end])) end++;
      } else {
        while (start > 0 && !pattern.test(text[start - 1])) start--;
        while (start > 0 && pattern.test(text[start - 1])) start--;
      }
    } else if (forward) {
      end = Math.min(text.length, end + (text.codePointAt(end) > 0xffff ? 2 : 1));
    } else if (start > 0) {
      const low = text.charCodeAt(start - 1);
      start -= start > 1 && low >= 0xdc00 && low <= 0xdfff && (text.charCodeAt(start - 2) & 0xfc00) === 0xd800 ? 2 : 1;
    }
  }
  if (start !== end) editContextReplace(context, start, end, '', start);
};

// The context an IME composes in: the range it replaces, which updates
// replace again.
let editComposition = null;

const editContextComposition = (kind, data, cursor) => {
  if (kind === 'start') {
    if (editComposition) editContextComposition('end', editComposition.data, editComposition.data.length);
    const context = focusedEditContext();
    if (!context) return null;
    const [start, end] = editContextSelection(context);
    editComposition = { context, start, end, data: '' };
    showInputBounds(context);
    fire(context, CompositionEvent, 'compositionstart', { data: context.text.slice(start, end) });
    return false;
  }
  const composition = editComposition;
  if (!composition) return null;
  const { context } = composition;
  if (composition.data !== data || kind === 'update') {
    const { start, end } = composition;
    const caret = start + Math.min(Math.max(0, cursor), data.length);
    editContextReplace(context, start, end, data, caret);
    composition.end = start + data.length;
    composition.data = data;
    if (editComposition !== composition) return false;
  }
  const formats = kind === 'update' && data
    ? [new TextFormat({ rangeStart: composition.start, rangeEnd: composition.end, underlineStyle: 'solid', underlineThickness: 'thin' })]
    : [];
  fire(context, TextFormatUpdateEvent, 'textformatupdate', { textFormats: formats });
  if (kind === 'update') {
    fire(context, CharacterBoundsUpdateEvent, 'characterboundsupdate', { rangeStart: composition.start, rangeEnd: composition.end });
    return false;
  }
  editComposition = null;
  fire(context, CompositionEvent, 'compositionend', { data });
  return false;
};

for (const [name, value] of Object.entries({
  EditContext,
  TextFormat,
  TextUpdateEvent,
  TextFormatUpdateEvent,
  CharacterBoundsUpdateEvent,
})) {
  hidden(global, name, value);
}
