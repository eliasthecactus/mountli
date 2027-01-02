import { useCallback, useEffect, useRef, useState } from "react";
import { toProblem } from "./engine";
import { beginLogin, cancelLogin, loginState, openLogin } from "./store";
import type { Form, Problem } from "./types";

/** How often the interface asks whether somebody has confirmed the login, in milliseconds. */
const PULSE = 1000;

export type Visit = { login: string; address: string; user: string | null; done: boolean };

/** One login in the browser, from the click until the form uses it or is left. */
export function useLogin(onDone: (login: string) => void, onProblem: (problem: Problem) => void) {
  const [visit, setVisit] = useState<Visit | null>(null);
  const open = useRef<string | null>(null);
  const after = useRef({ onDone, onProblem });
  after.current = { onDone, onProblem };

  /** What nobody uses any more should not stay open. */
  const end = useCallback(() => {
    if (open.current) void cancelLogin(open.current).catch(() => {});
    open.current = null;
    setVisit(null);
  }, []);
  useEffect(() => end, [end]);

  const begin = async (form: Form, id: string | null) => {
    end();
    try {
      const { login, address } = await beginLogin(form, id);
      open.current = login;
      setVisit({ login, address, user: null, done: false });
      await openLogin(login, address);
    } catch (reason) {
      end();
      after.current.onProblem(toProblem(reason));
    }
  };

  /** For somebody who has closed the page, or whose browser did not open it. */
  const openAgain = () => {
    if (visit) void openLogin(visit.login, visit.address).catch(() => {});
  };

  const waiting = visit && !visit.done ? visit.login : null;
  useEffect(() => {
    if (!waiting) return;
    const timer = setInterval(async () => {
      const state = await loginState(waiting).catch(
        (reason) => ({ state: "failed", problem: toProblem(reason) }) as const,
      );
      if (open.current !== waiting || state.state === "waiting") return;
      clearInterval(timer);
      if (state.state === "done") {
        setVisit((visit) => visit && { ...visit, user: state.user, done: true });
        after.current.onDone(waiting);
      } else {
        end();
        after.current.onProblem(toProblem(state.problem));
      }
    }, PULSE);
    return () => clearInterval(timer);
  }, [waiting, end]);

  return { visit, begin, openAgain, end };
}
