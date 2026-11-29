use super::*;

/// Runs an asynchronous script that logs to `log` and sets `done` at its
/// end, then checks it with `assertions`.
fn run(page: &mut Fixture, script: &str, assertions: &str) {
    page.eval(&format!(
        "globalThis.log = []; globalThis.done = false; (() => {{ {script}\n}})(); 'started'"
    ));
    page.settle_until_done();
    page.check(assertions);
}

const SETUP: &str = r#"
const fail = (where) => (event) => { log.push(`${where} failed: ${event.target.error && event.target.error.name}`); done = true; };
const open = indexedDB.open('library', 1);
open.onupgradeneeded = (event) => {
  log.push(`upgrade ${event.oldVersion}->${event.newVersion}`);
  const db = open.result;
  const books = db.createObjectStore('books', { keyPath: 'id', autoIncrement: true });
  books.createIndex('by_author', 'author');
  books.createIndex('by_tag', 'tags', { multiEntry: true });
  books.createIndex('by_isbn', 'isbn', { unique: true });
  db.createObjectStore('notes');
  books.add({ title: 'A', author: 'x', tags: ['old', 'red'], isbn: 1 });
  books.add({ title: 'B', author: 'y', tags: ['new'], isbn: 2 });
  books.add({ title: 'C', author: 'x', tags: ['new', 'red', 'red'], isbn: 3 });
};
open.onerror = fail('open');
"#;

#[test]
fn stores_indexes_and_requests() {
    let mut page = fixture("<p>x</p>");
    run(
        &mut page,
        &format!(
            "{SETUP}{}",
            r#"
open.onsuccess = () => {
  const db = open.result;
  log.push(`open ${db.name} ${db.version} ${[...db.objectStoreNames]}`);
  const tx = db.transaction(['books', 'notes'], 'readwrite');
  const books = tx.objectStore('books');
  books.getAll().onsuccess = (event) => log.push(`all ${event.target.result.map((book) => book.id + book.title)}`);
  books.index('by_author').getAll('x').onsuccess = (event) => log.push(`by x ${event.target.result.map((book) => book.title)}`);
  books.index('by_tag').count('red').onsuccess = (event) => log.push(`red ${event.target.result}`);
  books.index('by_tag').getAllKeys(IDBKeyRange.lowerBound('new')).onsuccess = (event) => log.push(`tags ${event.target.result}`);
  books.count(IDBKeyRange.bound(2, 3)).onsuccess = (event) => log.push(`count ${event.target.result}`);
  books.get(2).onsuccess = (event) => {
    log.push(`get ${event.target.result.title}`);
    // Requests made from the success event join the transaction.
    books.put({ id: 2, title: 'B2', author: 'z', tags: [], isbn: 2 }).onsuccess = (event) => log.push(`put ${event.target.result}`);
  };
  const duplicate = books.add({ id: 1, title: 'dup', isbn: 9 });
  duplicate.onerror = (event) => { log.push(`add ${event.target.error.name}`); event.preventDefault(); };
  const clash = books.add({ title: 'D', isbn: 3 });
  clash.onerror = (event) => { log.push(`unique ${event.target.error.name}`); event.preventDefault(); };
  tx.objectStore('notes').put({ text: 'hi', when: new Date(5) }, ['a', 1]).onsuccess = (event) => log.push(`note key ${JSON.stringify(event.target.result)}`);
  tx.oncomplete = () => {
    log.push('complete');
    const read = db.transaction('books').objectStore('books');
    read.index('by_author').get('z').onsuccess = (event) => log.push(`z ${event.target.result.title}`);
    read.getAllKeys().onsuccess = (event) => log.push(`keys ${event.target.result}`);
    try { read.put({}); } catch (error) { log.push(`read-only ${error.name}`); }
    read.transaction.oncomplete = () => { db.close(); done = true; };
  };
  tx.onerror = () => log.push('tx error event');
};
"#
        ),
        r#"
        eq(log, [
          'upgrade 0->1', 'open library 1 books,notes', 'all 1A,2B,3C', 'by x A,C', 'red 2', 'tags 2,3,1,1,3', 'count 2', 'get B',
          'add ConstraintError', 'tx error event', 'unique ConstraintError', 'tx error event', 'note key ["a",1]', 'put 2', 'complete',
          'read-only ReadOnlyError', 'z B2', 'keys 1,2,3',
        ], 'log');
        "#,
    );
    // The database was saved, and a page that opens it again reads it.
    let saved = page.page.databases.borrow().clone();
    assert!(saved.contains_key("file://\nlibrary"), "{saved:?}");
    let reopened = FakePage::default();
    *reopened.databases.borrow_mut() = saved;
    let mut again = fixture_with("<p>x</p>", reopened);
    run(
        &mut again,
        r#"
const open = indexedDB.open('library');
open.onupgradeneeded = () => log.push('no upgrade expected');
open.onsuccess = () => {
  const db = open.result;
  const tx = db.transaction('notes');
  tx.objectStore('notes').get(['a', 1]).onsuccess = (event) => {
    const note = event.target.result;
    log.push(`${db.version} ${note.text} ${note.when instanceof Date && note.when.getTime()}`);
  };
  db.transaction('books').objectStore('books').index('by_isbn').get(3).onsuccess = (event) => {
    log.push(event.target.result.title);
    indexedDB.databases().then((list) => { log.push(JSON.stringify(list)); done = true; });
  };
};
"#,
        "eq(log, ['1 hi 5', 'C', '[{\"name\":\"library\",\"version\":1}]'], 'reopened');",
    );
}

