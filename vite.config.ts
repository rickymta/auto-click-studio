import { defineConfig } from "vite";

// Tauri expects a fixed dev port and must see Rust compiler output in the terminal.
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1470,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "es2022",
    rollupOptions: {
      input: {
        main: "index.html",
        overlay: "overlay.html",
      },
    },
  },
});
