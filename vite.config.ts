import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    host: "127.0.0.1",
    port: 1431,
    strictPort: true,
    // 后端的编译产物不归前端管；盯着它们，文件被编译器占用时开发服务器会崩。
    watch: { ignored: ["**/src-tauri/**"] }
  },
  preview: {
    host: "127.0.0.1",
    port: 1432,
    strictPort: true
  }
});