#[test]
fn cursors_walk_stores_and_indexes() {
    let mut page = fixture("<p>x</p>");
    run(
        &mut page,
        &format!(
            "{SETUP}{}",
            r#"
open.onsuccess = async () => {
  const db = open.result;
  // Walks a cursor in a transaction of its own: what it saw.
  const walk = (make, step = (cursor) => cursor.continue()) => new Promise((resolve) => {
    const seen = [];
    const tx = db.transaction('books', 'readwrite');
    const request = make(tx.objectStore('books'));
    request.onsuccess = () => {
      const cursor = request.result;
      if (!cursor) return;
      seen.push(cursor instanceof IDBCursorWithValue ? `${cursor.key}:${cursor.primaryKey}:${cursor.value.title}` : `${cursor.key}:${cursor.primaryKey}`);
      step(cursor, seen);
    };
    tx.oncomplete = () => resolve(seen.join(' '));
  });
  log.push(await walk((books) => books.openCursor()));
  log.push(await walk((books) => books.openKeyCursor(null, 'prev')));
  log.push(await walk((books) => books.index('by_tag').openKeyCursor()));
  log.push(await walk((books) => books.index('by_tag').openKeyCursor(null, 'prevunique')));
  log.push(await walk((books) => books.index('by_tag').openKeyCursor(), (cursor, seen) => {
    if (seen.length === 1) cursor.continue('red');
    else if (seen.length === 2) cursor.continuePrimaryKey('red', 3);
    else cursor.advance(1);
  }));
  log.push(await walk((books) => books.openCursor(IDBKeyRange.lowerBound(1, true)), (cursor) => cursor.advance(5)));
  log.push(await walk((books) => books.openCursor(), (cursor) => {
    if (cursor.key === 1) {
      const value = cursor.value;
      value.title = 'A2';
      cursor.update(value);
      try { cursor.update({ id: 7 }); } catch (error) { log.push(`moved ${error.name}`); }
    }
    if (cursor.key === 3) cursor.delete();
    cursor.continue();
  }));
  log.push(await walk((books) => books.openCursor()));
  done = true;
};
"#
        ),
        r#"
        eq(log, [
          'upgrade 0->1', '1:1:A 2:2:B 3:3:C', '3:3 2:2 1:1', 'new:2 new:3 old:1 red:1 red:3', 'red:1 old:1 new:2', 'new:2 red:1 red:3', '2:2:B',
          'moved DataError', '1:1:A 2:2:B 3:3:C', '1:1:A2 2:2:B',
        ], 'cursors');
        "#,
    );
}

