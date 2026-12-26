import { definitions } from './sdk-loader.js';
import type { DeviceSpec } from './sdk.js';
let ready: Promise<DeviceSpec[]>;
const canvases: OffscreenCanvas[] = [];
self.onmessage = async ({ data }) => {
  try {
    if (data.board) {
      ready = definitions(data.board, data.sources);
      return;
    }
    const specs = await ready;
    const pictures = specs.map((d, i) => {
      if (!d.canvas || !d.render) return null;
      const canvas = (canvases[i] ??= new OffscreenCanvas(d.canvas.width, d.canvas.height));
      const ctx = canvas.getContext('2d')!;
      ctx.save();
      d.render(ctx, data.snapshots[i]);
      ctx.restore();
      return canvas.transferToImageBitmap();
    });
    self.postMessage({ pictures }, { transfer: pictures.filter((p): p is ImageBitmap => !!p) });
  } catch (e) {
    self.postMessage({ error: String(e) });
  }
};
