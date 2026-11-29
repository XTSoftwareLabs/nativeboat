'use strict';

// Node's `worker_threads.Worker`. The worker's module runs in a child
// process of the program's own executable, as the build compiled it for
// forking (a `forks` entry or a module forked by its literal path), with
// `worker_threads` giving it `parentPort`, `workerData` and `threadId`.
// Messages are structured clones, as the utility process link carries
// them; the worker's output goes to the program's own unless the options
// ask for streams.

const EventEmitter = require('events');
const { URL, fileURLToPath } = require('internal/url');
const { UtilityProcess, encode } = require('internal/electron/utility_process');

const forkBinding = internalBinding('fork');

const WORKER_DATA_VARIABLE = 'NATIVEBOAT_WORKER_DATA';
const WORKER_ID_VARIABLE = 'NATIVEBOAT_WORKER_ID';
const KIND_VARIABLE = 'NATIVEBOAT_FORK_KIND';

let nextThreadId = 1;

function nodeError(Base, code, message) {
  const error = new Base(message);
  error.code = code;
  return error;
}

class Worker extends EventEmitter {
  constructor(filename, options = {}) {
    super();
    if (options.eval) {
      throw nodeError(Error, 'ERR_WORKER_UNSUPPORTED_OPERATION', 'A worker cannot evaluate code it is given: only modules the application compiled run in workers');
    }
    const path = filename instanceof URL ? fileURLToPath(filename) : String(filename);
    this.threadId = nextThreadId++;
    this.resourceLimits = {};
    this._exitCode = undefined;
    const entry = forkBinding.entryFor(path);
    if (entry < 0) {
      // As Node reports a worker module it cannot load: an error, then exit.
      const error = nodeError(Error, 'MODULE_NOT_FOUND', `Cannot find module '${path}': the application did not compile it for workers`);
      process.nextTick(() => {
        this.emit('error', error);
        this._exited(1);
      });
      this.stdout = null;
      this.stderr = null;
      return;
    }
    const env = { ...(options.env && typeof options.env === 'object' ? options.env : process.env) };
    env[KIND_VARIABLE] = 'worker';
    env[WORKER_DATA_VARIABLE] = JSON.stringify(encode(options.workerData));
    env[WORKER_ID_VARIABLE] = String(this.threadId);
    const child = new UtilityProcess(entry, path, (options.argv || []).map(String), { env, stdio: 'pipe' });
    this._process = child;
    this.stdout = options.stdout ? child.stdout : null;
    this.stderr = options.stderr ? child.stderr : null;
    if (!options.stdout) child.stdout?.on('data', (chunk) => process.stdout.write(chunk));
    if (!options.stderr) child.stderr?.on('data', (chunk) => process.stderr.write(chunk));
    child.on('spawn', () => this.emit('online'));
    child.on('message', (data) => this.emit('message', data));
    child.on('error', (_type, _location, report) => this.emit('error', new Error(report || 'The worker failed')));
    child.on('exit', (code) => this._exited(code));
    // Worker threads end with their process: so do these children.
    const end = () => child.kill();
    process.on('exit', end);
    this.once('exit', () => process.removeListener('exit', end));
  }

  _exited(code) {
    if (this._exitCode !== undefined) return;
    this._exitCode = code;
    this.emit('exit', code);
  }

  postMessage(value, transfer) {
    if (this._exitCode !== undefined || !this._process) return;
    this._process.postMessage(value, transfer);
  }

  terminate() {
    return new Promise((resolve) => {
      if (this._exitCode !== undefined) {
        resolve(this._exitCode);
        return;
      }
      this.once('exit', resolve);
      this._process?.kill();
    });
  }

  ref() {}

  unref() {}
}

module.exports = { Worker };
