export const now = () => (typeof performance !== "undefined" ? performance.now() : Date.now());
