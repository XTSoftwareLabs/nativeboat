'use strict';

// Node's `spawn`, `exec` and `execFile` over the runtime's process binding:
// a ChildProcess whose pipes are the library's streams, so they pipe,
// pause, decode and close as Node's do. The binding starts the process
// with three pipes and reports its output, end and exit as events; the
// child closes after it exits and its output streams close.

const EventEmitter = require('events');
const { Readable, Writable } = require('stream');
const { Buffer } = require('buffer');

const binding = internalBinding('child_process');
const customPromisify = Symbol.for('nodejs.util.promisify.custom');

function nodeError(Base, code, message) {
  const error = new Base(message);
  error.code = code;
  return error;
}

const describe = (value) => (value === null ? 'null' : typeof value === 'object' ? 'an instance of ' + (value.constructor?.name ?? 'Object') : `type ${typeof value} (${String(value)})`);
const invalidType = (name, expected, value) =>
  nodeError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "${name}" argument must be ${expected}. Received ${describe(value)}`);

// Windows signals libuv emulates; any other name is unknown.
const SIGNALS = { SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGKILL: 9, SIGTERM: 15 };
function signalName(signal) {
  if (signal === undefined || signal === null) return 'SIGTERM';
  if (typeof signal === 'number') {
    const name = Object.keys(SIGNALS).find((key) => SIGNALS[key] === signal);
    if (name || signal === 0) return name ?? 0;
  } else if (Object.hasOwn(SIGNALS, signal)) {
    return signal;
  }
  throw nodeError(TypeError, 'ERR_UNKNOWN_SIGNAL', `Unknown signal: ${signal}`);
}

// libuv's names and numbers of the errors starting a process gives.
const SPAWN_ERRORS = { 2: ['ENOENT', -4058], 3: ['ENOENT', -4058], 267: ['ENOENT', -4058], 5: ['EACCES', -4092] };
function spawnError(raw, child) {
  const windows = /Windows error (\d+)/.exec(String(raw?.message ?? ''));
  const [code, errno] = SPAWN_ERRORS[windows?.[1]] ?? ['UNKNOWN', -4094];
  const syscall = `spawn ${child.spawnfile}`;
  const error = new Error(`${syscall} ${code}`);
  Object.assign(error, { errno, code, syscall, path: child.spawnfile, spawnargs: child.spawnargs.slice(1) });
  return error;
}

function abortError(signal) {
  const error = new Error('The operation was aborted', signal?.reason === undefined ? undefined : { cause: signal.reason });
  error.name = 'AbortError';
  error.code = 'ABORT_ERR';
  return error;
}

// `spawn(file[, args][, options])`.
function normalizeSpawnArguments(file, args, options) {
  if (typeof file !== 'string') throw invalidType('file', 'of type string', file);
  if (file.length === 0) throw nodeError(TypeError, 'ERR_INVALID_ARG_VALUE', "The argument 'file' cannot be empty. Received ''");
  if (Array.isArray(args)) {
    args = args.slice();
  } else if (args === undefined || args === null) {
    args = [];
  } else if (typeof args !== 'object') {
    throw invalidType('args', 'an instance of Array', args);
  } else {
    options = args;
    args = [];
  }
  if (options === undefined || options === null) options = {};
  else if (typeof options !== 'object') throw invalidType('options', 'of type object', options);
  return { file, args, options: { ...options } };
}

// What each of the three standard streams of the child is: a pipe the
// ChildProcess exposes, discarded, the parent's own, or a stream given.
function stdioKinds(stdio) {
  if (stdio === undefined || stdio === null) stdio = 'pipe';
  if (typeof stdio === 'string') stdio = [stdio, stdio, stdio];
  else if (!Array.isArray(stdio)) throw nodeError(TypeError, 'ERR_INVALID_ARG_VALUE', `The argument 'stdio' is invalid. Received ${String(stdio)}`);
  return [0, 1, 2].map((index) => {
    const kind = stdio[index];
    if (kind === undefined || kind === null || kind === 'pipe' || kind === 'overlapped') return { kind: 'pipe' };
    if (kind === 'ignore' || kind === 'ipc') return { kind: 'ignore' };
    if (kind === 'inherit' || typeof kind === 'number') return { kind: 'inherit' };
    if (typeof kind === 'object' && (typeof kind.write === 'function' || typeof kind.on === 'function')) return { kind: 'stream', stream: kind };
    throw nodeError(TypeError, 'ERR_INVALID_ARG_VALUE', `The argument 'stdio' is invalid. Received ${String(kind)}`);
  });
}

function maybeClose(child) {
  child._closesGot++;
  if (child._closesGot === child._closesNeeded) child.emit('close', child.exitCode, child.signalCode);
}

// Output nobody reads still flows, so the streams end and the child closes.
function flushStdio(child) {
  for (const stream of child.stdio) {
    if (stream && stream.readable && !stream.readableFlowing && stream.listenerCount('data') === 0 && stream.listenerCount('readable') === 0) {
      stream.resume();
    }
  }
}

class ChildProcess extends EventEmitter {
  constructor() {
    super();
    this._closesNeeded = 1;
    this._closesGot = 0;
    this._handle = null;
    this._killSignal = null;
    this.connected = false;
    this.signalCode = null;
    this.exitCode = null;
    this.killed = false;
    this.spawnfile = null;
    this.spawnargs = [];
    this.stdin = null;
    this.stdout = null;
    this.stderr = null;
    this.stdio = [null, null, null];
  }

  spawn(options) {
    const { file, args = [], stdio, signal, timeout, killSignal, ...rest } = options;
    this.spawnfile = file;
    this.spawnargs = [file, ...args];
    const kinds = stdioKinds(stdio);
    // The binding reads the options it knows; unset ones are left out.
    const known = Object.fromEntries(Object.entries(rest).filter(([, value]) => value !== undefined));
    const raw = binding.spawn(file, args, known);
    this._handle = raw;
    if (raw.pid !== undefined) this.pid = raw.pid;
    this._wireInput(raw, kinds[0]);
    this._wireOutput(raw, 'stdout', 1, kinds[1]);
    this._wireOutput(raw, 'stderr', 2, kinds[2]);
    let failed = false;
    raw.on('spawn', () => this.emit('spawn'));
    raw.on('error', (error) => {
      failed = true;
      const failure = spawnError(error, this);
      this._exited(failure.errno, null, failure);
    });
    raw.on('exit', (code) => {
      if (!failed) this._exited(code, this._killSignal, null);
    });
    if (signal) this._watchAbort(signal, killSignal);
    if (timeout > 0) {
      const timer = setTimeout(() => this.kill(killSignal), timeout);
      this.once('exit', () => clearTimeout(timer));
    }
  }

  _wireInput(raw, { kind, stream }) {
    if (kind === 'pipe') {
      this.stdin = new Writable({
        write(chunk, encoding, callback) {
          raw.stdin.write(chunk);
          callback();
        },
        final(callback) {
          raw.stdin.end();
          callback();
        },
        destroy(error, callback) {
          raw.stdin.end();
          callback(error);
        },
      });
      this.stdio[0] = this.stdin;
    } else if (kind === 'stream') {
      stream.on('data', (chunk) => raw.stdin.write(chunk));
      stream.on('end', () => raw.stdin.end());
    } else {
      raw.stdin.end();
    }
  }

  _wireOutput(raw, name, index, { kind, stream }) {
    const source = raw[name];
    if (kind === 'pipe') {
      const readable = new Readable({ read() {} });
      source.on('data', (chunk) => readable.push(chunk));
      source.on('end', () => readable.push(null));
      readable.on('close', () => maybeClose(this));
      this._closesNeeded++;
      this[name] = readable;
      this.stdio[index] = readable;
    } else if (kind === 'inherit') {
      source.on('data', (chunk) => process[name].write(chunk));
    } else if (kind === 'stream') {
      source.on('data', (chunk) => stream.write(chunk));
    }
  }

  _exited(code, signal, error) {
    if (signal) this.signalCode = signal;
    else this.exitCode = code;
    if (this.stdin) this.stdin.destroy();
    this._handle = null;
    if (error) {
      for (const stream of [this.stdout, this.stderr]) stream?.destroy();
      this.emit('error', error);
    } else {
      this.emit('exit', this.exitCode, this.signalCode);
    }
    process.nextTick(flushStdio, this);
    maybeClose(this);
  }

  _watchAbort(signal, killSignal) {
    const abort = () => {
      if (this._handle && this.kill(killSignal)) this.emit('error', abortError(signal));
    };
    if (signal.aborted) process.nextTick(abort);
    else {
      signal.addEventListener('abort', abort, { once: true });
      this.once('exit', () => signal.removeEventListener('abort', abort));
    }
  }

  kill(signal) {
    const name = signalName(signal);
    if (!this._handle) return false;
    const delivered = this._handle.kill(name === 0 ? 0 : SIGNALS[name]);
    if (delivered && name !== 0) {
      this.killed = true;
      this._killSignal = name;
    }
    return delivered;
  }

  ref() {
    this._handle?.ref();
  }

  unref() {
    this._handle?.unref();
  }

  [Symbol.dispose]() {
    if (!this.killed) this.kill();
  }
}

function spawn(file, args, options) {
  const normalized = normalizeSpawnArguments(file, args, options);
  const child = new ChildProcess();
  child.spawn({ ...normalized.options, file: normalized.file, args: normalized.args });
  return child;
}

// `execFile(file[, args][, options][, callback])`: the output, collected
// up to maxBuffer, given to the callback when the child closes.
function execFile(file, args, options, callback) {
  if (typeof args === 'function') {
    callback = args;
    args = [];
    options = {};
  } else if (args !== null && typeof args === 'object' && !Array.isArray(args)) {
    callback = options;
    options = args;
    args = [];
  } else if (typeof options === 'function') {
    callback = options;
    options = {};
  }
  if (callback !== undefined && callback !== null && typeof callback !== 'function') throw invalidType('callback', 'of type function', callback);
  args = args ?? [];
  options = { encoding: 'utf8', timeout: 0, maxBuffer: 1024 * 1024, killSignal: 'SIGTERM', shell: false, ...options };
  const child = spawn(file, args, {
    cwd: options.cwd,
    env: options.env,
    gid: options.gid,
    shell: options.shell,
    signal: options.signal,
    uid: options.uid,
    windowsHide: !!options.windowsHide,
    windowsVerbatimArguments: !!options.windowsVerbatimArguments,
  });
  const encoding = options.encoding && options.encoding !== 'buffer' && Buffer.isEncoding(options.encoding) ? options.encoding : null;
  const output = { stdout: [], stderr: [] };
  const lengths = { stdout: 0, stderr: 0 };
  let error = null;
  let killed = false;
  let exited = false;
  let timer = null;

  const kill = () => {
    child.stdout?.destroy();
    child.stderr?.destroy();
    killed = true;
    try {
      child.kill(options.killSignal);
    } catch (thrown) {
      error = thrown;
      exithandler();
    }
  };
  function exithandler(code, signal) {
    if (exited) return;
    exited = true;
    if (timer) clearTimeout(timer);
    if (!callback) return;
    const joined = (name) => (encoding ? output[name].join('') : Buffer.concat(output[name]));
    const stdout = joined('stdout');
    const stderr = joined('stderr');
    if (!error && code === 0 && signal === null) {
      callback(null, stdout, stderr);
      return;
    }
    const cmd = args.length ? `${file} ${args.join(' ')}` : file;
    if (!error) {
      error = new Error(`Command failed: ${cmd}\n${stderr}`);
      error.code = code;
      error.killed = child.killed || killed;
      error.signal = signal;
    }
    error.cmd = cmd;
    callback(error, stdout, stderr);
  }
  if (options.timeout > 0) timer = setTimeout(kill, options.timeout);
  for (const name of ['stdout', 'stderr']) {
    const stream = child[name];
    if (!stream) continue;
    if (encoding) stream.setEncoding(encoding);
    stream.on('data', (chunk) => {
      const length = encoding ? Buffer.byteLength(chunk, encoding) : chunk.length;
      lengths[name] += length;
      if (lengths[name] > options.maxBuffer) {
        const kept = encoding ? chunk.slice(0, Math.max(0, chunk.length - (lengths[name] - options.maxBuffer))) : chunk.subarray(0, length - (lengths[name] - options.maxBuffer));
        output[name].push(kept);
        error = nodeError(RangeError, 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER', `${name} maxBuffer length exceeded`);
        kill();
      } else {
        output[name].push(chunk);
      }
    });
  }
  child.addListener('close', exithandler);
  child.addListener('error', (thrown) => {
    error = thrown;
    child.stdout?.destroy();
    child.stderr?.destroy();
    exithandler();
  });
  return child;
}

// `exec(command[, options][, callback])`: execFile of the command line in
// a shell.
function exec(command, options, callback) {
  if (typeof options === 'function') {
    callback = options;
    options = undefined;
  }
  if (typeof command !== 'string') throw invalidType('command', 'of type string', command);
  options = { ...options };
  options.shell = typeof options.shell === 'string' ? options.shell : true;
  return execFile(command, [], options, callback);
}

// `util.promisify` of exec and execFile: `{ stdout, stderr }`, or the
// error with them, and the child on the promise.
const promisified = (original) => (...args) => {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  promise.child = original(...args, (error, stdout, stderr) => {
    if (error !== null) {
      error.stdout = stdout;
      error.stderr = stderr;
      reject(error);
    } else {
      resolve({ stdout, stderr });
    }
  });
  return promise;
};
Object.defineProperty(exec, customPromisify, { enumerable: false, value: promisified(exec) });
Object.defineProperty(execFile, customPromisify, { enumerable: false, value: promisified(execFile) });

module.exports = { ChildProcess, spawn, exec, execFile };
