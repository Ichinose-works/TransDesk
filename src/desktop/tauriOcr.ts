import { invoke } from "@tauri-apps/api/core";
import type { OcrReading, OcrService } from "../types";
import { call } from "./tauriEngine";

/** 桌面版的识字：图片留在后端，在本机识别，界面只拿预览和文字。 */
export const tauriOcr: OcrService = {
  capture: () => invoke("start_capture"),
  open: async (file) => {
    await invoke("open_image", new Uint8Array(await file.arrayBuffer()));
  },
  openClipboard: () => invoke("open_clipboard_image"),
  rotate: () => invoke("rotate_image"),
  preview: async () => new Blob([await invoke<ArrayBuffer>("image_preview")], { type: "image/png" }),
  read: (signal) => call<OcrReading>("recognize_image", {}, signal),
  close: () => invoke("close_image")
};
