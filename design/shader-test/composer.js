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
  // clip the metal render to the silhouette: the shader fills its whole
  // canvas with opaque colorBack, which shows as a dark rectangle on any
  // ground lighter than pure black
  bctx.globalCompositeOperation = 'destination-in';
  bctx.drawImage(bubbleMask, 0, 0);
  bctx.globalCompositeOperation = 'source-over';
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
  const bg = spec.background ?? {};
  const bloodMode = bg.mode === 'blood';
  ctx.fillStyle = bloodMode ? (bg.fieldColor ?? '#23262B') : PALETTE.back;
  ctx.fillRect(0, 0, W, Hh);

  if (bloodMode) {
    // flat mid-tone field with one lighter halo behind the hero —
    // depth comes from dark cloud formations, not gradients
    const hx = spec.glowX ?? W * 0.5;
    const hy = spec.glowY ?? Hh * 0.62;
    const hr = spec.glowRadius ?? Hh * 0.9;
    const hg = ctx.createRadialGradient(hx, hy, 0, hx, hy, hr);
    const haloStrength = bg.haloStrength ?? 0.5;
    hg.addColorStop(0, `rgba(62,67,75,${haloStrength})`);
    hg.addColorStop(0.55, `rgba(46,51,57,${haloStrength * 0.45})`);
    hg.addColorStop(1, 'rgba(35,38,43,0)');
    ctx.fillStyle = hg;
    ctx.fillRect(0, 0, W, Hh);
  }

  // radial glow behind hero — gives the dither low-frequency structure
  // (skipped in blood mode: the halo above replaces it)
  const glowX = spec.glowX ?? W * 0.5;
  const glowY = spec.glowY ?? Hh * 0.62;
  const glowR = spec.glowRadius ?? Hh * 1.15;
  const g = ctx.createRadialGradient(glowX, glowY, 0, glowX, glowY, glowR);
  const glowStrength = spec.glowStrength ?? 0.16;
  g.addColorStop(0, `rgba(142,149,158,${glowStrength})`);
  g.addColorStop(0.4, `rgba(70,75,82,${glowStrength * 0.4})`);
  g.addColorStop(1, 'rgba(10,11,13,0)');
  ctx.fillStyle = g;
  if (!bloodMode) ctx.fillRect(0, 0, W, Hh);

  // nebula cloud wisps — noise masked toward the top/bottom edges,
  // dithered later into halftone formations (the blood-browser ground trick)
  const cloudStrength = bg.clouds ?? 0;
  if (cloudStrength > 0) {
    const noise = H.makeCloudNoise(W, Hh, {
      seed: bg.cloudSeed ?? 7,
      stretchX: bg.cloudStretch ?? 2.6,
      baseCell: bg.cloudScale ?? 110,
      threshold: bg.cloudThreshold ?? 0.32,
      gamma: bg.cloudGamma ?? 1.35,
    });
    // vertical band mask: dense at edges, quiet in the type/hero zone
    const masked = H.makeCanvas(W, Hh);
    const mctx = masked.getContext('2d');
    mctx.drawImage(noise, 0, 0);
    mctx.globalCompositeOperation = 'destination-in';
    const band = mctx.createLinearGradient(0, 0, 0, Hh);
    const edgeDensity = bg.cloudEdgeDensity ?? 1.0;
    const midDensity = bg.cloudMidDensity ?? 0.22;
    band.addColorStop(0, `rgba(0,0,0,${edgeDensity})`);
    band.addColorStop(0.22, `rgba(0,0,0,${edgeDensity * 0.45})`);
    band.addColorStop(0.42, `rgba(0,0,0,${midDensity})`);
    band.addColorStop(0.62, `rgba(0,0,0,${midDensity})`);
    band.addColorStop(0.82, `rgba(0,0,0,${edgeDensity * 0.5})`);
    band.addColorStop(1, `rgba(0,0,0,${edgeDensity * 0.85})`);
    mctx.fillStyle = band;
    mctx.fillRect(0, 0, W, Hh);
    // tint: dark formations bitten into the field (blood mode) or
    // graphite-silver wisps over black (classic mode)
    mctx.globalCompositeOperation = 'source-in';
    mctx.fillStyle = bg.cloudColor ?? (bloodMode ? '#0A0B0D' : '#565C66');
    mctx.fillRect(0, 0, W, Hh);
    ctx.save();
    ctx.globalCompositeOperation = bg.cloudBlend ?? (bloodMode ? 'source-over' : 'screen');
    ctx.globalAlpha = cloudStrength;
    ctx.drawImage(masked, 0, 0);
    ctx.restore();
  }

  // optional second cloud layer — counterformations for two-tone depth
  const c2 = bg.clouds2;
  if (c2) {
    const noise2 = H.makeCloudNoise(W, Hh, {
      seed: c2.cloudSeed ?? 31,
      stretchX: c2.cloudStretch ?? 4.2,
      baseCell: c2.cloudScale ?? 200,
      threshold: c2.cloudThreshold ?? 0.4,
      gamma: c2.cloudGamma ?? 1.0,
    });
    const masked2 = H.makeCanvas(W, Hh);
    const m2 = masked2.getContext('2d');
    m2.drawImage(noise2, 0, 0);
    m2.globalCompositeOperation = 'destination-in';
    const band2 = m2.createLinearGradient(0, 0, 0, Hh);
    band2.addColorStop(0, 'rgba(0,0,0,0.9)');
    band2.addColorStop(0.45, 'rgba(0,0,0,0.15)');
    band2.addColorStop(0.65, 'rgba(0,0,0,0.15)');
    band2.addColorStop(1, 'rgba(0,0,0,0.85)');
    m2.fillStyle = band2;
    m2.fillRect(0, 0, W, Hh);
    m2.globalCompositeOperation = 'source-in';
    m2.fillStyle = c2.cloudColor ?? '#2E3238';
    m2.fillRect(0, 0, W, Hh);
    ctx.save();
    ctx.globalCompositeOperation = c2.cloudBlend ?? 'source-over';
    ctx.globalAlpha = c2.strength ?? 0.5;
    ctx.drawImage(masked2, 0, 0);
    ctx.restore();
  }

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

  // starfield — crisp pixel crosses and dots snapped to the dither grid,
  // scattered over the whole canvas so the ground reads as a scene
  const starCount = bg.stars ?? 0;
  if (starCount > 0) {
    const rnd = H.mulberry32(bg.starSeed ?? 42);
    const grid = (spec.dither?.pxSize ?? 6);
    const snap = (v) => Math.round(v / grid) * grid + grid / 2;
    for (let i = 0; i < starCount; i++) {
      const px = snap(rnd() * W);
      const py = snap(rnd() * Hh);
      // thin out the wordmark band slightly rather than colliding with type
      const inTypeBand = py > Hh * 0.08 && py < Hh * 0.40 && Math.abs(px - W * 0.5) < W * 0.30;
      if (inTypeBand && rnd() < 0.65) continue;
      const kind = rnd();
      const brightness = 0.4 + rnd() * 0.6;
      const alpha = Math.min(1, brightness);
      if (kind < 0.38) {
        // tiny square dot: single grid cell
        const s = grid;
        octx.fillStyle = `rgba(217,221,227,${alpha * 0.8})`;
        octx.fillRect(px - s / 2, py - s / 2, s, s);
      } else {
        // mini concave sparkle — same family as the hero accent stars
        const big = kind > 0.92;
        const R = big ? grid * (2.2 + rnd() * 1.4) : grid * (1.1 + rnd() * 1.2);
        const waist = 0.17;
        octx.fillStyle = big
          ? `rgba(255,255,255,${Math.min(1, alpha + 0.15)})`
          : `rgba(224,228,233,${alpha})`;
        octx.beginPath();
        const tips = [[px, py - R], [px + R, py], [px, py + R], [px - R, py]];
        octx.moveTo(tips[0][0], tips[0][1]);
        for (let ti = 0; ti < 4; ti++) {
          const [tx1, ty1] = tips[ti];
          const [tx2, ty2] = tips[(ti + 1) % 4];
          const mx = (tx1 + tx2) / 2, my = (ty1 + ty2) / 2;
          octx.quadraticCurveTo(px + (mx - px) * waist * 2, py + (my - py) * waist * 2, tx2, ty2);
        }
        octx.closePath();
        octx.fill();
      }
    }
  }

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
