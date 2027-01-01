/// <reference types="vite/client" />

interface Window {
  /** Only in the app on Android, see `android/app/MainActivity.kt`. */
  android?: { paint(color: string): void };
}
