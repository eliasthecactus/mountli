import { links } from "../lib/links";
import { showExamples } from "../lib/store";
import { text } from "../lib/text";
import { Link } from "../ui/Link";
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
          <button type="button" className="button" onClick={() => void showExamples(true)}>
            {text.empty.examples}
          </button>
          <Link to={links.roadmap}>{text.empty.roadmap}</Link>
        </div>
      </div>
    </article>
  );
}