#[test]
fn transactions_abort_and_versions_change() {
    let mut page = fixture("<p>x</p>");
    run(
        &mut page,
        &format!(
            "{SETUP}{}",
            r#"
open.onsuccess = () => {
  const db = open.result;
  const tx = db.transaction('books', 'readwrite');
  tx.objectStore('books').clear();
  tx.objectStore('books').put({ title: 'E', isbn: 5 }).onsuccess = () => tx.abort();
  tx.onabort = () => {
    log.push(`aborted ${tx.error}`);
    db.transaction('books').objectStore('books').count().onsuccess = (event) => {
      log.push(`kept ${event.target.result}`);
      // A listener that throws aborts its transaction.
      const failing = db.transaction('books', 'readwrite');
      failing.objectStore('books').delete(1).onsuccess = () => { throw new Error('boom'); };
      failing.onabort = () => {
        log.push(`threw ${failing.error.name}`);
        db.onversionchange = (event) => { log.push(`versionchange ${event.oldVersion}->${event.newVersion}`); db.close(); };
        const upgrade = indexedDB.open('library', 2);
        upgrade.onblocked = () => log.push('blocked');
        upgrade.onupgradeneeded = (event) => {
          const next = upgrade.result;
          next.deleteObjectStore('notes');
          upgrade.transaction.objectStore('books').deleteIndex('by_tag');
          log.push(`upgrade ${event.oldVersion}->${event.newVersion} ${[...next.objectStoreNames]} ${[...upgrade.transaction.objectStore('books').indexNames]}`);
        };
        upgrade.onsuccess = () => {
          upgrade.result.close();
          const lower = indexedDB.open('library', 1);
          lower.onerror = (event) => {
            log.push(`lower ${lower.error.name}`);
            event.preventDefault();
            const deleting = indexedDB.deleteDatabase('library');
            deleting.onsuccess = (event) => {
              log.push(`deleted ${event.oldVersion}`);
              indexedDB.databases().then((list) => { log.push(`left ${list.length}`); done = true; });
            };
          };
        };
      };
    };
  };
};
"#
        ),
        r#"
        eq(log, [
          'upgrade 0->1', 'aborted null', 'kept 3', 'threw AbortError', 'versionchange 1->2', 'upgrade 1->2 books by_author,by_isbn',
          'lower VersionError', 'deleted 2', 'left 0',
        ], 'transactions');
        "#,
    );
    assert_eq!(
        page.page
            .databases
            .borrow()
            .get("file://\nlibrary")
            .map(String::as_str),
        Some("")
    );
}

#[test]
fn keys_ranges_and_errors() {
    let mut page = fixture("<p>x</p>");
    page.check(
        r#"
        eq(indexedDB.cmp(1, 2), -1, 'numbers'); eq(indexedDB.cmp('a', 1), 1, 'string after number');
        eq(indexedDB.cmp(new Date(0), 9), 1, 'date after number'); eq(indexedDB.cmp([1], 'z'), 1, 'array last');
        eq(indexedDB.cmp(new Uint8Array([1, 2]), new Uint8Array([1])), 1, 'binary'); eq(indexedDB.cmp([1, 'a'], [1, 'a']), 0, 'equal arrays');
        throws(() => indexedDB.cmp({}, 1), 'DataError', 'object key'); throws(() => indexedDB.cmp(NaN, 1), 'DataError', 'NaN key');
        const range = IDBKeyRange.bound(1, 5, true, false);
        eq([range.lower, range.upper, range.lowerOpen, range.upperOpen], [1, 5, true, false], 'bound');
        assert(!range.includes(1) && range.includes(5) && range.includes(3), 'includes');
        assert(IDBKeyRange.only('a').includes('a') && IDBKeyRange.upperBound(2).lowerOpen, 'only and upper');
        throws(() => IDBKeyRange.bound(5, 1), 'DataError', 'inverted'); throws(() => new IDBKeyRange(), 'TypeError', 'illegal');
        throws(() => indexedDB.open(), 'TypeError', 'no name'); throws(() => indexedDB.open('x', 0), 'TypeError', 'zero version');
        assert(indexedDB instanceof IDBFactory && indexedDB.open('x') instanceof IDBOpenDBRequest, 'factory');
        eq(new IDBVersionChangeEvent('versionchange', { oldVersion: 1, newVersion: 2 }).newVersion, 2, 'event');
        "#,
    );
}
