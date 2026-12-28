import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import DemoApp from "./demo/DemoApp";
import DesktopApp from "./desktop/DesktopApp";
import "./styles.css";

// 在 Tauri 窗口里是桌面版；直接用浏览器打开是带样例数据的 Demo。
const desktop = "__TAURI_INTERNALS__" in window;
if (desktop) document.documentElement.classList.add("desktop");
else document.title = "TransDesk Demo";

createRoot(document.getElementById("root")!).render(<StrictMode>{desktop ? <DesktopApp /> : <DemoApp />}</StrictMode>);
