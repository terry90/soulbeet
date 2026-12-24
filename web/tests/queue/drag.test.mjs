import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const source = readFileSync(new URL('../../../ui/src/components/studio/queue_move.rs', import.meta.url), 'utf8');
const script = source.match(/const DRAG_SCRIPT: &str = r#"([\s\S]*?)"#;/)[1];
const run = new Function(
  'document', 'window', 'dioxus', 'matchMedia', 'requestAnimationFrame', 'cancelAnimationFrame', 'MutationObserver', 'setTimeout',
  `return (async () => {${script}})()`,
);

const GAP = 4;

/** A section of the queue whose rows stand below each other, slots counted from `first`. */
function queue(heights, first = 3) {
  const on = {};
  const sent = [];
  const pressed = [];
  const observers = [];
  /** Handlers on the window, which must go when the list goes. */
  const window = {
    handlers: [],
    addEventListener(type, run, options) {
      const handler = { type, run };
      this.handlers.push(handler);
      options?.signal?.addEventListener('abort', () => this.removeEventListener(type, run));
    },
    removeEventListener(type, run) {
      this.handlers = this.handlers.filter((other) => other.type !== type || other.run !== run);
    },
  };
  let top = 100;
  const rows = heights.map((height, i) => {
    const box = { top, height };
    top += height + GAP;
    const row = {
      dataset: { slot: `${first + i}`, min: `${first}`, max: `${first + heights.length - 1}`, song: `s${first + i}` },
      style: {},
      getBoundingClientRect: () => box,
      setAttribute() {},
      removeAttribute() {},
    };
    row.handle = { closest: (what) => (what === '[data-min]' ? row : row.handle), setPointerCapture() {} };
    return row;
  });
  const list = {
    scrollTop: 0,
    isConnected: true,
    querySelectorAll: () => rows,
    getBoundingClientRect: () => ({ top: 0, bottom: 1000 }),
    addEventListener: (type, run) => { on[type] = run; },
    setAttribute() {},
    removeAttribute() {},
  };
  run(
    { getElementById: () => list, body: {} },
    window,
    { send: (message) => sent.push(message) },
    () => ({ matches: true }),
    () => 0,
    () => {},
    class {
      constructor(changed) { this.changed = changed; observers.push(this); }
      observe(target) { this.target = target; }
      disconnect() { this.target = null; }
    },
    () => 0,
  );
  const pointer = (type, clientY, row) => on[type]({ type, clientY, pointerId: 1, button: 0, target: row?.handle });
  const drag = (index, by, end = 'pointerup') => {
    pointer('pointerdown', 200, rows[index]);
    pointer('pointermove', 200 + by);
    pointer(end, 200 + by);
    return sent.at(-1);
  };
  const press = (key) => {
    const event = { key, preventDefault() {}, stopImmediatePropagation: () => pressed.push(key) };
    for (const handler of window.handlers.filter((other) => other.type === 'keydown')) handler.run(event);
  };
  const change = () => observers.filter((other) => other.target).forEach((other) => other.changed());
  /** Whether the click that follows a drag is kept from the handle under it. */
  const swallows = () => window.handlers.some((other) => other.type === 'click');
  return { drag, sent, rows, list, window, observers, pointer, press, pressed, change, swallows };
}

test('a song can be dropped at the very end and the very start of its section', () => {
  assert.deepEqual(queue([52, 52]).drag(0, 80), { at: 3, id: 's3', to: 4 });
  assert.deepEqual(queue([52, 52]).drag(1, -80), { at: 4, id: 's4', to: 3 });
  assert.deepEqual(queue([52, 70, 52]).drag(0, 500), { at: 3, id: 's3', to: 5 });
  assert.deepEqual(queue([70, 52, 52]).drag(2, -500), { at: 5, id: 's5', to: 3 });
});

test('a tall row and a low one change places in both directions', () => {
  assert.deepEqual(queue([70, 52]).drag(0, 70), { at: 3, id: 's3', to: 4 });
  assert.deepEqual(queue([70, 52]).drag(1, -70), { at: 4, id: 's4', to: 3 });
});

test('a drag that ends where it began or is cancelled changes nothing', () => {
  assert.equal(queue([52, 52, 52]).drag(1, 20), undefined);
  assert.equal(queue([52, 52, 52]).drag(1, 80, 'pointercancel'), undefined);
});

test('a press that does not move stays a press', () => {
  const { drag, sent, swallows } = queue([52, 52]);
  drag(0, 3);
  assert.deepEqual(sent, []);
  assert.ok(!swallows(), 'its click opens the dialog');
});

for (const [name, stop] of [
  ['Escape', (songs) => songs.press('Escape')],
  ['a queue that changes', (songs) => songs.change()],
]) {
  test(`${name} ends a drag, and letting go on the handle does not open the dialog`, () => {
    const songs = queue([52, 52, 52]);
    songs.pointer('pointerdown', 200, songs.rows[0]);
    songs.pointer('pointermove', 280);
    assert.notEqual(songs.rows[0].style.transform, '');
    stop(songs);
    assert.deepEqual(songs.rows.map((row) => row.style.transform), ['', '', '']);
    songs.pointer('pointermove', 200);
    songs.pointer('pointerup', 200);
    assert.deepEqual(songs.sent, []);
    assert.ok(songs.swallows());
    assert.deepEqual(songs.drag(0, 80), { at: 3, id: 's3', to: 4 }, 'the next drag works');
  });
}

test('Escape without a drag belongs to the drawer', () => {
  const songs = queue([52, 52]);
  songs.press('Escape');
  assert.deepEqual(songs.pressed, []);
  songs.pointer('pointerdown', 200, songs.rows[0]);
  songs.press('Escape');
  assert.deepEqual(songs.pressed, []);
  songs.pointer('pointermove', 280);
  songs.press('Escape');
  assert.deepEqual(songs.pressed, ['Escape']);
});

test('a closed queue leaves nothing behind', () => {
  const songs = queue([52, 52]);
  songs.change();
  assert.equal(songs.window.handlers.length, 1);
  songs.list.isConnected = false;
  songs.change();
  assert.deepEqual(songs.window.handlers, []);
  assert.deepEqual(songs.observers.filter((other) => other.target), []);
});
