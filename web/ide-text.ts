// Textarea offsets count UTF-16 units and always use LF, even for a CRLF file.
export function textPosition(value: string, offset: number) {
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
  // Never split a surrogate pair at either boundary of an edit.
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
