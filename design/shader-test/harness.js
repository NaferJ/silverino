import {
  ShaderMount,
  liquidMetalFragmentShader,
  imageDitheringFragmentShader,
  toProcessedLiquidMetal,
} from '/node_modules/@paper-design/shaders/dist/index.js';

function hexToVec4(hex, alpha = 1) {
  const h = hex.replace('#', '');
  return [
    parseInt(h.slice(0, 2), 16) / 255,
    parseInt(h.slice(2, 4), 16) / 255,
    parseInt(h.slice(4, 6), 16) / 255,
    alpha,
  ];
}

function makeMount(width, height) {
  const div = document.createElement('div');
  div.className = 'mount';
  div.style.width = width + 'px';
  div.style.height = height + 'px';
  document.body.appendChild(div);
  return div;
}

async function mountRenderOnce(div, fragmentShader, uniforms, frame = 0) {
  const mount = new ShaderMount(
    div,
    fragmentShader,
    uniforms,
    { preserveDrawingBuffer: true },
    0, // speed: static
    frame,
    1, // minPixelRatio
  );
  // wait for textures/program to be ready, then force render passes
  for (let i = 0; i < 30; i++) {
    mount.requestRender();
    await new Promise((r) => requestAnimationFrame(r));
  }
  const canvas = div.querySelector('canvas');
  const out = canvas.toDataURL('image/png');
  mount.dispose();
  div.remove();
  return out;
}

function loadImage(dataUrl) {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = reject;
    img.src = dataUrl;
  });
}

// ---------- vector source art ----------

// Rounded-rect speech bubble with tail, white on transparent.
// Drawn in a size x size box.
export function traceBubblePath(ctx, size, opts = {}) {
  const pad = size * 0.14;
  const w = size - pad * 2;
  const h = w * 0.80;
  const x0 = pad;
  const y0 = pad * 0.8;
  const r = w * (opts.radius ?? 0.24);

  ctx.beginPath();
  ctx.moveTo(x0 + r, y0);
  ctx.arcTo(x0 + w, y0, x0 + w, y0 + h, r);
  ctx.arcTo(x0 + w, y0 + h, x0, y0 + h, r);
  // broad tail: thick base, gentle curve to a blunted point
  ctx.lineTo(x0 + w * 0.34, y0 + h);
  ctx.quadraticCurveTo(x0 + w * 0.20, y0 + h + w * 0.02, x0 + w * 0.13, y0 + h + w * 0.13);
  ctx.quadraticCurveTo(x0 + w * 0.16, y0 + h + w * 0.03, x0 + w * 0.185, y0 + h);
  ctx.arcTo(x0, y0 + h, x0, y0, r);
  ctx.arcTo(x0, y0, x0 + w, y0, r);
  ctx.closePath();
}

export function drawBubbleMask(size, opts = {}) {
  const c = document.createElement('canvas');
  c.width = size;
  c.height = size;
  const ctx = c.getContext('2d');
  traceBubblePath(ctx, size, opts);
  ctx.fillStyle = '#fff';
  ctx.fill();
  return c;
}

// rim light: stroke the same path with a directional bright gradient
export function drawBubbleRim(size, opts = {}) {
  const c = document.createElement('canvas');
  c.width = size;
  c.height = size;
  const ctx = c.getContext('2d');
  traceBubblePath(ctx, size, opts);
  const g = ctx.createLinearGradient(0, 0, size, size);
  g.addColorStop(0, '#ffffff');
  g.addColorStop(0.35, '#e8ebef');
  g.addColorStop(0.65, '#6a7078');
  g.addColorStop(1, '#2c3036');
  ctx.strokeStyle = g;
  ctx.lineWidth = size * (opts.width ?? 0.022);
  ctx.lineJoin = 'round';
  ctx.stroke();
  return c;
}

