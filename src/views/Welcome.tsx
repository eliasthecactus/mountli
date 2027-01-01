import { toAdd } from "../lib/route";
import { showExamples } from "../lib/store";
import { text } from "../lib/text";
import { Ridge } from "../ui/Ridge";

/** What a new device shows. */
export function Welcome() {
  return (
    <article className="welcome">
      <Ridge />
      <div>
        <img src="/icon.png" alt="" width="72" height="72" />
        <h1>{text.empty.title}</h1>
        <p>{text.empty.body}</p>
        <div className="actions">
          <a className="button" href={toAdd}>
            {text.empty.add}
          </a>
          <button type="button" className="link" onClick={() => void showExamples(true)}>
            {text.empty.examples}
          </button>
        </div>
      </div>
    </article>
  );
}
