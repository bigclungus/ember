type Store = Pick<Storage, 'getItem' | 'setItem'>;

export function readSetting(storage: Store, key: string) {
  const current = storage.getItem('ember.' + key);
  if (current !== null) return current;
  // Migrate lazily and never replace a newer (even deliberately empty) draft.
  const old = storage.getItem('toy-cpu.' + key);
  if (old !== null) {
    try { writeSetting(storage, key, old); } catch { /* Still readable when storage is full. */ }
  }
  return old;
}

export function writeSetting(storage: Store, key: string, value: string) {
  storage.setItem('ember.' + key, value);
}

// Four explicit local slots plus an automatically saved working draft.
const PREFIX = 'program.';
export function programStorage(storage: Store) {
  const key = (slot: number) => {
    if (!Number.isInteger(slot) || slot < 1 || slot > 4) throw new RangeError('slot must be 1 to 4');
    return PREFIX + slot;
  };
  return {
    draft: () => readSetting(storage, PREFIX + 'draft'),
    saveDraft: (text: string) => writeSetting(storage, PREFIX + 'draft', text),
    read: (slot: number) => readSetting(storage, key(slot)),
    save: (slot: number, text: string) => writeSetting(storage, key(slot), text),
  };
}
