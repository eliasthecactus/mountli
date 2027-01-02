/// <reference types="vite/client" />

interface Window {
  /** Only in the app on Android, see `android/app/MainActivity.kt`. */
  android?: {
    paint(color: string): void;
    /** Whether Mountli may read the photos of this phone. */
    photos(): boolean;
    /** Asks a person for that. Afterwards, the window gets the event `photos`. */
    askForPhotos(): void;
  };
}
