export default {
  base: process.env.PILOT_VITE_BASE ?? "/lazy-pilot/",
  optimizeDeps: { exclude: ["@sentropic/bash"] },
  build: { assetsInlineLimit: 0 },
};
