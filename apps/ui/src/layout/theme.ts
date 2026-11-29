/**
 * Light, dark, or whatever the operating system says. The "Donat" design
 * system ships both palettes as `:root` and `.dark`; this only decides which
 * class `<html>` carries, and remembers the choice in this browser.
 */
export type ThemeChoice = 'light' | 'dark' | 'system';

const KEY = 'donat-theme';

export function readTheme(): ThemeChoice {
  try {
    const stored = localStorage.getItem(KEY);
    return stored === 'light' || stored === 'dark' ? stored : 'system';
  } catch {
    return 'system';
  }
}

export function applyTheme(choice: ThemeChoice = readTheme()): void {
  const dark =
    choice === 'dark' ||
    (choice === 'system' && typeof matchMedia === 'function' && matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.classList.toggle('dark', dark);
}

export function saveTheme(choice: ThemeChoice): void {
  try {
    if (choice === 'system') localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, choice);
  } catch {
    // A browser that refuses storage still gets the theme for this visit.
  }
  applyTheme(choice);
}

/**
 * While the choice is "system", follow the operating system when it switches
 * (a scheduled dark mode at sunset). Returns the unsubscribe.
 */
export function followSystemTheme(): () => void {
  if (typeof matchMedia !== 'function') return () => undefined;
  const query = matchMedia('(prefers-color-scheme: dark)');
  const onChange = (): void => {
    if (readTheme() === 'system') applyTheme('system');
  };
  query.addEventListener('change', onChange);
  return () => query.removeEventListener('change', onChange);
}
