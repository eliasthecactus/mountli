import { useCallback, useEffect, useState } from "react";
import { call } from "../lib/engine";
import { text } from "../lib/text";

/** Whether Mountli may see the photos. Android answers the window, and the iPhone answers the engine. */
async function allowed(ask: boolean) {
  const { android } = window;
  if (!android) return call<boolean>("photos.allowed", { ask });
  if (ask && !android.photos()) android.askForPhotos();
  return android.photos();
}

/** The system asks a person whether Mountli may see the photos. Without that, a location waits for them in vain. */
export function askForPhotos() {
  void allowed(true)
    .catch(() => false)
    .then(() => window.dispatchEvent(new Event("photos")));
}

/** Says that this is not allowed, and nothing if it is. */
export function PhotoAccess() {
  const [fine, setFine] = useState(true);
  const look = useCallback(() => void allowed(false).then(setFine, () => setFine(true)), []);
  useEffect(() => {
    look();
    // Somebody may come back from the settings of the phone.
    window.addEventListener("photos", look);
    window.addEventListener("focus", look);
    return () => {
      window.removeEventListener("photos", look);
      window.removeEventListener("focus", look);
    };
  }, [look]);
  if (fine) return null;
  return (
    <section className="notice" role="alert">
      <b>{text.add.photosDenied}</b>
      <div className="buttons">
        <button type="button" onClick={askForPhotos}>
          {text.add.photosAllow}
        </button>
      </div>
    </section>
  );
}