// crop a canvas (or image) to its non-background content bbox.
// bg is treated as any pixel close to the page bg color; alpha also counts.
export function cropToContent(sourceCanvas, bgHex = '#0A0B0D', thresh = 14) {
  const w = sourceCanvas.width;
  const h = sourceCanvas.height;
  const ctx = sourceCanvas.getContext('2d');
  const data = ctx.getImageData(0, 0, w, h).data;
  const bg = [
    parseInt(bgHex.slice(1, 3), 16),
    parseInt(bgHex.slice(3, 5), 16),
    parseInt(bgHex.slice(5, 7), 16),
  ];
  let minX = w, minY = h, maxX = -1, maxY = -1;
  for (let y = 0; y < h; y += 2) {
    for (let x = 0; x < w; x += 2) {
      const i = (y * w + x) * 4;
      const dr = data[i] - bg[0], dg = data[i + 1] - bg[1], db = data[i + 2] - bg[2];
      const diff = Math.abs(dr) + Math.abs(dg) + Math.abs(db);
      if (diff > thresh) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
  }
  if (maxX < 0) return { x: 0, y: 0, w, h };
  const m = 2;
  return {
    x: Math.max(0, minX - m),
    y: Math.max(0, minY - m),
    w: Math.min(w, maxX + m) - Math.max(0, minX - m),
    h: Math.min(h, maxY + m) - Math.max(0, minY - m),
  };
}

// Four-point star glint (concave diamond star), white on transparent.
export function drawStarMask(size, waist = 0.12) {
  const c = document.createElement('canvas');
  c.width = size;
  c.height = size;
  const ctx = c.getContext('2d');
  const cx = size / 2;
  const cy = size / 2;
  const R = size * 0.48;
  const r = R * waist;
  ctx.fillStyle = '#fff';
  ctx.beginPath();
  // classic 4-point sparkle: tips at N/E/S/W, sides bowed inward
  const tips = [
    [cx, cy - R],
    [cx + R, cy],
    [cx, cy + R],
    [cx - R, cy],
  ];
  ctx.moveTo(tips[0][0], tips[0][1]);
  for (let i = 0; i < 4; i++) {
    const [tx1, ty1] = tips[i];
    const [tx2, ty2] = tips[(i + 1) % 4];
    // control point pulled toward center: quadratic curve bowed inward
    const mx = (tx1 + tx2) / 2;
    const my = (ty1 + ty2) / 2;
    const cpx = cx + (mx - cx) * waist * 2;
    const cpy = cy + (my - cy) * waist * 2;
    ctx.quadraticCurveTo(cpx, cpy, tx2, ty2);
  }
  ctx.closePath();
  ctx.fill();
  return c;
}

// Mercury drop: circle with a small tail bump on top — simple bold blob.
export function drawDropMask(size) {
  const c = document.createElement('canvas');
  c.width = size;
  c.height = size;
  const ctx = c.getContext('2d');
  const cx = size / 2;
  const cy = size / 2 + size * 0.04;
  const R = size * 0.34;
  ctx.fillStyle = '#fff';
  ctx.beginPath();
  ctx.arc(cx, cy, R, 0, Math.PI * 2);
  ctx.fill();
  ctx.beginPath();
  ctx.moveTo(cx - R * 0.45, cy - R * 0.7);
  ctx.quadraticCurveTo(cx, cy - R * 2.1, cx + R * 0.45, cy - R * 0.7);
  ctx.closePath();
  ctx.fill();
  return c;
}

// ---------- shader passes ----------

export async function renderLiquidMetal(maskCanvas, opts = {}) {
  const size = maskCanvas.width;
  const dataUrl = maskCanvas.toDataURL('image/png');
  const processed = await toProcessedLiquidMetal(dataUrl);
  const img = await loadImage(URL.createObjectURL(processed.pngBlob));

  const div = makeMount(size, size);
  const uniforms = {
    u_image: img,
    u_isImage: true,
    u_shape: 0,
    u_colorBack: hexToVec4(opts.colorBack ?? '#0A0B0D'),
    u_colorTint: hexToVec4(opts.colorTint ?? '#ffffff'),
    u_softness: opts.softness ?? 0.1,
    u_repetition: opts.repetition ?? 2.0,
    u_shiftRed: opts.shiftRed ?? 0.3,
    u_shiftBlue: opts.shiftBlue ?? 0.3,
    u_distortion: opts.distortion ?? 0.07,
    u_contour: opts.contour ?? 0.4,
    u_angle: opts.angle ?? 70,
    // sizing uniforms
    u_scale: opts.scale ?? 0.9,
    u_rotation: 0,
    u_offsetX: 0,
    u_offsetY: 0,
    u_fit: 1,
    u_originX: 0.5,
    u_originY: 0.5,
    u_worldWidth: 0,
    u_worldHeight: 0,
  };
  return mountRenderOnce(div, liquidMetalFragmentShader, uniforms, opts.frame ?? 1000);
}

export async function renderDither(sourceDataUrl, width, height, opts = {}) {
  const img = await loadImage(sourceDataUrl);
  const div = makeMount(width, height);
  const uniforms = {
    u_image: img,
    u_colorFront: hexToVec4(opts.colorFront ?? '#D9DDE3'),
    u_colorBack: hexToVec4(opts.colorBack ?? '#0A0B0D'),
    u_colorHighlight: hexToVec4(opts.colorHighlight ?? '#FFFFFF'),
    u_originalColors: false,
    u_inverted: false,
    u_type: opts.type ?? 3, // 4x4 bayer
    u_pxSize: opts.pxSize ?? 6,
    u_colorSteps: opts.colorSteps ?? 3,
    // sizing: image exactly matches canvas, fit none
    u_scale: 1,
    u_rotation: 0,
    u_offsetX: 0,
    u_offsetY: 0,
    u_fit: 1,
    u_originX: 0.5,
    u_originY: 0.5,
  };
  return mountRenderOnce(div, imageDitheringFragmentShader, uniforms, 0);
}

// ---------- composition helpers ----------

export function makeCanvas(w, h) {
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  return c;
}

window.harness = {
  drawBubbleMask,
  drawBubbleRim,
  cropToContent,
  traceBubblePath,
  drawStarMask,
  drawDropMask,
  renderLiquidMetal,
  renderDither,
  makeCanvas,
  loadImage,
  hexToVec4,
  ready: false,
};

window.harnessReady = (async () => {
  await document.fonts.ready;
  // force-load the specific faces
  await Promise.all([
    document.fonts.load('700 100px "Space Grotesk"'),
    document.fonts.load('500 100px "Space Grotesk"'),
    document.fonts.load('800 100px "Rethink Sans"'),
    document.fonts.load('600 100px "Rethink Sans"'),
    document.fonts.load('800 100px "Archivo"'),
  ]).catch(() => {});
  window.harness.ready = true;
  return true;
})();
