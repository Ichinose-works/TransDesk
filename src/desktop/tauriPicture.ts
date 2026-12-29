import { Channel, invoke } from "@tauri-apps/api/core";
import type { CleanedPicture, PictureService } from "../types";
import { call } from "./tauriEngine";

const png = (bytes: ArrayBuffer) => new Blob([bytes], { type: "image/png" });
const bytesOf = async (picture: Blob) => new Uint8Array(await picture.arrayBuffer());

function channel<T>(onMessage: (value: T) => void): Channel<T> {
  const made = new Channel<T>();
  made.onmessage = onMessage;
  return made;
}

/** 桌面版的译图：擦字、补图都在本机后端做，译文由界面画上去。 */
export const tauriPicture: PictureService = {
  clean: (areas, signal) => call<CleanedPicture>("clean_image", { areas }, signal),
  inpaint: (areas, onProgress, signal) =>
    call("inpaint_image", { areas, onProgress: channel<number>(onProgress) }, signal),
  layer: async (layer) => png(await invoke<ArrayBuffer>("image_layer", { layer })),
  redraw: async (profile, replacements, signal) =>
    png(await call<ArrayBuffer>("redraw_image", { profile, replacements }, signal)),
  copy: async (picture) => {
    await invoke("copy_image", await bytesOf(picture));
  },
  save: async (picture) => invoke<boolean>("save_image", await bytesOf(picture)),
  inpainter: {
    status: () => invoke("inpainter_status"),
    download: (onProgress, signal) => call("download_inpainter", { onProgress: channel<number>(onProgress) }, signal),
    remove: () => invoke("remove_inpainter")
  }
};
