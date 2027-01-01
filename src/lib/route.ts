// The page is part of the address, so the back button of a phone or a browser does what people expect.

export type Route =
  | { page: "locations"; id: string | null }
  | { page: "add"; choice: string | null; draft: number | null }
  | { page: "edit"; id: string }
  | { page: "settings" };

export function parse(hash: string): Route {
  const [page, id, more] = hash.replace(/^#\/?/, "").split("/").map(decode);
  if (page === "settings") return { page };
  if (page === "add") return { page, choice: id || null, draft: more ? Number(more) : null };
  if (page === "location" && id && more === "edit") return { page: "edit", id };
  return { page: "locations", id: page === "location" && id ? id : null };
}

function decode(part: string): string {
  try {
    return decodeURIComponent(part);
  } catch {
    return "";
  }
}

export const toLocations = "#/";
export const toSettings = "#/settings";
export const toAdd = "#/add";
export const toChoice = (id: string) => `#/add/${encodeURIComponent(id)}`;
export const toDraft = (id: string, draft: number) => `${toChoice(id)}/${draft}`;
export const toLocation = (id: string) => `#/location/${encodeURIComponent(id)}`;
export const toEdit = (id: string) => `${toLocation(id)}/edit`;
