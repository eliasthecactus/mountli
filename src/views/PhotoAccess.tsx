import { useEffect, useState } from "react";
import { text } from "../lib/text";

const allowed = () => window.android?.photos() ?? true;

/** Android asks a person whether Mountli may see the photos. Without that, a location waits for them in vain. */
export function askForPhotos() {
  if (!allowed()) window.android?.askForPhotos();
}

/** Says that this is not allowed, and nothing if it is. */
export function PhotoAccess() {
  const [fine, setFine] = useState(allowed);
  useEffect(() => {
    const look = () => setFine(allowed());
    window.addEventListener("photos", look);
    return () => window.removeEventListener("photos", look);
  }, []);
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
