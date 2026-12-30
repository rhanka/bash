export default {
  base: process.env.PILOT_VITE_BASE ?? "/lazy-pilot/",
  optimizeDeps: { exclude: ["@sentropic/bash"] },
  worker: { format: "es" },
  build: { assetsInlineLimit: 0 },
};
