// Only for the tests: a window of somebody who reads English.
import { vi } from "vitest";

vi.stubGlobal("navigator", { languages: ["en"] });
