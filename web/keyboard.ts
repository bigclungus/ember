const codes = new Map<string, number>();
function range(start: number, keys: string) {
  keys.split(' ').forEach((name, i) => codes.set(name, start + i));
}
range(4, Array.from('ABCDEFGHIJKLMNOPQRSTUVWXYZ', (c) => 'Key' + c).join(' '));
range(30, Array.from('1234567890', (c) => 'Digit' + c).join(' '));
range(
  40,
  'Enter Escape Backspace Tab Space Minus Equal BracketLeft BracketRight Backslash IntlHash Semicolon Quote Backquote Comma Period Slash CapsLock',
);
range(
  58,
  'F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 PrintScreen ScrollLock Pause Insert Home PageUp Delete End PageDown ArrowRight ArrowLeft ArrowDown ArrowUp NumLock NumpadDivide NumpadMultiply NumpadSubtract NumpadAdd NumpadEnter Numpad1 Numpad2 Numpad3 Numpad4 Numpad5 Numpad6 Numpad7 Numpad8 Numpad9 Numpad0 NumpadDecimal IntlBackslash ContextMenu',
);
range(224, 'ControlLeft ShiftLeft AltLeft MetaLeft ControlRight ShiftRight AltRight MetaRight');
function element<K extends keyof HTMLElementTagNameMap>(tag: K, text = '', cls = '') {
  const e = document.createElement(tag);
  e.className = cls;
  e.textContent = text;
  return e;
}
export function keyboard(row: HTMLElement, send: (v: number) => void) {
  const pad = element('div', '', 'crt-input crt-screen'),
    input = element('textarea'),
    hint = element('span', 'Tap to use keyboard');
  input.setAttribute('aria-label', 'Board keyboard. Escape releases focus.');
  input.autocapitalize = 'off';
  input.autocomplete = 'off';
  input.spellcheck = false;
  input.setAttribute('autocorrect', 'off');
  const down = new Set<number>();
  input.onfocus = () => {
    hint.textContent = 'Listening · Esc to release';
  };
  input.onblur = () => {
    hint.textContent = 'Tap to use keyboard';
    input.value = '';
    for (const id of down) send(id | 256);
    down.clear();
  };
  function key(e: KeyboardEvent) {
    e.stopPropagation();
    if (e.code === 'Escape' || e.key === 'Escape') {
      e.preventDefault();
      input.blur();
      return;
    }
    if (e.isComposing || e.keyCode === 229) return;
    const id = codes.get(e.code);
    if (!id) return;
    e.preventDefault();
    const release = e.type === 'keyup';
    if (release && !down.delete(id)) return;
    if (!release) down.add(id);
    send(
      id |
        (release ? 256 : 0) |
        (e.shiftKey ? 512 : 0) |
        (e.ctrlKey ? 1024 : 0) |
        (e.altKey ? 2048 : 0) |
        (e.metaKey ? 4096 : 0) |
        (e.repeat ? 8192 : 0),
    );
  }
  input.onkeydown = key;
  input.onkeyup = key;
  const tap = (id: number) => {
    send(id);
    send(id | 256);
  };
  input.addEventListener('beforeinput', (e) => {
    if (!e.cancelable) return;
    if (e.inputType === 'deleteContentBackward') {
      e.preventDefault();
      tap(42);
    }
    if (e.inputType === 'insertLineBreak' || e.inputType === 'insertParagraph') {
      e.preventDefault();
      tap(40);
    }
  });
  input.oninput = () => {
    for (const char of input.value.slice(-128)) {
      const id =
        codes.get('Key' + char.toUpperCase()) ??
        codes.get('Digit' + char) ??
        ({ ' ': 44, '\n': 40, '.': 55, ',': 54 } as Record<string, number>)[char];
      if (id) tap(id | (/[A-Z]/.test(char) ? 512 : 0));
    }
    input.value = '';
  };
  pad.append(input, hint);
  row.append(pad);
}
