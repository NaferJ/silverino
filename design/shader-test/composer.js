// Banner composition. Runs in the browser, uses window.harness pieces.
// Art direction lives here; shader mechanics live in harness.js.

const PALETTE = {
  back: '#0A0B0D',
  graphite: '#23262B',
  mid: '#8E959E',
  front: '#D9DDE3',
  highlight: '#FFFFFF',
};

async function compose(spec) {
  const H = window.harness;
  const W = spec.width ?? 2560;
  const Hh = spec.height ?? 800;

  // ---- 1. chrome pieces via liquid metal ----
  const pieces = {};

  const renderSize = spec.bubbleRenderSize ?? 900;
  const bubbleMask = H.drawBubbleMask(renderSize, { radius: spec.bubbleRadius ?? 0.24 });
  const bubbleMetalUrl = await H.renderLiquidMetal(bubbleMask, { scale: 1.0, ...(spec.metal ?? {}) });
  // composite rim light over the metal, aligned (same coordinate space)
  const metalImg = await H.loadImage(bubbleMetalUrl);
  const bc = H.makeCanvas(renderSize, renderSize);
  const bctx = bc.getContext('2d');
  bctx.drawImage(metalImg, 0, 0, renderSize, renderSize);
  bctx.drawImage(H.drawBubbleRim(renderSize, { radius: spec.bubbleRadius ?? 0.24 }), 0, 0);
  const crop = H.cropToContent(bc);
  const bcrop = H.makeCanvas(crop.w, crop.h);
  bcrop.getContext('2d').drawImage(bc, crop.x, crop.y, crop.w, crop.h, 0, 0, crop.w, crop.h);
  pieces.bubble = await H.loadImage(bcrop.toDataURL('image/png'));

  if (spec.stars !== false) {
    const starMask = H.drawStarMask(420, spec.starWaist ?? 0.17);
    const sc = H.makeCanvas(420, 420);
    const sx = sc.getContext('2d');
    sx.drawImage(starMask, 0, 0);
    sx.globalCompositeOperation = 'source-in';
    const sg = sx.createRadialGradient(210, 168, 12, 210, 210, 280);
    sg.addColorStop(0, '#ffffff');
    sg.addColorStop(0.45, '#ccd1d9');
    sg.addColorStop(1, '#4d525a');
    sx.fillStyle = sg;
    sx.fillRect(0, 0, 420, 420);
    pieces.star = await H.loadImage(sc.toDataURL('image/png'));
  }

  if (spec.drops) {
    const dropMask = H.drawDropMask(300);
    pieces.drop = await H.loadImage(await H.renderLiquidMetal(dropMask, {
      ...(spec.metal ?? {}),
      repetition: (spec.metal?.repetition ?? 2.0) * 1.2,
    }));
  }

  // ---- 2. continuous-tone art layer ----
  const art = H.makeCanvas(W, Hh);
  const ctx = art.getContext('2d');

  // ground
  ctx.fillStyle = PALETTE.back;
  ctx.fillRect(0, 0, W, Hh);

  // radial glow behind hero — gives the dither low-frequency structure
  const glowX = spec.glowX ?? W * 0.5;
  const glowY = spec.glowY ?? Hh * 0.62;
  const glowR = spec.glowRadius ?? Hh * 1.15;
  const g = ctx.createRadialGradient(glowX, glowY, 0, glowX, glowY, glowR);
  const glowStrength = spec.glowStrength ?? 0.16;
  g.addColorStop(0, `rgba(142,149,158,${glowStrength})`);
  g.addColorStop(0.4, `rgba(70,75,82,${glowStrength * 0.4})`);
  g.addColorStop(1, 'rgba(10,11,13,0)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, W, Hh);

  // hero bubble
  const bh = spec.bubbleHeight ?? Hh * 0.78;
  const bw = bh * (pieces.bubble.width / pieces.bubble.height);
  const bx = (spec.bubbleX ?? 0.5) * W - bw / 2;
  const by = (spec.bubbleY ?? 0.58) * Hh - bh / 2;
  ctx.drawImage(pieces.bubble, bx, by, bw, bh);

  // sparkles
  if (pieces.star) {
    for (const s of spec.starPlacements ?? [
      { x: 0.30, y: 0.24, size: 0.15 },
      { x: 0.71, y: 0.18, size: 0.10 },
      { x: 0.76, y: 0.72, size: 0.07 },
    ]) {
      const ss = Hh * s.size;
      ctx.drawImage(pieces.star, s.x * W - ss / 2, s.y * Hh - ss / 2, ss, ss);
    }
  }

  // drops
  if (pieces.drop) {
    for (const d of spec.dropPlacements ?? [{ x: 0.66, y: 0.30, size: 0.09 }]) {
      const ds = Hh * d.size;
      ctx.drawImage(pieces.drop, d.x * W - ds / 2, d.y * Hh - ds / 2, ds, ds);
    }
  }

  // ---- 3. dither pass over the whole art layer ----
  const dithered = await H.renderDither(art.toDataURL('image/png'), W, Hh, spec.dither ?? {});
  const ditheredImg = await H.loadImage(dithered);

  // ---- 4. final canvas: dithered art + crisp type ----
  const out = H.makeCanvas(W, Hh);
  const octx = out.getContext('2d');
  octx.imageSmoothingEnabled = false;
  octx.drawImage(ditheredImg, 0, 0, W, Hh);

  if (spec.type !== false) {
    const fontFamily = spec.fontFamily ?? 'Space Grotesk';
    const weight = spec.fontWeight ?? 700;
    const px = spec.fontPx ?? Math.round(Hh * 0.30);
    octx.fillStyle = spec.typeColor ?? '#EDEFF2';
    octx.font = `${weight} ${px}px "${fontFamily}"`;
    octx.textAlign = 'center';
    octx.textBaseline = 'alphabetic';
    const tx = (spec.typeX ?? 0.5) * W;
    const ty = (spec.typeY ?? 0.30) * Hh;
    const tracking = spec.tracking ?? -0.02;
    // manual letter-spacing
    const word = spec.word ?? 'silverino';
    const widths = [...word].map((ch) => octx.measureText(ch).width);
    const total = widths.reduce((a, b) => a + b, 0) + tracking * px * (word.length - 1);
    let cx = tx - total / 2;
    for (let i = 0; i < word.length; i++) {
      octx.fillText(word[i], cx + widths[i] / 2, ty);
      cx += widths[i] + tracking * px;
    }

    if (spec.caption) {
      const capPx = spec.captionPx ?? Math.round(Hh * 0.055);
      octx.font = `${spec.captionWeight ?? 500} ${capPx}px "${fontFamily}"`;
      octx.fillStyle = spec.captionColor ?? '#9BA1A9';
      octx.fillText(spec.caption, tx, ty + (spec.captionOffset ?? Hh * 0.09));
    }
  }

  return out.toDataURL('image/png');
}

// render just the art layer before/after dithering for inspection
async function composeDebug(spec) {
  return { note: 'use compose() — debug hooks inline' };
}

window.composeBanner = compose;
