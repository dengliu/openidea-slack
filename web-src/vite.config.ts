import path from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const outDir = path.resolve(import.meta.dirname, "../web");

export default defineConfig({
  base: "./",
  plugins: [react()],
  build: {
    outDir,
    emptyOutDir: true,
    target: "es2022",
    sourcemap: false,
    assetsInlineLimit: 0,
    rollupOptions: {
      input: {
        sidebar: path.resolve(import.meta.dirname, "sidebar.html"),
        chat: path.resolve(import.meta.dirname, "chat.html"),
        file: path.resolve(import.meta.dirname, "file.html"),
      },
    },
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/testSetup.ts"],
  },
});
