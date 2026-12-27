import type * as Monaco from 'monaco-editor';

// Textarea offsets count UTF-16 units and always use LF, even for a CRLF file.
export function textPosition(value: string, offset: number): Monaco.IPosition {
  let lineNumber = 1,
    start = 0;
  for (let i = 0; i < offset; i++) {
    if (value[i] === '\n') {
      lineNumber++;
      start = i + 1;
    }
  }
  return { lineNumber, column: offset - start + 1 };
}

export function textOffsets(before: string, after: string) {
  let start = 0,
    end = before.length,
    next = after.length;
  while (start < end && start < next && before[start] === after[start]) start++;
  while (end > start && next > start && before[end - 1] === after[next - 1]) {
    end--;
    next--;
  }
  // Never split a surrogate pair at either boundary of a Monaco edit.
  if (start > 0 && /[\uDC00-\uDFFF]/.test(before.charAt(start))) start--;
  if (/[\uDC00-\uDFFF]/.test(before.charAt(end))) {
    end++;
    next++;
  }
  return { start, end, next };
}

// Apply just the changed range so unrelated markers and breakpoints stay put.
export function textChange(before: string, after: string) {
  const {start, end, next} = textOffsets(before, after);
  return {
    start: textPosition(before, start),
    end: textPosition(before, end),
    text: after.slice(start, next),
  };
}

export function nativeEditor(m: typeof Monaco, editor: Monaco.editor.IStandaloneCodeEditor) {
  const field = document.getElementById('native-text') as HTMLTextAreaElement;
  const toggle = document.getElementById('edit-text')!;
  const select = document.getElementById('select-text')!;
  const lf = m.editor.EndOfLinePreference.LF;
  let writing = false;

  function selection() {
    const { value, selectionStart, selectionEnd, selectionDirection } = field;
    const a = textPosition(value, selectionStart);
    const b = selectionEnd === selectionStart ? a : textPosition(value, selectionEnd);
    return selectionDirection === 'backward'
      ? m.Selection.fromPositions(b, a)
      : m.Selection.fromPositions(a, b);
  }
  function display(open: boolean) {
    field.hidden = select.hidden = !open;
    toggle.textContent = open ? 'Code' : 'Text';
    toggle.setAttribute('aria-pressed', String(open));
    toggle.setAttribute(
      'aria-label',
      open ? 'Return to code editor' : 'Use native text selection, copy and paste',
    );
  }
  function close() {
    if (field.hidden) return;
    const range = selection();
    display(false);
    editor.pushUndoStop();
    editor.setSelection(range);
    editor.revealPosition(range.getPosition(), m.editor.ScrollType.Immediate);
  }
  toggle.onmousedown = select.onmousedown = (e) => e.preventDefault();
  select.onclick = () => {
    field.focus({ preventScroll: true });
    field.select();
  };
  toggle.onclick = () => {
    if (!field.hidden) {
      close();
      editor.focus();
      return;
    }
    const model = editor.getModel(),
      range = editor.getSelection();
    if (!model || !range || !document.body.classList.contains('editing')) return;
    const offset = (p: Monaco.IPosition) =>
      model.getValueLengthInRange(new m.Range(1, 1, p.lineNumber, p.column), lf);
    const start = offset(range.getStartPosition()),
      end = offset(range.getEndPosition());
    const backward = range.getDirection() === m.SelectionDirection.RTL;
    editor.pushUndoStop();
    field.readOnly = editor.getOption(m.editor.EditorOption.readOnly);
    display(true);
    const value = model.getValue(lf);
    // Measure the wrapped prefix before focusing so a distant caret opens in view.
    field.value = value.slice(0, backward ? start : end);
    const caretBottom = field.scrollHeight;
    field.value = value;
    field.setSelectionRange(start, end, backward ? 'backward' : 'forward');
    field.scrollTop = caretBottom - field.clientHeight;
    field.focus({ preventScroll: true });
  };
  field.oninput = () => {
    const model = editor.getModel();
    if (!model || field.hidden || field.readOnly) return;
    const before = model.getValue(lf);
    if (before === field.value) return;
    const change = textChange(before, field.value);
    writing = true;
    try {
      editor.executeEdits(
        'native-text',
        [
          {
            range: m.Range.fromPositions(change.start, change.end),
            text: change.text,
          },
        ],
        [selection()],
      );
    } finally {
      writing = false;
    }
  };
  // Never apply a stale buffer to a newly selected or externally updated file.
  editor.onDidChangeModel(() => {
    if (!field.hidden) display(false);
  });
  field.onselect = () => {
    if (!writing && !field.hidden && editor.getModel()) editor.setSelection(selection());
  };
  editor.onDidChangeModelContent(() => {
    if (writing || field.hidden) return;
    const model = editor.getModel();
    if (!model) return display(false);
    // Keep the iOS keyboard and native selection open through a remote edit.
    const value = model.getValue(lf);
    if (field.value === value) return;
    const {start,end,next} = textOffsets(field.value,value);
    const move = (n: number) => n < start ? n : n < end ? next : n + next - end;
    const a = move(field.selectionStart), b = move(field.selectionEnd), dir = field.selectionDirection;
    field.setRangeText(value.slice(start,next), start, end, 'preserve');
    field.setSelectionRange(a,b,dir);
  });
  return { close };
}
