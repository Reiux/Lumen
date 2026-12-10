// Compatibility layer replacing @wailsio/runtime with Tauri 2 underneath
import { isSafeHttpUrl } from '../utils/markdown';

interface TauriCoreApi {
  invoke?: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

interface TauriEventApi {
  listen?: (event: string, handler: (event: { payload: unknown }) => void) => Promise<() => void> | (() => void);
  emit?: (event: string, data?: unknown) => Promise<void>;
}

interface TauriGlobal {
  core?: TauriCoreApi;
  event?: TauriEventApi;
  invoke?: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

interface TauriWindow extends Window {
  __TAURI__?: TauriGlobal;
  __TAURI_INTERNALS__?: TauriCoreApi & TauriEventApi;
  __setTab?: (tab: string) => void;
  __setTheme?: (mode: 'system' | 'dark' | 'light') => void;
  __openSignIn?: () => void;
  __startUpload?: (files: string[]) => Promise<unknown>;
  __emitEvent?: (eventName: string, data?: unknown) => Promise<void>;
}

function getTauriWindow(): TauriWindow | undefined {
  return typeof window !== 'undefined' ? (window as TauriWindow) : undefined;
}

export function hasTauri(): boolean {
  const w = getTauriWindow();
  return !!w && (!!w.__TAURI__ || !!w.__TAURI_INTERNALS__);
}

export async function tauriInvoke<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const w = getTauriWindow();
  if (w) {
    const inv = w.__TAURI__?.core?.invoke || w.__TAURI_INTERNALS__?.invoke || w.__TAURI__?.invoke;
    if (inv) {
      return inv<T>(cmd, args);
    }
  }
  return Promise.resolve(null as T);
}

if (typeof window !== 'undefined' && import.meta.env.DEV) {
  const devWin = window as TauriWindow;
  devWin.__setTab = (tab: string) => {
    const byTab = document.querySelector(`button[data-nav-tab="${tab}"]`) as HTMLElement | null;
    if (byTab) {
      byTab.click();
      return;
    }
    const map: Record<string, string> = {
      'upload': 'Backup',
      'folders': 'Folders',
      'albums': 'Albums',
      'activity': 'Activity',
      'accounts': 'Accounts',
      'settings': 'Settings',
      'about': 'About',
      'developer': 'Developer',
    };
    const aria = map[tab] || tab;
    const btn = document.querySelector(`button[aria-label="${aria}"]`) as HTMLElement | null;
    if (btn) btn.click();
  };

  devWin.__setTheme = (mode: 'system' | 'dark' | 'light') => {
    import('../utils/theme').then(({ setColorScheme }) => {
      void setColorScheme(mode);
    });
  };

  devWin.__openSignIn = () => {
    const accBtn = (document.querySelector('button[data-nav-tab="accounts"]') ||
      document.querySelector('button[aria-label="Accounts"]')) as HTMLElement | null;
    if (accBtn) accBtn.click();
    setTimeout(() => {
      const addBtn = Array.from(document.querySelectorAll('button')).find(
        b => b.textContent?.includes('Add account') || b.textContent?.includes('Add your first account')
      ) as HTMLElement | undefined;
      if (addBtn) addBtn.click();
    }, 200);
  };

  devWin.__startUpload = (files: string[]) => {
    return tauriInvoke('start_upload', { files });
  };

  devWin.__emitEvent = (eventName: string, data?: unknown) => {
    return Events.Emit(eventName, data);
  };
}

type EventCallback = (event: { data: unknown }) => void;

const eventListeners: Record<string, Set<EventCallback>> = {};
const nativeListenAttached: Record<string, boolean> = {};

export const Events = {
  On<T = unknown>(eventName: string, callback: (event: { data: T }) => void): () => void {
    const wrapped = callback as unknown as EventCallback;
    if (!eventListeners[eventName]) {
      eventListeners[eventName] = new Set();
    }
    eventListeners[eventName].add(wrapped);

    const w = getTauriWindow();
    if (hasTauri() && w && !nativeListenAttached[eventName]) {
      nativeListenAttached[eventName] = true;
      const tauriListen = w.__TAURI__?.event?.listen || w.__TAURI_INTERNALS__?.listen;
      if (tauriListen) {
        tauriListen(eventName, (tauriEvent) => {
          const payload = tauriEvent.payload;
          if (import.meta.env.DEV) {
            console.log(`[EVENT RECEIVED] ${eventName}:`, JSON.stringify(payload));
          }
          const set = eventListeners[eventName];
          if (set) {
            set.forEach((cb) => {
              try {
                cb({ data: payload });
              } catch (err) {
                console.error(`Error in listener for ${eventName}:`, err);
              }
            });
          }
        });
      }
    }

    return () => {
      const set = eventListeners[eventName];
      if (set) {
        set.delete(wrapped);
      }
    };
  },

  Once<T = unknown>(eventName: string, callback: (event: { data: T }) => void): () => void {
    const unlisten = Events.On<T>(eventName, (ev) => {
      unlisten();
      callback(ev);
    });
    return unlisten;
  },

  Off<T = unknown>(eventName: string, callback?: (event: { data: T }) => void) {
    if (!callback) {
      delete eventListeners[eventName];
    } else {
      const set = eventListeners[eventName];
      if (set) {
        set.delete(callback as unknown as EventCallback);
      }
    }
  },

  async Emit(eventName: string, data?: unknown): Promise<void> {
    // Local dispatch
    const set = eventListeners[eventName];
    if (set) {
      set.forEach((cb) => {
        try {
          cb({ data });
        } catch (err) {
          console.error(`Error in local dispatch for ${eventName}:`, err);
        }
      });
    }

    if (hasTauri()) {
      const payload = (data && typeof data === 'object' ? data : {}) as Record<string, unknown>;
      if (eventName === 'startUpload') {
        await tauriInvoke('start_upload', {
          files: payload.files || [],
          dryRun: payload.dryRun,
          recursive: payload.recursive,
        });
        return;
      }
      if (eventName === 'uploadCancel') {
        await tauriInvoke('cancel_upload');
        return;
      }
      if (eventName === 'uploadPause') {
        await tauriInvoke('pause_upload');
        return;
      }
      if (eventName === 'uploadResume') {
        await tauriInvoke('resume_upload');
        return;
      }
      if (eventName === 'app:ready') {
        await tauriInvoke('app_ready');
        return;
      }
      if (eventName === 'dev:test-notification') {
        await tauriInvoke('test_notification', {
          title: payload.title,
          body: payload.body,
        });
        return;
      }

      const w = getTauriWindow();
      const tauriEmit = w?.__TAURI__?.event?.emit || w?.__TAURI_INTERNALS__?.emit;
      if (tauriEmit) {
        return tauriEmit(eventName, data);
      }
    }
  },
};

export const Browser = {
  async OpenURL(url: string): Promise<void> {
    if (!isSafeHttpUrl(url)) {
      console.warn('Blocked unsafe URL in Browser.OpenURL:', url);
      return;
    }
    if (hasTauri()) {
      await tauriInvoke('open_url', { url });
      return;
    }
    if (typeof window !== 'undefined') {
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  },
};

export const Clipboard = {
  async SetText(text: string): Promise<void> {
    let lastError: unknown = null;
    if (hasTauri()) {
      try {
        await tauriInvoke('clipboard_set_text', { text });
        return;
      } catch (err) {
        lastError = err;
      }
    }
    if (typeof navigator !== 'undefined' && navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(text);
      return;
    }
    throw (lastError instanceof Error ? lastError : new Error('Clipboard write unavailable'));
  },

  async Text(): Promise<string> {
    if (hasTauri()) {
      try {
        const text = await tauriInvoke<string>('clipboard_get_text');
        if (typeof text === 'string') {
          return text;
        }
      } catch {
        // Fallback to navigator
      }
    }
    if (navigator.clipboard && navigator.clipboard.readText) {
      try {
        return await navigator.clipboard.readText();
      } catch {
        // Fallback
      }
    }
    return '';
  },
};

export const Window = {
  async SetResizable(resizable: boolean): Promise<void> {
    if (hasTauri()) {
      await tauriInvoke('set_resizable', { resizable });
    }
  },

  async SetMinSize(width: number, height: number): Promise<void> {
    if (hasTauri()) {
      await tauriInvoke('set_min_size', { width, height });
    }
  },

  async Center(): Promise<void> {
    if (hasTauri()) {
      await tauriInvoke('center_window');
    }
  },

  async SetTitle(title: string): Promise<void> {
    if (hasTauri()) {
      await tauriInvoke('set_title', { title });
      return;
    }
    if (typeof document !== 'undefined') {
      document.title = title;
    }
  },
};

export const Create = {
  Nullable: <T, U>(fn?: (val: T) => U) => (val: T | null | undefined): U | T | null =>
    val === null || val === undefined ? null : fn ? fn(val) : val,
  Array: <T, U>(fn?: (item: T) => U) => (arr: T[]): Array<U | T> =>
    Array.isArray(arr) ? arr.map((item) => (fn ? fn(item) : item)) : [],
  Map: (_k: unknown, _v: unknown) => <T extends Record<string, unknown>>(obj: T | null | undefined): T | Record<string, never> =>
    obj || {},
  Any: <T>(val: T): T => val,
};

export const Call = {
  async ByID(_id: number, ..._args: unknown[]): Promise<null> {
    return null;
  },
};

export type CancellablePromise<T> = Promise<T>;
