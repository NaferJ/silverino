# silverino — brand and art rules

Draft v0. Written before generating art, not after. Any generated banner, icon,
or landing visual is judged against this file. If the output and this file
disagree, the output is wrong until the owner changes the file.

## What the brand is

silverino is a native desktop chat client for moderators. The brand must feel
like the tool: fast, precise, built by someone inside streaming culture. It is
not a SaaS product and must never look like one.

References the owner has repeatedly approved:

- context-dot-dev/blood-browser — dithered pixel art, one hero shape, strict
  palette, crisp modern type over pixel art.
- Y2K liquid chrome — real metal: hard black reflection bands, bright white
  hotspots, mercury drops, four-point star glints.

The brand fuses these two: chrome content, pixel-art execution.

## The one shape

The speech bubble. A rounded-square bubble with a short tail. Everything in the
art system is built from it or around it; nothing unrelated gets introduced.

The mark is the bubble rendered in liquid metal, then dithered. No secondary
logo concepts.

## Palette — liquid silver, exact steps

The art uses these tones and nothing else. Interpolated dither steps between
back and front are allowed; hues are not.

| role      | hex       | use                                   |
| --------- | --------- | ------------------------------------- |
| back      | `#0A0B0D` | ground, deepest dither step           |
| graphite  | `#23262B` | dark reflection bands in metal        |
| mid silver| `#8E959E` | midtone steps                         |
| front     | `#D9DDE3` | lit metal, main foreground pixels     |
| highlight | `#FFFFFF` | hotspots, star glints, sparkles only  |

Rules:

- White is scarce. It is for hotspots and glints. If white covers more than a
  few percent of the art, the art is wrong.
- Metal is built from hard light/dark bands, never soft gray gradients.
  Mid-gray mush is the failure mode of the two rejected banners.
- No hue. No blue tint, no warm tint. Silver is neutral. (Type may sit on the
  art in pure neutral gray.)

## Art system

1. Source art is simple, bold, vector-drawn shapes: the bubble, star glints,
   mercury drops. No clutter, no unrelated elements.
2. Liquid metal effect (Paper liquid-metal shader) gives the chrome its hard
   bands. It is applied inside shapes only — never full-frame.
3. The dithering pass (Paper image-dithering, Bayer 4x4 or 8x8) is applied to
   hero art. Pixel size large enough to read as intentional pixel art at
   thumbnail scale, small enough that the shape is legible.
4. Type is NEVER dithered. Crisp grotesque type over pixel art is the contrast
   that makes the system look intentional.
5. Composition: one dominant element. The hero art covers most of the visual
   weight. No small uppercase eyebrow labels. No feature lists in graphics.
   At most: wordmark + one functional sentence.

## The ground (banner and social backgrounds, approved 2026-12-30)

The background is a scene, not a void — but it is a luminous scene. Rules hard-won
across ten critic rounds:

1. **No black anywhere in the ground.** A near-black ground blends into GitHub's
   dark page and the banner stops reading as a designed object. The floor tone
   is the flat field `#454A52` everywhere. Darker tones may not appear in the
   ground at all — depth comes from light, not shadow.
2. **Clouds are light wisps, never dark holes.** Dark formations read as black
   holes and vibrate when scrolling. Wisps are `#606970` mist screen-blended
   over the field. Blood-browser's dark-on-light woodcut logic does not
   translate to a hueless palette — inverted, it dies.
3. **Tonal-delta rule: any two adjacent tones stay within ~25 luminance
   points.** Bigger deltas make ordered-dither texture appear to move when the
   page scrolls. This is measurable, not taste.
4. **Wisps are compact and organic** (noise stretchX ≈ 2.2, baseCell ≈ 200,
   threshold ≈ 0.38). Stretching beyond ~3 slices formations into dotted
   horizontal lines — the artifact of the rejected rounds.
5. **The starfield is one family:** tiny square dots and mini concave sparkles
   matching the hero accent stars. Plus-sign crosses are banned.
6. The luminous ground applies to banner-format art (banner, social card).
   The app icon keeps the noir `#0A0B0D` ground — at icon sizes contrast
   outranks system purity.

## Type

- Wordmark: Space Grotesk 700, lowercase, tight (tracking -0.02em). Proven in
  the approved banner. Rethink Sans is banned — it is blood-browser's face and
  reads copycat.
- Functional text: same family, sentence case, never all-caps eyebrow style.

## Proven parameters (approved banner, 2026-12-30 background system)

These are the exact settings of the approved banner. Start every new asset
from them and deviate only with a reason. Canonical machine-readable copy:
`design/shader-test/specs-production.json` (banner + social).

- Liquid metal: colorTint #eeeeee (lower visibly darkens — it is a color-burn
  darkener, not a brightness knob), softness 0.25, repetition 2.0, contour 0.55,
  distortion 0.12, angle 70, shiftRed/shiftBlue 0 (hueless metal), frame 0.
- Rim light: stroke of the shape path, linear gradient #ffffff → #2c3036
  top-left to bottom-right, lineWidth 2.2% of shape size. Still drawn on the
  luminous ground — it defines the silhouette.
- Silhouette clip: the liquid-metal render fills its canvas with opaque
  colorBack. Clip the render to the shape mask (`destination-in`) before
  compositing or it prints a dark rectangle on any ground lighter than black.
- Ground: flat field #454A52; hero halo rgba(62,67,75) radial behind the
  bubble, strength 0.5; light wisps #606970 screen-blended at 0.85, noise
  seed 7, baseCell 200, stretchX 2.2, threshold 0.38, gamma 1.0, midDensity
  0.25; starfield 90 stars, seed 42.
- Dither: Bayer 4x4 (type 3), pxSize 6 at 2560-wide art (scale proportionally),
  colorSteps 4. Palette back #0A0B0D / front #D9DDE3 / highlight #FFFFFF.
- Sparkles: concave 4-point stars (quadratic curves), flat radial fill
  #ffffff → #4d525a — never liquid metal inside small shapes (renders dark).
- Hero scale: bubble height 580 at 800-tall canvas — blood-bold, slight bleed
  is intentional.
- Re-renders from the same spec are deterministic to within 1/255 per channel
  (GPU float noise) — treat them as exact.
- Pipeline: design/shader-test/ — see the shader-brand-pipeline skill for the
  full method and gotchas.

## What "done" means for the banner

- Reads as intentional at 400px wide (GitHub README render width) and as a
  64px crop.
- One idea dominates. If two elements compete, one gets deleted.
- Palette audit passes: only the tones above, white scarce.
- Survives three rounds of design-critic review before being shown.

## Explicitly banned

- Gradients that go to white or gray mush instead of through hard bands.
- Glassmorphism, blur panels, purple/blue SaaS gradients.
- Eyebrow labels, badge clusters, feature bullets inside art.
- Stock-style clipart bubbles. The bubble is drawn, not copied.
- AI-image-generator output as final art. (Reference only.)
