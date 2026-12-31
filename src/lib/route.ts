// The page is part of the address, so the back button of a phone or a browser does what people expect.

export type Route = { page: "locations"; id: string | null } | { page: "settings" };

export function parse(hash: string): Route {
  const [page, id] = hash.replace(/^#\/?/, "").split("/");
  if (page === "settings") return { page };
  return { page: "locations", id: page === "location" && id ? decodeURIComponent(id) : null };
}

export const toLocations = "#/";
export const toSettings = "#/settings";
export const toLocation = (id: string) => `#/location/${encodeURIComponent(id)}`;
