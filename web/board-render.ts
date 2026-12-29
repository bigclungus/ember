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
      const { width, height } = d.canvas;
      if (![width,height].every(n => Number.isInteger(n) && n > 0 && n <= 4096))
        throw Error('Invalid image size from hardware canvas');
      const canvas = (canvases[i] ??= new OffscreenCanvas(width, height));
      const ctx = canvas.getContext('2d', { willReadFrequently: true })!;
      ctx.clearRect(0, 0, width, height);
      ctx.save();
      d.render(ctx, data.snapshots[i]);
      ctx.restore();
      // Transfer straight RGBA into GPUI. Never read pixels on the UI thread.
      return ctx.getImageData(0, 0, width, height).data.buffer;
    });
    self.postMessage({ pictures }, { transfer: pictures.filter((p): p is ArrayBuffer => !!p) });
  } catch (e) {
    self.postMessage({ error: String(e) });
  }
};
