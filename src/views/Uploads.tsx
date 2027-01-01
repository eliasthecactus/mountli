import { text } from "../lib/text";
import { again, forget, type Upload, useUploads } from "../lib/uploads";

/** What is still on its way into this location. Whatever has arrived is in the folder and no longer here. */
export function Uploads({ location }: { location: string }) {
  const uploads = useUploads((store) => store.uploads).filter((upload) => upload.location === location);
  if (uploads.length === 0) return null;
  return (
    <section className="notice calm" aria-label={text.uploads.title}>
      <ul className="uploads">
        {uploads.map((upload) => (
          <li key={upload.id}>
            <span>{upload.file.name}</span>
            {upload.state === "waiting" && <small>{text.uploads.waiting}</small>}
            {upload.state === "sending" && <small>{text.uploads.sending(upload.percent)}</small>}
            {upload.state === "exists" && <Question upload={upload} />}
            {upload.state === "failed" && (
              <>
                <small className="wrong" role="alert">
                  {upload.message}
                </small>
                <span className="buttons">
                  <button type="button" onClick={() => again(upload.id, upload.there)}>
                    {text.uploads.again}
                  </button>
                  <button type="button" onClick={() => forget(upload.id)}>
                    {text.uploads.skip}
                  </button>
                </span>
              </>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

const Question = ({ upload: { id } }: { upload: Upload }) => (
  <>
    <small role="alert">{text.uploads.exists}</small>
    <span className="buttons">
      <button type="button" onClick={() => again(id, "both")}>
        {text.uploads.both}
      </button>
      <button type="button" onClick={() => again(id, "replace")}>
        {text.uploads.replace}
      </button>
      <button type="button" onClick={() => forget(id)}>
        {text.uploads.skip}
      </button>
    </span>
  </>
);
