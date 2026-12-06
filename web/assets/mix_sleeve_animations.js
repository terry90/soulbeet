(() => {
  "use strict";
  if (typeof window === "undefined" || window.__soulbeetMixAnim) return;

  // =========================================================================
  // SLUG CANONICALIZATION
  // =========================================================================
  const SLUG_ALIASES = {
    drive_mix: "drive",
    comfort: "conservative",
    weekly_radar: "balanced",
    deep_cuts: "adventurous",
    noel: "winter_holiday",
    christmas: "winter_holiday",
    nye: "new_years_eve"
  };

  function canonicalSlug(raw) {
    let s = String(raw || "").trim().toLowerCase();
    for (const p of ["mix.seasonal.", "mix.moment.", "mix.rolling.", "mix.custom."]) {
      if (s.startsWith(p)) {
        s = s.slice(p.length);
        break;
      }
    }
    s = s.replace(/-/g, "_");
    for (const p of ["ctx_", "mix_", "playlist_"]) {
      if (s.startsWith(p)) {
        s = s.slice(p.length);
        break;
      }
    }
    if (SLUG_ALIASES[s]) s = SLUG_ALIASES[s];
    return Object.prototype.hasOwnProperty.call(RENDERERS, s) ? s : "curated_mix";
  }

  // =========================================================================
  // VIEWBOX MAPPER + SHARED GEOMETRY HELPERS
  // =========================================================================
  function createMapper(canvasW, canvasH, vbX, vbY, vbW, vbH, mode, alignX) {
    let sx, sy, dx, dy;
    if (mode === "stretch") {
      sx = canvasW / vbW;
      sy = canvasH / vbH;
      dx = -vbX * sx;
      dy = -vbY * sy;
    } else {
      const scale = mode === "slice"
        ? Math.max(canvasW / vbW, canvasH / vbH)
        : Math.min(canvasW / vbW, canvasH / vbH);
      sx = sy = scale;
      const drawnW = vbW * sx;
      const drawnH = vbH * sy;
      const anchorX = alignX === "max" ? (canvasW - drawnW) : (canvasW - drawnW) * 0.5;
      const anchorY = (canvasH - drawnH) * 0.5;
      dx = anchorX - vbX * sx;
      dy = anchorY - vbY * sy;
    }
    return {
      sx,
      sy,
      x: (vx) => dx + vx * sx,
      y: (vy) => dy + vy * sy,
      s: (v) => v * sx,
      sw: (v) => v * sx,
      sh: (v) => v * sy
    };
  }

  function fillRadialGlow(ctx, cx, cy, r, stops) {
    const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, r);
    for (const [offset, color] of stops) g.addColorStop(offset, color);
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, ctx.canvas._cssW, ctx.canvas._cssH);
  }

  function clamp01(v) { return v < 0 ? 0 : (v > 1 ? 1 : v); }
  function fract(v) { return v - Math.floor(v); }
  function smoothstep(a, b, x) {
    const t = clamp01((x - a) / (b - a));
    return t * t * (3 - 2 * t);
  }

  function roundRectPath(ctx, x, y, w, h, r) {
    if (typeof ctx.roundRect === "function") {
      ctx.roundRect(x, y, w, h, r);
      return;
    }
    const rad = Math.min(r, Math.abs(w) * 0.5, Math.abs(h) * 0.5);
    ctx.moveTo(x + rad, y);
    ctx.arcTo(x + w, y, x + w, y + h, rad);
    ctx.arcTo(x + w, y + h, x, y + h, rad);
    ctx.arcTo(x, y + h, x, y, rad);
    ctx.arcTo(x, y, x + w, y, rad);
    ctx.closePath();
  }

  // Seamless foil sweep gradient across [0..w] with zero pop at cycle boundaries (lerps RGB + alpha)
  function makeSeamlessFoilFill(ctx, w, h, baseRgb, baseA, brightRgb, boostA, t, period) {
    const baseRgba = `rgba(${baseRgb[0]},${baseRgb[1]},${baseRgb[2]},${baseA})`;
    const cyc = fract(t / period);
    const activeFrac = 0.62;
    if (cyc >= activeFrac) return baseRgba;
    const u = cyc / activeFrac;
    const env = smoothstep(0.0, 0.14, u) * (1 - smoothstep(0.86, 1.0, u));
    if (env <= 0.003) return baseRgba;
    const r = Math.round(baseRgb[0] + (brightRgb[0] - baseRgb[0]) * env);
    const gr = Math.round(baseRgb[1] + (brightRgb[1] - baseRgb[1]) * env);
    const b = Math.round(baseRgb[2] + (brightRgb[2] - baseRgb[2]) * env);
    const a = (baseA + boostA * env).toFixed(3);
    const cx = (-0.35 + u * 1.70) * w;
    const hw = 0.24 * w;
    const g = ctx.createLinearGradient(cx - hw, 0, cx + hw, h * 0.45);
    g.addColorStop(0, baseRgba);
    g.addColorStop(0.5, `rgba(${r},${gr},${b},${a})`);
    g.addColorStop(1, baseRgba);
    return g;
  }

  function drawDecadeText(ctx, w, h, isSquare, text, fillStyle) {
    ctx.save();
    if (isSquare) {
      const m = createMapper(w, h, 0, 0, 260, 260, "meet", "mid");
      ctx.font = `700 ${m.s(92)}px "Space Grotesk", sans-serif`;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle = fillStyle;
      if ("letterSpacing" in ctx) ctx.letterSpacing = `${m.s(-4)}px`;
      ctx.fillText(text, m.x(130), m.y(130));
    } else {
      const fontSize = 68;
      ctx.font = `700 ${fontSize}px "Space Grotesk", sans-serif`;
      ctx.textAlign = "right";
      ctx.fillStyle = fillStyle;
      if ("letterSpacing" in ctx) ctx.letterSpacing = "-3.06px";
      const metrics = ctx.measureText(text);
      if (
        metrics &&
        typeof metrics.fontBoundingBoxAscent === "number" &&
        typeof metrics.fontBoundingBoxDescent === "number"
      ) {
        ctx.textBaseline = "alphabetic";
        const baselineY = 56 + fontSize * 0.5 + (metrics.fontBoundingBoxAscent - metrics.fontBoundingBoxDescent) * 0.5;
        ctx.fillText(text, w - 12, baselineY);
      } else {
        ctx.textBaseline = "middle";
        ctx.fillText(text, w - 12, 56 + fontSize * 0.5);
      }
    }
    ctx.restore();
  }

  function drawStar4(ctx, m, cx, cy, rOut, rIn, color, alpha) {
    ctx.fillStyle = `rgba(${color},${alpha.toFixed(3)})`;
    ctx.beginPath();
    ctx.moveTo(m.x(cx), m.y(cy - rOut));
    ctx.lineTo(m.x(cx + rIn), m.y(cy - rIn));
    ctx.lineTo(m.x(cx + rOut), m.y(cy));
    ctx.lineTo(m.x(cx + rIn), m.y(cy + rIn));
    ctx.lineTo(m.x(cx), m.y(cy + rOut));
    ctx.lineTo(m.x(cx - rIn), m.y(cy + rIn));
    ctx.lineTo(m.x(cx - rOut), m.y(cy));
    ctx.lineTo(m.x(cx - rIn), m.y(cy - rIn));
    ctx.closePath();
    ctx.fill();
  }

  function drawDiamond(ctx, m, cx, cy, rx, ry, color, alpha) {
    ctx.fillStyle = `rgba(${color},${alpha.toFixed(3)})`;
    ctx.beginPath();
    ctx.moveTo(m.x(cx), m.y(cy - ry));
    ctx.lineTo(m.x(cx + rx), m.y(cy));
    ctx.lineTo(m.x(cx), m.y(cy + ry));
    ctx.lineTo(m.x(cx - rx), m.y(cy));
    ctx.closePath();
    ctx.fill();
  }

  function sampleCubic(pts, u) {
    const k = 1 - u;
    return [
      k * k * k * pts[0][0] + 3 * k * k * u * pts[1][0] + 3 * k * u * u * pts[2][0] + u * u * u * pts[3][0],
      k * k * k * pts[0][1] + 3 * k * k * u * pts[1][1] + 3 * k * u * u * pts[2][1] + u * u * u * pts[3][1]
    ];
  }

  function sampleQuad(p0, p1, p2, u) {
    const k = 1 - u;
    return [
      k * k * p0[0] + 2 * k * u * p1[0] + u * u * p2[0],
      k * k * p0[1] + 2 * k * u * p1[1] + u * u * p2[1]
    ];
  }

  // =========================================================================
  // 1. RAINY DAY (Refined Option C: Rain-to-Puddle Impact, no fixed puddle)
  // =========================================================================
  const RAIN_UX = -0.324;
  const RAIN_UY = 0.946;
  const RAIN_FAR = [
    { x0: 234, len: 36, w: 0.65, a: 0.11, spd: 0.13, ph: 0.07 },
    { x0: 268, len: 42, w: 0.70, a: 0.13, spd: 0.15, ph: 0.29 },
    { x0: 306, len: 34, w: 0.60, a: 0.10, spd: 0.14, ph: 0.53 },
    { x0: 344, len: 40, w: 0.68, a: 0.12, spd: 0.16, ph: 0.74 },
    { x0: 386, len: 38, w: 0.65, a: 0.11, spd: 0.13, ph: 0.91 }
  ];
  const RAIN_MID = [
    { x0: 254, len: 48, w: 0.85, a: 0.19, spd: 0.19, ph: 0.16 },
    { x0: 296, len: 54, w: 0.90, a: 0.21, spd: 0.20, ph: 0.44 },
    { x0: 338, len: 50, w: 0.85, a: 0.18, spd: 0.18, ph: 0.68 },
    { x0: 374, len: 56, w: 0.92, a: 0.20, spd: 0.21, ph: 0.86 }
  ];
  const RAIN_IMPACTS = [
    { landX: 322, landY: 178, period: 3.7, ph: 0.05, w: 1.15, a: 0.34, len: 60, maxR: 34, rippleA: 0.21 },
    { landX: 288, landY: 182, period: 4.3, ph: 0.22, w: 0.95, a: 0.26, len: 52, maxR: 26, rippleA: 0.17 },
    { landX: 356, landY: 177, period: 3.9, ph: 0.39, w: 1.05, a: 0.30, len: 56, maxR: 30, rippleA: 0.19 },
    { landX: 256, landY: 184, period: 4.8, ph: 0.57, w: 0.85, a: 0.22, len: 46, maxR: 22, rippleA: 0.14 },
    { landX: 378, landY: 180, period: 4.2, ph: 0.73, w: 1.00, a: 0.27, len: 54, maxR: 28, rippleA: 0.16 },
    { landX: 308, landY: 176, period: 4.5, ph: 0.89, w: 0.90, a: 0.24, len: 48, maxR: 24, rippleA: 0.15 }
  ];

  function drawRainLine(ctx, m, x1, y1, x2, y2, w, alpha) {
    if (alpha <= 0.004) return;
    const px1 = m.x(x1), py1 = m.y(y1);
    const px2 = m.x(x2), py2 = m.y(y2);
    const g = ctx.createLinearGradient(px1, py1, px2, py2);
    g.addColorStop(0, "rgba(186,230,253,0)");
    g.addColorStop(0.55, `rgba(147,197,253,${(0.60 * alpha).toFixed(3)})`);
    g.addColorStop(1, `rgba(224,242,254,${alpha.toFixed(3)})`);
    ctx.strokeStyle = g;
    ctx.lineWidth = Math.max(0.6, m.s(w));
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(px1, py1);
    ctx.lineTo(px2, py2);
    ctx.stroke();
  }

  function renderRainyDay(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 200, 0, 200, 200, "slice", "mid")
      : createMapper(w, h, 0, 0, 400, 200, "slice", "max");

    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.76, isSquare ? h * 0.5 : h * 0.22, Math.max(w, h) * 0.60, [
      [0, "rgba(96,165,250,0.22)"],
      [0.60, "rgba(56,189,248,0.06)"],
      [1, "rgba(96,165,250,0)"]
    ]);

    const effT = reduced ? 1.2 : t;
    for (const layer of [RAIN_FAR, RAIN_MID]) {
      for (const s of layer) {
        const u = fract(s.ph + effT * s.spd);
        const travel = u * 255 - 50;
        const x1 = s.x0 + 24 + RAIN_UX * travel;
        const y1 = -16 + RAIN_UY * travel;
        const env = Math.pow(Math.sin(u * Math.PI), 0.7);
        drawRainLine(ctx, m, x1, y1, x1 + RAIN_UX * s.len, y1 + RAIN_UY * s.len, s.w, s.a * env);
      }
    }

    const hitU = 0.56;
    for (const d of RAIN_IMPACTS) {
      const u = fract(effT / d.period + d.ph);
      if (u < hitU) {
        const fallT = u / hitU;
        const distRem = (1 - fallT) * 215;
        const tipX = d.landX - RAIN_UX * distRem;
        const tipY = d.landY - RAIN_UY * distRem;
        const tailX = tipX - RAIN_UX * d.len;
        const tailY = tipY - RAIN_UY * d.len;
        const fadeIn = smoothstep(0, 0.20, fallT);
        const fadeHit = 1 - smoothstep(0.90, 1.0, fallT) * 0.35;
        drawRainLine(ctx, m, tailX, tailY, tipX, tipY, d.w, d.a * fadeIn * fadeHit);
      } else {
        const rU = (u - hitU) / (1 - hitU);
        const eased = Math.pow(rU, 0.62);
        const rx = 2.0 + d.maxR * eased;
        const ry = rx * 0.16;
        const alpha = d.rippleA * smoothstep(0, 0.08, rU) * Math.pow(1 - rU, 2.15);
        if (alpha > 0.004) {
          ctx.strokeStyle = `rgba(186,230,253,${alpha.toFixed(3)})`;
          ctx.lineWidth = Math.max(0.65, m.s(0.95 - 0.30 * rU));
          ctx.beginPath();
          ctx.ellipse(m.x(d.landX), m.y(d.landY), m.s(rx), m.s(ry), 0, 0, Math.PI * 2);
          ctx.stroke();
        }
      }
    }
  }

  // =========================================================================
  // 2. SNOW DAY (Refined Option C: Sparser Buoyant Winter Breeze)
  // =========================================================================
  const SNOW_CRYSTALS_SPARSE = [
    { x0: 250, y0: 42, scale: 0.88, alpha: 0.36, arm: 14, sw: 1.15, hasV: true, rotSpd: 0.095, spd: 8.2 },
    { x0: 298, y0: 158, scale: 0.62, alpha: 0.27, arm: 13, sw: 1.25, hasV: false, rotSpd: -0.075, spd: 6.8 },
    { x0: 204, y0: 235, scale: 0.42, alpha: 0.20, arm: 12, sw: 1.35, hasV: false, rotSpd: 0.065, spd: 5.8 }
  ];
  const SNOW_DOTS_SPARSE = [
    { x0: 218, y0: 36, r: 2.0, a: 0.32, spd: 9.5, swFreq: 0.38, swAmp: 6, ph: 0.3 },
    { x0: 288, y0: 108, r: 1.4, a: 0.24, spd: 7.2, swFreq: 0.33, swAmp: 5, ph: 2.1 },
    { x0: 256, y0: 192, r: 2.3, a: 0.20, spd: 11.0, swFreq: 0.29, swAmp: 7, ph: 4.0 },
    { x0: 196, y0: 148, r: 1.3, a: 0.19, spd: 6.6, swFreq: 0.44, swAmp: 4, ph: 5.2 }
  ];

  function drawSnowCrystal(ctx, m, cx, cy, scale, arm, sw, alpha, angle, hasV) {
    if (alpha <= 0.004) return;
    ctx.save();
    ctx.translate(m.x(cx), m.y(cy));
    ctx.rotate(angle);
    const sc = m.s(scale);
    ctx.strokeStyle = `rgba(224,242,254,${alpha.toFixed(3)})`;
    ctx.lineCap = "round";
    ctx.lineWidth = Math.max(0.7, sw * sc);
    const dx = arm * 0.866, dy = arm * 0.5;
    ctx.beginPath();
    ctx.moveTo(0, -arm * sc); ctx.lineTo(0, arm * sc);
    ctx.moveTo(-dx * sc, -dy * sc); ctx.lineTo(dx * sc, dy * sc);
    ctx.moveTo(-dx * sc, dy * sc); ctx.lineTo(dx * sc, -dy * sc);
    ctx.stroke();
    if (hasV) {
      ctx.lineWidth = Math.max(0.6, 0.95 * sc);
      ctx.beginPath();
      ctx.moveTo(-3 * sc, -10 * sc); ctx.lineTo(0, -7 * sc); ctx.lineTo(3 * sc, -10 * sc);
      ctx.moveTo(-3 * sc, 10 * sc); ctx.lineTo(0, 7 * sc); ctx.lineTo(3 * sc, 10 * sc);
      ctx.stroke();
    }
    ctx.restore();
  }

  function renderSnowDay(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 154, 0, 180, 180, "slice", "mid")
      : createMapper(w, h, 0, 0, 320, 180, "slice", "max");

    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.76, isSquare ? h * 0.5 : h * 0.24, Math.max(w, h) * 0.62, [
      [0, "rgba(224,242,254,0.22)"],
      [0.55, "rgba(125,211,252,0.07)"],
      [1, "rgba(125,211,252,0)"]
    ]);

    const effT = reduced ? 0 : t;
    const minX = isSquare ? 148 : 172;
    const spanX = 195;
    const spanY = 270;

    for (const c of SNOW_CRYSTALS_SPARSE) {
      const u = fract((c.y0 + effT * c.spd) / spanY);
      const y = u * spanY - 24;
      const rawX = c.x0 - effT * c.spd * 0.36 + Math.sin(effT * 0.30 + c.x0) * 5.5;
      const x = minX + fract((rawX - minX) / spanX) * spanX;
      if (y > -20 && y < 200) {
        const envY = smoothstep(-16, 22, y) * (1 - smoothstep(154, 194, y));
        const envX = smoothstep(minX, minX + 26, x) * (1 - smoothstep(minX + spanX - 26, minX + spanX, x));
        drawSnowCrystal(ctx, m, x, y, c.scale, c.arm, c.sw, c.alpha * envY * envX, effT * c.rotSpd, c.hasV);
      }
    }
    for (const d of SNOW_DOTS_SPARSE) {
      const u = fract((d.y0 + effT * d.spd) / 250);
      const y = u * 250 - 18;
      const rawX = d.x0 - effT * d.spd * 0.34 + Math.sin(effT * d.swFreq + d.ph) * d.swAmp;
      const x = minX + fract((rawX - minX) / spanX) * spanX;
      if (y > -10 && y < 192) {
        const envY = smoothstep(-8, 22, y) * (1 - smoothstep(156, 188, y));
        const envX = smoothstep(minX, minX + 22, x) * (1 - smoothstep(minX + spanX - 22, minX + spanX, x));
        ctx.fillStyle = `rgba(240,249,255,${(d.a * envY * envX).toFixed(3)})`;
        ctx.beginPath();
        ctx.arc(m.x(x), m.y(y), m.s(d.r), 0, Math.PI * 2);
        ctx.fill();
      }
    }
  }

  // =========================================================================
  // 3. STORM & THUNDER (Refined Option B: Traveling Bolt Current)
  // =========================================================================
  const BOLT_PTS = [[242, 20], [220, 74], [240, 74], [210, 154]];
  const BOLT_SEG_LENS = [];
  let BOLT_TOTAL_LEN = 0;
  for (let i = 0; i < BOLT_PTS.length - 1; i++) {
    const l = Math.hypot(BOLT_PTS[i + 1][0] - BOLT_PTS[i][0], BOLT_PTS[i + 1][1] - BOLT_PTS[i][1]);
    BOLT_SEG_LENS.push(l);
    BOLT_TOTAL_LEN += l;
  }

  function sampleBolt(u) {
    const target = clamp01(u) * BOLT_TOTAL_LEN;
    let acc = 0;
    for (let i = 0; i < BOLT_SEG_LENS.length; i++) {
      if (target <= acc + BOLT_SEG_LENS[i] || i === BOLT_SEG_LENS.length - 1) {
        const f = BOLT_SEG_LENS[i] > 0 ? (target - acc) / BOLT_SEG_LENS[i] : 0;
        return [
          BOLT_PTS[i][0] + (BOLT_PTS[i + 1][0] - BOLT_PTS[i][0]) * f,
          BOLT_PTS[i][1] + (BOLT_PTS[i + 1][1] - BOLT_PTS[i][1]) * f
        ];
      }
      acc += BOLT_SEG_LENS[i];
    }
    return BOLT_PTS[BOLT_PTS.length - 1];
  }

  function strokeBoltSubpath(ctx, m, uStart, uEnd) {
    const d0 = clamp01(uStart) * BOLT_TOTAL_LEN;
    const d1 = clamp01(uEnd) * BOLT_TOTAL_LEN;
    if (d1 <= d0) return;
    const [sx, sy] = sampleBolt(uStart);
    ctx.beginPath();
    ctx.moveTo(m.x(sx), m.y(sy));
    let acc = 0;
    for (let i = 0; i < BOLT_SEG_LENS.length; i++) {
      const nextAcc = acc + BOLT_SEG_LENS[i];
      if (nextAcc > d0 && nextAcc < d1) {
        ctx.lineTo(m.x(BOLT_PTS[i + 1][0]), m.y(BOLT_PTS[i + 1][1]));
      }
      acc = nextAcc;
    }
    const [ex, ey] = sampleBolt(uEnd);
    ctx.lineTo(m.x(ex), m.y(ey));
    ctx.lineJoin = "round";
    ctx.lineCap = "round";
  }

  function renderStormNight(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 136, 0, 180, 180, "slice", "mid")
      : createMapper(w, h, 0, 0, 320, 180, "slice", "max");

    const baseCx = isSquare ? w * 0.5 : w * 0.72;
    const baseCy = isSquare ? h * 0.5 : h * 0.38;
    const r1 = Math.max(w, h) * 0.54;
    const r2 = Math.max(w, h) * 0.48;

    let leaderHead = 0;
    let flashIntensity = 0;
    let afterglow = 0;

    if (!reduced) {
      const period = 5.8;
      const tl = fract((t + 4.9) / period) * period;
      if (tl < 0.11) {
        leaderHead = Math.pow(tl / 0.11, 0.75);
        flashIntensity = 0.85 * smoothstep(0, 0.03, tl);
        afterglow = 0.35 * leaderHead;
      } else if (tl < 0.25) {
        leaderHead = 1.0;
        const dt = tl - 0.11;
        flashIntensity = Math.exp(-dt * 15.0);
        afterglow = 0.65 * Math.exp(-dt * 4.5);
      } else if (tl < 0.36) {
        leaderHead = 1.0;
        const u2 = (tl - 0.25) / 0.11;
        flashIntensity = 0.68 * Math.sin(u2 * Math.PI);
        afterglow = 0.48 + 0.22 * flashIntensity;
      } else if (tl < 1.30) {
        leaderHead = 1.0;
        const dt = tl - 0.36;
        afterglow = 0.48 * Math.exp(-dt * 4.4);
      }
    }

    const cloudBoost = flashIntensity * 0.20 + afterglow * 0.08;
    fillRadialGlow(ctx, baseCx, baseCy, r1 * (1 + cloudBoost * 0.35), [
      [0, `rgba(139,92,246,${(0.26 + cloudBoost).toFixed(3)})`],
      [0.50, `rgba(56,189,248,${(0.09 + cloudBoost * 0.55).toFixed(3)})`],
      [1, "rgba(0,0,0,0)"]
    ]);
    fillRadialGlow(ctx, w * 0.88, h * 0.08, r2, [
      [0, "rgba(9,5,20,0.74)"],
      [1, "rgba(9,5,20,0)"]
    ]);

    strokeBoltSubpath(ctx, m, 0, 1);
    ctx.strokeStyle = `rgba(167,139,250,${(0.045 + afterglow * 0.14 + flashIntensity * 0.16).toFixed(3)})`;
    ctx.lineWidth = m.s(11);
    ctx.stroke();

    strokeBoltSubpath(ctx, m, 0, 1);
    ctx.strokeStyle = `rgba(196,181,253,${(0.08 + afterglow * 0.20 + flashIntensity * 0.24).toFixed(3)})`;
    ctx.lineWidth = m.s(4.2);
    ctx.stroke();

    const baseGrad = ctx.createLinearGradient(m.x(242), m.y(20), m.x(210), m.y(154));
    baseGrad.addColorStop(0, "rgba(224,231,255,0.06)");
    baseGrad.addColorStop(0.24, `rgba(245,243,255,${(0.32 + afterglow * 0.32).toFixed(3)})`);
    baseGrad.addColorStop(0.74, `rgba(167,139,250,${(0.20 + afterglow * 0.25).toFixed(3)})`);
    baseGrad.addColorStop(1, "rgba(56,189,248,0)");
    strokeBoltSubpath(ctx, m, 0, 1);
    ctx.strokeStyle = baseGrad;
    ctx.lineWidth = m.s(1.45);
    ctx.stroke();

    if (flashIntensity > 0.01 && leaderHead > 0.01) {
      strokeBoltSubpath(ctx, m, 0, leaderHead);
      ctx.strokeStyle = `rgba(224,231,255,${(0.34 * flashIntensity).toFixed(3)})`;
      ctx.lineWidth = m.s(6.5);
      ctx.stroke();

      strokeBoltSubpath(ctx, m, 0, leaderHead);
      ctx.strokeStyle = `rgba(255,255,255,${(0.95 * flashIntensity).toFixed(3)})`;
      ctx.lineWidth = m.s(2.1);
      ctx.stroke();

      if (leaderHead < 0.99) {
        const [hx, hy] = sampleBolt(leaderHead);
        const sg = ctx.createRadialGradient(m.x(hx), m.y(hy), 0, m.x(hx), m.y(hy), m.s(26));
        sg.addColorStop(0, `rgba(255,255,255,${(0.75 * flashIntensity).toFixed(3)})`);
        sg.addColorStop(0.4, `rgba(196,181,253,${(0.32 * flashIntensity).toFixed(3)})`);
        sg.addColorStop(1, "rgba(167,139,250,0)");
        ctx.fillStyle = sg;
        ctx.beginPath();
        ctx.arc(m.x(hx), m.y(hy), m.s(26), 0, Math.PI * 2);
        ctx.fill();
      }
    }
  }

  // =========================================================================
  // 4. SUNNY VIBES (Option C: Solar Corona Wheel)
  // =========================================================================
  function renderSunnyDay(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 148, 0, 180, 180, "slice", "mid")
      : createMapper(w, h, 0, 0, 320, 180, "slice", "max");
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.76, isSquare ? h * 0.5 : h * 0.38, Math.max(w, h) * 0.64, [
      [0, "rgba(253,230,138,0.40)"],
      [0.30, "rgba(251,191,36,0.22)"],
      [0.65, "rgba(251,146,60,0.09)"],
      [1, "rgba(251,146,60,0)"]
    ]);
    const sx = m.x(238), sy = m.y(66);
    const rayLen = m.s(165);
    const count = 7;
    const baseRot = (reduced ? 0.3 : t) * (Math.PI * 2 / 84);
    for (let i = 0; i < count; i++) {
      const ang = baseRot + (i / count) * Math.PI * 2;
      const halfSpread = 0.135;
      const fanDir = Math.cos(ang - 2.45);
      const sectorWeight = 0.28 + 0.72 * clamp01((fanDir + 0.55) / 1.55);
      const alpha = 0.26 * sectorWeight;
      const g = ctx.createRadialGradient(sx, sy, m.s(10), sx, sy, rayLen);
      g.addColorStop(0, `rgba(254,240,138,${(alpha * 0.58).toFixed(3)})`);
      g.addColorStop(0.45, `rgba(251,191,36,${(alpha * 0.28).toFixed(3)})`);
      g.addColorStop(1, "rgba(251,146,60,0)");
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.moveTo(sx, sy);
      ctx.lineTo(sx + Math.cos(ang - halfSpread) * rayLen, sy + Math.sin(ang - halfSpread) * rayLen);
      ctx.lineTo(sx + Math.cos(ang + halfSpread) * rayLen, sy + Math.sin(ang + halfSpread) * rayLen);
      ctx.closePath();
      ctx.fill();
    }
    ctx.fillStyle = "rgba(254,240,138,0.22)";
    ctx.beginPath(); ctx.arc(sx, sy, m.s(18), 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = "rgba(253,230,138,0.38)";
    ctx.beginPath(); ctx.arc(sx, sy, m.s(10), 0, Math.PI * 2); ctx.fill();
  }

  // =========================================================================
  // 5. DRIVE MIX (Option C: Horizon Cruise & Aurora)
  // =========================================================================
  function renderDrive(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 190, 10, 210, 210, "slice", "mid")
      : createMapper(w, h, 0, 0, 400, 220, "stretch", "mid");
    const lw = Math.max(1.0, (isSquare ? m.s(1) : w / 400));
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.48, Math.max(w, h) * 0.55, [
      [0, "rgba(0,255,157,0.14)"],
      [0.50, "rgba(255,0,255,0.08)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const effT = reduced ? 0.5 : t;
    const hx = 225 + 150 * (0.5 + 0.5 * Math.sin(effT * 0.52));
    const hg = ctx.createRadialGradient(m.x(hx), m.y(125), 0, m.x(hx), m.y(125), m.sw(95));
    hg.addColorStop(0, "rgba(0,255,157,0.16)");
    hg.addColorStop(0.55, "rgba(255,0,255,0.08)");
    hg.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = hg;
    ctx.fillRect(0, 0, w, h);

    ctx.strokeStyle = "rgba(51,255,176,0.18)";
    ctx.lineWidth = lw;
    ctx.beginPath();
    ctx.moveTo(m.x(180), m.y(125)); ctx.lineTo(m.x(410), m.y(125));
    for (const bx of [195, 265, 345, 420]) {
      ctx.moveTo(m.x(295), m.y(125));
      ctx.lineTo(m.x(bx), m.y(220));
    }
    ctx.stroke();

    for (let i = 0; i < 6; i++) {
      const u = fract(i / 6 + effT * 0.16);
      const depth = Math.pow(u, 2.2);
      const y = 125 + 95 * depth;
      const leftX = 295 + (195 - 295) * depth;
      const rightX = 295 + (420 - 295) * depth;
      const alpha = 0.22 * smoothstep(0.0, 0.25, u) * (1 - smoothstep(0.88, 1.0, u));
      if (alpha > 0.005) {
        ctx.strokeStyle = `rgba(51,255,176,${alpha.toFixed(3)})`;
        ctx.lineWidth = lw;
        ctx.beginPath();
        ctx.moveTo(m.x(leftX), m.y(y));
        ctx.lineTo(m.x(rightX), m.y(y));
        ctx.stroke();
      }
    }
    const pulse = 0.16 + 0.08 * Math.sin(effT * 0.9);
    const lg = ctx.createLinearGradient(m.x(180), 0, m.x(410), 0);
    lg.addColorStop(0, "rgba(51,255,176,0)");
    lg.addColorStop(0.45, `rgba(51,255,176,${pulse.toFixed(3)})`);
    lg.addColorStop(0.75, `rgba(244,114,244,${(pulse * 0.85).toFixed(3)})`);
    lg.addColorStop(1, "rgba(244,114,244,0)");
    ctx.strokeStyle = lg;
    ctx.lineWidth = lw * 1.4;
    ctx.beginPath();
    ctx.moveTo(m.x(180), m.y(125)); ctx.lineTo(m.x(410), m.y(125));
    ctx.stroke();
  }

  // =========================================================================
  // 6. LATE NIGHT (Option C: Nocturnal Silk Ribbons)
  // =========================================================================
  function lateNightWaveY(x, t, speed, ampScale, phaseOffset) {
    const u = (x - 24) / (232 - 24);
    const env = Math.sin(clamp01(u) * Math.PI);
    const w1 = Math.sin(u * Math.PI * 2.35 - t * speed + phaseOffset) * 23;
    const w2 = Math.sin(u * Math.PI * 4.1 - t * speed * 1.42 + phaseOffset * 1.6) * 8.5;
    return 104 + (w1 + w2) * (0.35 + 0.65 * env) * ampScale;
  }

  function renderLateNight(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.48, Math.max(w, h) * 0.58, [
      [0, "rgba(168,85,247,0.28)"],
      [0.52, "rgba(56,189,248,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 36, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    ctx.strokeStyle = "rgba(216,180,254,0.12)";
    ctx.lineWidth = Math.max(0.7, m.s(0.9));
    ctx.beginPath();
    ctx.moveTo(m.x(48), m.y(106)); ctx.lineTo(m.x(226), m.y(106));
    ctx.stroke();

    const effT = reduced ? 0.65 : t;
    const waveGrad = (aM) => {
      const g = ctx.createLinearGradient(m.x(24), 0, m.x(232), 0);
      g.addColorStop(0, "rgba(192,132,252,0)");
      g.addColorStop(0.30, `rgba(216,180,254,${(0.68 * aM).toFixed(3)})`);
      g.addColorStop(0.76, `rgba(125,211,252,${(0.58 * aM).toFixed(3)})`);
      g.addColorStop(1, `rgba(56,189,248,${(0.14 * aM).toFixed(3)})`);
      return g;
    };
    const trace = (x0, x1, fn) => {
      ctx.beginPath();
      for (let i = 0; i <= 60; i++) {
        const x = x0 + (x1 - x0) * (i / 60);
        const y = fn(x);
        if (i === 0) ctx.moveTo(m.x(x), m.y(y)); else ctx.lineTo(m.x(x), m.y(y));
      }
    };
    const ribbons = [
      { spd: 0.58, amp: 1.0, ph: 0.0, dy: 0, w: 1.5, a: 0.92, halo: true },
      { spd: 0.44, amp: 0.72, ph: 1.15, dy: 9, w: 1.0, a: 0.44, halo: false },
      { spd: 0.34, amp: 0.54, ph: 2.35, dy: -8, w: 0.85, a: 0.28, halo: false }
    ];
    for (const rb of ribbons) {
      const fn = (x) => lateNightWaveY(x, effT, rb.spd, rb.amp, rb.ph) + rb.dy;
      if (rb.halo) {
        trace(24, 232, fn);
        ctx.strokeStyle = "rgba(192,132,252,0.11)";
        ctx.lineWidth = m.s(9);
        ctx.lineCap = "round";
        ctx.stroke();
      }
      trace(28, 232, fn);
      ctx.strokeStyle = waveGrad(rb.a);
      ctx.lineWidth = m.s(rb.w);
      ctx.lineCap = "round";
      ctx.stroke();
    }
    const stars = [
      { cx: 116, cy: 56, r: 1.4, c: "233,213,255", a: 0.48, f: 0.73, p: 0.4 },
      { cx: 176, cy: 46, r: 1.8, c: "186,230,253", a: 0.54, f: 0.57, p: 2.1 },
      { cx: 204, cy: 138, r: 1.3, c: "216,180,254", a: 0.38, f: 0.89, p: 4.3 }
    ];
    for (const s of stars) {
      const tw = reduced ? 1 : (0.75 + 0.25 * Math.sin(effT * s.f + s.p));
      ctx.fillStyle = `rgba(${s.c},${(s.a * tw).toFixed(3)})`;
      ctx.beginPath(); ctx.arc(m.x(s.cx), m.y(s.cy), m.s(s.r), 0, Math.PI * 2); ctx.fill();
    }
    if (!reduced) {
      for (const d of [
        { x: 96, ph: 0.1, spd: 6.5, r: 1.1 },
        { x: 148, ph: 0.4, spd: 5.5, r: 1.3 },
        { x: 192, ph: 0.7, spd: 7.0, r: 1.0 },
        { x: 214, ph: 0.9, spd: 5.8, r: 1.2 }
      ]) {
        const u = fract(d.ph + effT * d.spd / 150);
        const y = 165 - u * 130;
        const x = d.x + Math.sin(effT * 0.45 + d.ph * 8) * 5;
        ctx.fillStyle = `rgba(216,180,254,${(0.34 * Math.sin(u * Math.PI)).toFixed(3)})`;
        ctx.beginPath(); ctx.arc(m.x(x), m.y(y), m.s(d.r), 0, Math.PI * 2); ctx.fill();
      }
    }
  }

  // =========================================================================
  // 7. FORGOTTEN GEMS (Option A: Velvet Turntable Sheen)
  // =========================================================================
  function renderForgottenGems(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.84, isSquare ? h * 0.5 : h * 0.32, Math.max(w, h) * 0.64, [
      [0, "rgba(255,209,102,0.22)"],
      [1, "rgba(255,209,102,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 126, -10, 192, 192, "meet", "mid")
      : createMapper(w, h, 0, 0, 260, 260, "meet", "max");
    const cx = m.x(222), cy = m.y(86);
    const grooves = [
      { r: 24, a: 0.26, sw: 1.2 }, { r: 40, a: 0.20, sw: 1.0 },
      { r: 56, a: 0.16, sw: 1.0 }, { r: 72, a: 0.12, sw: 0.9 }, { r: 88, a: 0.08, sw: 0.9 }
    ];
    if (!reduced) {
      const outerR = m.s(94), innerR = m.s(11), angle = t * (Math.PI * 2 / 14);
      ctx.save();
      ctx.beginPath();
      ctx.arc(cx, cy, outerR, 0, Math.PI * 2);
      ctx.arc(cx, cy, innerR, 0, Math.PI * 2, true);
      ctx.clip();
      for (let k = 0; k < 2; k++) {
        const a0 = angle + k * Math.PI;
        for (let i = 0; i < 12; i++) {
          const f = (i + 0.5) / 12;
          const bell = Math.pow(Math.sin(f * Math.PI), 2.2);
          const sA = a0 - 0.42 + 0.84 * (i / 12);
          const eA = a0 - 0.42 + 0.84 * ((i + 1) / 12) + 0.005;
          const g = ctx.createRadialGradient(cx, cy, innerR, cx, cy, outerR);
          g.addColorStop(0, `rgba(255,232,163,${(0.11 * bell).toFixed(4)})`);
          g.addColorStop(0.55, `rgba(255,209,102,${(0.15 * bell).toFixed(4)})`);
          g.addColorStop(1, "rgba(255,209,102,0)");
          ctx.fillStyle = g;
          ctx.beginPath(); ctx.moveTo(cx, cy); ctx.arc(cx, cy, outerR, sA, eA); ctx.closePath(); ctx.fill();
        }
      }
      ctx.restore();
    }
    for (const g of grooves) {
      ctx.strokeStyle = `rgba(255,209,102,${g.a})`;
      ctx.lineWidth = Math.max(0.75, m.s(g.sw));
      ctx.beginPath(); ctx.arc(cx, cy, m.s(g.r), 0, Math.PI * 2); ctx.stroke();
    }
    if (!reduced) {
      const axis = t * (Math.PI * 2 / 14);
      for (const g of grooves) {
        for (let k = 0; k < 2; k++) {
          const a = axis + k * Math.PI;
          ctx.strokeStyle = `rgba(255,232,163,${(g.a * 0.95).toFixed(3)})`;
          ctx.lineWidth = Math.max(0.8, m.s(g.sw + 0.15));
          ctx.lineCap = "round";
          ctx.beginPath(); ctx.arc(cx, cy, m.s(g.r), a - 0.24, a + 0.24); ctx.stroke();
        }
      }
    }
    ctx.fillStyle = "rgba(255,209,102,0.22)";
    ctx.strokeStyle = "rgba(255,209,102,0.35)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(10), 0, Math.PI * 2); ctx.fill(); ctx.stroke();
    ctx.fillStyle = "#1c1028";
    ctx.beginPath(); ctx.arc(cx, cy, m.s(2.8), 0, Math.PI * 2); ctx.fill();
  }

  // =========================================================================
  // 8. 80S WAVE (Option B: Prismatic Foil Sweep upgraded to makeSeamlessFoilFill)
  // =========================================================================
  function renderDecade80s(ctx, w, h, isSquare, t, reduced) {
    const wash = ctx.createLinearGradient(0, 0, w, h);
    wash.addColorStop(0, "rgba(255,0,255,0.22)");
    wash.addColorStop(1, "rgba(34,211,238,0.16)");
    ctx.fillStyle = wash;
    ctx.fillRect(0, 0, w, h);

    const m = isSquare
      ? createMapper(w, h, 0, 0, 260, 260, "slice", "mid")
      : createMapper(w, h, 0, 0, 260, 260, "meet", "max");
    ctx.strokeStyle = "rgba(34,211,238,0.22)";
    ctx.lineWidth = Math.max(0.85, m.s(1));
    for (const y of [196, 216, 238]) {
      ctx.beginPath(); ctx.moveTo(m.x(0), m.y(y)); ctx.lineTo(m.x(260), m.y(y)); ctx.stroke();
    }

    const baseA = isSquare ? 0.22 : 0.20;
    const fillStyle = reduced
      ? `rgba(244,114,244,${baseA})`
      : makeSeamlessFoilFill(ctx, w, h, [244, 114, 244], baseA, [186, 230, 253], 0.48 - baseA, t, 8.5);
    drawDecadeText(ctx, w, h, isSquare, "80s", fillStyle);
  }

  // =========================================================================
  // 9. MORNING LIFT (Option B: Dawn Halo Arc)
  // =========================================================================
  const MORNING_BARS = [
    { x: 42, y: 114, bw: 178, bh: 1.2, a: 1.0, ph: 0.0 },
    { x: 86, y: 128, bw: 130, bh: 1.1, a: 0.78, ph: 1.1 },
    { x: 112, y: 142, bw: 92, bh: 1.0, a: 0.52, ph: 2.3 },
    { x: 134, y: 156, bw: 54, bh: 0.9, a: 0.32, ph: 3.4 }
  ];

  function renderMorning(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.80, isSquare ? h * 0.5 : h * 0.62, Math.max(w, h) * 0.58, [
      [0, "rgba(251,146,60,0.28)"],
      [0.48, "rgba(253,164,175,0.12)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 52, 14, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    const alphaBoost = reduced ? 0 : 0.03 * Math.sin(t * 0.7);
    const g = ctx.createLinearGradient(0, m.y(72), 0, m.y(114));
    g.addColorStop(0, `rgba(253,230,138,${(0.38 + alphaBoost).toFixed(3)})`);
    g.addColorStop(1, `rgba(253,164,175,${(0.08 + alphaBoost * 0.35).toFixed(3)})`);
    ctx.fillStyle = g;
    ctx.beginPath();
    ctx.arc(m.x(152), m.y(114), m.s(42), Math.PI, 0, false);
    ctx.closePath();
    ctx.fill();

    ctx.strokeStyle = `rgba(253,164,175,${(0.24 + alphaBoost * 0.4).toFixed(3)})`;
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.beginPath();
    ctx.arc(m.x(152), m.y(114), m.s(56), Math.PI, 0, false);
    ctx.stroke();

    if (!reduced) {
      for (let i = 0; i < 2; i++) {
        const u = fract(t / 5.4 + i * 0.5);
        const r = 42 + 44 * Math.pow(u, 0.75);
        const a = 0.28 * smoothstep(0, 0.14, u) * Math.pow(1 - u, 1.8);
        if (a > 0.004) {
          ctx.strokeStyle = `rgba(254,215,170,${a.toFixed(3)})`;
          ctx.lineWidth = Math.max(0.7, m.s(1.0));
          ctx.beginPath();
          ctx.arc(m.x(152), m.y(114), m.s(r), Math.PI, 0, false);
          ctx.stroke();
        }
      }
    }

    const shimmerT = reduced ? null : t * 0.45;
    for (const b of MORNING_BARS) {
      const bg = ctx.createLinearGradient(m.x(b.x), 0, m.x(b.x + b.bw), 0);
      if (shimmerT === null) {
        bg.addColorStop(0, "rgba(253,164,175,0)");
        bg.addColorStop(0.5, `rgba(254,215,170,${(0.46 * b.a).toFixed(3)})`);
        bg.addColorStop(1, `rgba(253,164,175,${(0.08 * b.a).toFixed(3)})`);
      } else {
        const c = 0.25 + 0.50 * (0.5 + 0.5 * Math.sin(shimmerT * 0.9 - b.ph));
        const p0 = clamp01(c - 0.24), p1 = clamp01(c), p2 = clamp01(c + 0.24);
        bg.addColorStop(0, "rgba(253,164,175,0)");
        if (p0 > 0) bg.addColorStop(p0, `rgba(254,215,170,${(0.28 * b.a).toFixed(3)})`);
        bg.addColorStop(p1, `rgba(254,240,138,${(0.68 * b.a).toFixed(3)})`);
        if (p2 < 1) bg.addColorStop(p2, `rgba(254,215,170,${(0.24 * b.a).toFixed(3)})`);
        bg.addColorStop(1, `rgba(253,164,175,${(0.06 * b.a).toFixed(3)})`);
      }
      ctx.fillStyle = bg;
      ctx.beginPath();
      roundRectPath(ctx, m.x(b.x), m.y(b.y), m.s(b.bw), Math.max(1, m.s(b.bh)), m.s(0.6));
      ctx.fill();
    }
  }

  // =========================================================================
  // 10. DEEP FOCUS (Option C: Astrolabe Vernier Rings)
  // =========================================================================
  const FOCUS_DOTS = [
    [102, 52], [126, 52], [174, 52], [198, 52],
    [102, 76], [198, 76], [102, 124], [198, 124],
    [102, 148], [126, 148], [174, 148], [198, 148]
  ];
  const FOCUS_TICKS = [
    [150, 38, 150, 46],
    [204, 100, 212, 100],
    [150, 154, 150, 162],
    [88, 100, 96, 100]
  ];

  function renderFocus(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.50, Math.max(w, h) * 0.56, [
      [0, "rgba(45,212,191,0.24)"],
      [0.55, "rgba(56,189,248,0.08)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 50, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const cx = m.x(150), cy = m.y(100);

    for (const [dx, dy] of FOCUS_DOTS) {
      const a = reduced ? 0.18 : 0.14 + 0.22 * (0.5 + 0.5 * Math.sin((dx + dy) * 0.04 - t * 0.9));
      ctx.fillStyle = `rgba(94,234,212,${a.toFixed(3)})`;
      ctx.beginPath(); ctx.arc(m.x(dx), m.y(dy), m.s(1.1), 0, Math.PI * 2); ctx.fill();
    }

    ctx.strokeStyle = "rgba(94,234,212,0.22)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(48), 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(94,234,212,0.36)";
    ctx.lineWidth = Math.max(0.8, m.s(1.1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(26), 0, Math.PI * 2); ctx.stroke();

    ctx.lineCap = "round";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.strokeStyle = "rgba(94,234,212,0.34)";
    for (const [x1, y1, x2, y2] of FOCUS_TICKS) {
      ctx.beginPath(); ctx.moveTo(m.x(x1), m.y(y1)); ctx.lineTo(m.x(x2), m.y(y2)); ctx.stroke();
    }

    ctx.fillStyle = "rgba(94,234,212,0.74)";
    ctx.beginPath(); ctx.arc(cx, cy, m.s(4.2), 0, Math.PI * 2); ctx.fill();

    if (!reduced) {
      const aOut = t * (Math.PI * 2 / 24);
      const aIn = -t * (Math.PI * 2 / 34);
      ctx.lineCap = "round";
      for (let k = 0; k < 2; k++) {
        ctx.strokeStyle = "rgba(94,234,212,0.56)";
        ctx.lineWidth = Math.max(0.9, m.s(1.35));
        ctx.beginPath(); ctx.arc(cx, cy, m.s(48), aOut + k * Math.PI, aOut + k * Math.PI + 0.65); ctx.stroke();
        ctx.strokeStyle = "rgba(153,246,228,0.62)";
        ctx.lineWidth = Math.max(0.9, m.s(1.4));
        ctx.beginPath(); ctx.arc(cx, cy, m.s(26), aIn + k * Math.PI, aIn + k * Math.PI + 0.85); ctx.stroke();
      }
    }
  }

  // =========================================================================
  // 11. EVENING UNWIND (Option C: Dusk Veil & Starlight)
  // =========================================================================
  const CRESCENT_PATH = typeof Path2D !== "undefined"
    ? new Path2D("M312 62 A24 24 0 1 0 338 94 A19 19 0 1 1 312 62 Z")
    : null;
  const EVENING_BANDS = [
    { x: 210, y: 150, bw: 170, a: 1.0, ph: 0.0 },
    { x: 242, y: 164, bw: 138, a: 0.72, ph: 1.5 },
    { x: 276, y: 178, bw: 104, a: 0.48, ph: 2.9 }
  ];
  const EVENING_STARS = [
    { cx: 268, cy: 54, r: 1.4, a: 0.45, f: 0.71, p: 0.2 },
    { cx: 352, cy: 118, r: 1.2, a: 0.35, f: 0.53, p: 1.9 },
    { cx: 284, cy: 126, r: 1.1, a: 0.30, f: 0.89, p: 3.7 }
  ];

  function drawCrescentMoon(ctx, m, alpha) {
    if (!CRESCENT_PATH) return;
    ctx.save();
    ctx.translate(m.x(0), m.y(0));
    ctx.scale(m.sx, m.sy);
    ctx.fillStyle = `rgba(254,215,170,${alpha.toFixed(3)})`;
    ctx.fill(CRESCENT_PATH);
    ctx.restore();
  }

  function renderEveningUnwind(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 210, 0, 200, 200, "slice", "mid")
      : createMapper(w, h, 0, 0, 400, 200, "slice", "max");
    const drift = reduced ? 0 : Math.sin(t * 0.35) * w * 0.04;
    fillRadialGlow(ctx, (isSquare ? w * 0.5 : w * 0.78) + drift, isSquare ? h * 0.5 : h * 0.46, Math.max(w, h) * 0.58, [
      [0, "rgba(249,115,22,0.24)"],
      [0.48, "rgba(232,121,249,0.09)"],
      [1, "rgba(0,0,0,0)"]
    ]);

    drawCrescentMoon(ctx, m, reduced ? 0.28 : 0.28 + 0.05 * Math.sin(t * 0.42));

    for (const s of EVENING_STARS) {
      const tw = reduced ? 1 : 0.55 + 0.45 * Math.sin(t * s.f * 1.1 + s.p);
      ctx.fillStyle = `rgba(253,230,138,${(s.a * tw).toFixed(3)})`;
      ctx.beginPath(); ctx.arc(m.x(s.cx), m.y(s.cy), m.s(s.r), 0, Math.PI * 2); ctx.fill();
    }

    if (reduced) {
      drawStar4(ctx, m, 250, 90.8, 4.8, 1.4, "253,230,138", 0.38);
    } else {
      const bloom = 0.5 + 0.5 * Math.sin(t * 0.82);
      const sg = ctx.createRadialGradient(m.x(250), m.y(90.8), 0, m.x(250), m.y(90.8), m.s(15));
      sg.addColorStop(0, `rgba(253,230,138,${(0.22 * bloom).toFixed(3)})`);
      sg.addColorStop(1, "rgba(253,230,138,0)");
      ctx.fillStyle = sg;
      ctx.beginPath(); ctx.arc(m.x(250), m.y(90.8), m.s(15), 0, Math.PI * 2); ctx.fill();
      drawStar4(ctx, m, 250, 90.8, 4.8 + 1.0 * bloom, 1.4, "253,230,138", 0.34 + 0.24 * bloom);
    }

    for (const b of EVENING_BANDS) {
      const g = ctx.createLinearGradient(m.x(b.x), 0, m.x(b.x + b.bw), 0);
      if (reduced) {
        g.addColorStop(0, "rgba(253,186,116,0)");
        g.addColorStop(0.55, `rgba(253,186,116,${(0.22 * b.a).toFixed(3)})`);
        g.addColorStop(1, `rgba(244,114,182,${(0.06 * b.a).toFixed(3)})`);
      } else {
        const c = 0.2 + 0.6 * (0.5 + 0.5 * Math.sin(t * 0.75 - b.ph));
        const p0 = clamp01(c - 0.25), p1 = clamp01(c), p2 = clamp01(c + 0.25);
        g.addColorStop(0, "rgba(253,186,116,0)");
        if (p0 > 0) g.addColorStop(p0, `rgba(253,186,116,${(0.14 * b.a).toFixed(3)})`);
        g.addColorStop(p1, `rgba(254,235,190,${(0.42 * b.a).toFixed(3)})`);
        if (p2 < 1) g.addColorStop(p2, `rgba(244,114,182,${(0.12 * b.a).toFixed(3)})`);
        g.addColorStop(1, `rgba(244,114,182,${(0.04 * b.a).toFixed(3)})`);
      }
      ctx.fillStyle = g;
      ctx.beginPath();
      roundRectPath(ctx, m.x(b.x), m.y(b.y), m.s(b.bw), Math.max(1, m.s(1.2)), m.s(1));
      ctx.fill();
    }
  }

  // =========================================================================
  // 12. DINNER GROOVE (Option B: Table Glass Reflections)
  // =========================================================================
  const CANDLES = [
    { x: 108, y: 88, w: 10, h: 66, r: 5, warm: false, a: 1.0, ph: 0.2 },
    { x: 128, y: 62, w: 12, h: 92, r: 6, warm: true, a: 1.0, ph: 1.5, dot: [134, 78, 2.0, 0.62] },
    { x: 150, y: 48, w: 14, h: 106, r: 7, warm: true, a: 1.0, ph: 2.7, dot: [157, 64, 2.4, 0.76] },
    { x: 174, y: 72, w: 11, h: 82, r: 5.5, warm: false, a: 1.0, ph: 4.1, dot: [179.5, 86, 1.6, 0.55] },
    { x: 194, y: 98, w: 9, h: 56, r: 4.5, warm: false, a: 0.75, ph: 5.3 }
  ];

  function renderDinnerGroove(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.80, isSquare ? h * 0.5 : h * 0.58, Math.max(w, h) * 0.58, [
      [0, "rgba(245,158,11,0.28)"],
      [0.52, "rgba(251,113,133,0.11)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 54, 2, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    for (const c of CANDLES) {
      const g = ctx.createLinearGradient(0, m.y(c.y + c.h), 0, m.y(c.y));
      if (c.warm) {
        g.addColorStop(0, `rgba(251,146,60,${(0.04 * c.a).toFixed(3)})`);
        g.addColorStop(0.30, `rgba(253,230,138,${(0.36 * c.a).toFixed(3)})`);
        g.addColorStop(0.75, `rgba(251,191,36,${(0.14 * c.a).toFixed(3)})`);
        g.addColorStop(1, "rgba(251,191,36,0)");
      } else {
        g.addColorStop(0, `rgba(245,158,11,${(0.02 * c.a).toFixed(3)})`);
        g.addColorStop(0.26, `rgba(251,191,36,${(0.28 * c.a).toFixed(3)})`);
        g.addColorStop(0.72, `rgba(253,164,175,${(0.14 * c.a).toFixed(3)})`);
        g.addColorStop(1, "rgba(253,164,175,0)");
      }
      ctx.fillStyle = g;
      ctx.beginPath();
      roundRectPath(ctx, m.x(c.x), m.y(c.y), m.s(c.w), m.s(c.h), m.s(c.r));
      ctx.fill();

      if (!reduced) {
        const up = fract(t * 0.16 + c.ph / 6);
        const sy = c.y + c.h * (1 - up);
        const env = Math.sin(up * Math.PI);
        const sg = ctx.createRadialGradient(m.x(c.x + c.w * 0.5), m.y(sy), 0, m.x(c.x + c.w * 0.5), m.y(sy), m.s(c.w * 1.4));
        sg.addColorStop(0, `rgba(254,243,199,${(0.26 * env).toFixed(3)})`);
        sg.addColorStop(1, "rgba(254,243,199,0)");
        ctx.save();
        ctx.beginPath();
        roundRectPath(ctx, m.x(c.x), m.y(c.y), m.s(c.w), m.s(c.h), m.s(c.r));
        ctx.clip();
        ctx.fillStyle = sg;
        ctx.fillRect(m.x(c.x - 4), m.y(c.y - 4), m.s(c.w + 8), m.s(c.h + 8));
        ctx.restore();
      }
      if (c.dot) {
        const [dx, dy, dr, da] = c.dot;
        const br = reduced ? 1 : (0.86 + 0.22 * Math.sin(t * 1.15 + c.ph));
        const halo = ctx.createRadialGradient(m.x(dx), m.y(dy), 0, m.x(dx), m.y(dy), m.s(dr * 4.5));
        halo.addColorStop(0, `rgba(254,243,199,${(0.22 * br).toFixed(3)})`);
        halo.addColorStop(1, "rgba(254,243,199,0)");
        ctx.fillStyle = halo;
        ctx.beginPath(); ctx.arc(m.x(dx), m.y(dy), m.s(dr * 4.5), 0, Math.PI * 2); ctx.fill();

        ctx.fillStyle = `rgba(254,243,199,${Math.min(1, da * br).toFixed(3)})`;
        ctx.beginPath(); ctx.arc(m.x(dx), m.y(dy), m.s(dr), 0, Math.PI * 2); ctx.fill();
      }
    }

    if (!reduced) {
      for (const c of CANDLES) {
        const waveShift = Math.sin(t * 1.2 + c.ph) * 2.5;
        const rg = ctx.createLinearGradient(0, m.y(157), 0, m.y(182));
        rg.addColorStop(0, `rgba(253,230,138,${(0.18 * c.a).toFixed(3)})`);
        rg.addColorStop(1, "rgba(251,191,36,0)");
        ctx.fillStyle = rg;
        ctx.beginPath();
        roundRectPath(ctx, m.x(c.x + waveShift * 0.4), m.y(157), m.s(c.w), m.s(22), m.s(3));
        ctx.fill();
      }
      for (let i = 0; i < 3; i++) {
        const ry = 161 + i * 7;
        const shift = Math.sin(t * (1.1 - i * 0.18) + i * 1.8) * 14;
        const lg = ctx.createLinearGradient(m.x(106 + shift), 0, m.x(198 + shift), 0);
        lg.addColorStop(0, "rgba(254,243,199,0)");
        lg.addColorStop(0.5, `rgba(254,243,199,${(0.24 - i * 0.06).toFixed(3)})`);
        lg.addColorStop(1, "rgba(254,243,199,0)");
        ctx.strokeStyle = lg;
        ctx.lineWidth = Math.max(0.7, m.s(0.9));
        ctx.beginPath(); ctx.moveTo(m.x(106 + shift), m.y(ry)); ctx.lineTo(m.x(198 + shift), m.y(ry)); ctx.stroke();
      }
    }

    ctx.strokeStyle = "rgba(251,191,36,0.24)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.lineCap = "round";
    ctx.beginPath(); ctx.moveTo(m.x(86), m.y(156)); ctx.lineTo(m.x(218), m.y(156)); ctx.stroke();
  }

  // =========================================================================
  // 13. WEEKEND WARMUP (Option A: Staggered Starlight Glint)
  // =========================================================================
  const FN_STARS = [
    { cx: 318, cy: 87, rOut: 11.0, rIn: 2.8, c: "245,208,254", a: 0.62, f: 0.82, p: 0.3 },
    { cx: 276, cy: 119, rOut: 7.0, rIn: 1.8, c: "51,255,176", a: 0.46, f: 0.67, p: 2.1 },
    { cx: 352, cy: 130, rOut: 6.0, rIn: 1.6, c: "244,114,244", a: 0.52, f: 0.95, p: 3.9 },
    { cx: 286, cy: 62.1, rOut: 4.1, rIn: 1.1, c: "125,211,252", a: 0.44, f: 0.74, p: 5.2 }
  ];
  const FN_DOTS = [
    { cx: 338, cy: 60, r: 1.4, c: "255,255,255", a: 0.45, p: 0.5 },
    { cx: 308, cy: 142, r: 1.3, c: "245,208,254", a: 0.38, p: 2.4 },
    { cx: 252, cy: 86, r: 1.2, c: "244,114,244", a: 0.34, p: 4.1 }
  ];

  function renderFridayNight(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 216, 0, 184, 184, "slice", "mid")
      : createMapper(w, h, 0, 0, 400, 184, "slice", "max");
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.84, isSquare ? h * 0.5 : h * 0.32, Math.max(w, h) * 0.60, [
      [0, "rgba(244,114,244,0.30)"],
      [0.52, "rgba(56,189,248,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);

    if (reduced) {
      for (const s of FN_STARS) drawStar4(ctx, m, s.cx, s.cy, s.rOut, s.rIn, s.c, s.a);
      for (const d of FN_DOTS) {
        ctx.fillStyle = `rgba(${d.c},${d.a})`;
        ctx.beginPath(); ctx.arc(m.x(d.cx), m.y(d.cy), m.s(d.r), 0, Math.PI * 2); ctx.fill();
      }
      return;
    }

    for (const s of FN_STARS) {
      const glint = Math.pow(0.5 + 0.5 * Math.sin(t * s.f + s.p), 2.2);
      const halo = ctx.createRadialGradient(m.x(s.cx), m.y(s.cy), 0, m.x(s.cx), m.y(s.cy), m.s(s.rOut * 2.1));
      halo.addColorStop(0, `rgba(${s.c},${(0.24 * glint).toFixed(3)})`);
      halo.addColorStop(1, `rgba(${s.c},0)`);
      ctx.fillStyle = halo;
      ctx.beginPath(); ctx.arc(m.x(s.cx), m.y(s.cy), m.s(s.rOut * 2.1), 0, Math.PI * 2); ctx.fill();
      drawStar4(ctx, m, s.cx, s.cy, s.rOut * (0.85 + 0.28 * glint), s.rIn * (0.9 + 0.12 * glint), s.c, s.a * (0.68 + 0.45 * glint));
    }
    for (const d of FN_DOTS) {
      const tw = 0.65 + 0.35 * Math.sin(t * 0.9 + d.p);
      ctx.fillStyle = `rgba(${d.c},${(d.a * tw).toFixed(3)})`;
      ctx.beginPath(); ctx.arc(m.x(d.cx), m.y(d.cy), m.s(d.r), 0, Math.PI * 2); ctx.fill();
    }
  }

  // =========================================================================
  // 14. SUNDAY MORNING COFFEE (Option A: Sunlit Motes & Slat Glow)
  // =========================================================================
  const SM_SLATS = [
    { xTop: 152, w: 26, a: 0.42, ph: 0.0 },
    { xTop: 186, w: 22, a: 0.68, ph: 0.9 },
    { xTop: 216, w: 16, a: 0.52, ph: 1.8 },
    { xTop: 252, w: 18, a: 0.34, ph: 2.7 }
  ];
  const SM_MOTES = [
    { topX: 165, p: 0.08, r: 1.8, spd: 0.042 },
    { topX: 196, p: 0.31, r: 1.4, spd: 0.036 },
    { topX: 224, p: 0.56, r: 2.1, spd: 0.046 },
    { topX: 192, p: 0.78, r: 1.3, spd: 0.038 },
    { topX: 168, p: 0.45, r: 1.5, spd: 0.032 },
    { topX: 260, p: 0.90, r: 1.4, spd: 0.040 }
  ];

  function drawSlatPoly(ctx, m, xTop, width, alpha) {
    if (alpha <= 0.004) return;
    const g = ctx.createLinearGradient(m.x(xTop + width * 0.5), m.y(0), m.x(xTop - 96), m.y(200));
    g.addColorStop(0, `rgba(254,243,199,${(0.34 * alpha).toFixed(3)})`);
    g.addColorStop(0.55, `rgba(253,186,116,${(0.14 * alpha).toFixed(3)})`);
    g.addColorStop(1, "rgba(253,186,116,0)");
    ctx.fillStyle = g;
    ctx.beginPath();
    ctx.moveTo(m.x(xTop), m.y(0));
    ctx.lineTo(m.x(xTop + width), m.y(0));
    ctx.lineTo(m.x(xTop + width - 96), m.y(200));
    ctx.lineTo(m.x(xTop - 96), m.y(200));
    ctx.closePath();
    ctx.fill();
  }

  function pointInSlat(x, y) {
    const topX = x + 0.48 * y;
    for (const s of SM_SLATS) if (topX >= s.xTop && topX <= s.xTop + s.w) return true;
    return false;
  }

  function renderSundayMorning(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.80, isSquare ? h * 0.5 : h * 0.38, Math.max(w, h) * 0.60, [
      [0, "rgba(245,158,11,0.26)"],
      [0.55, "rgba(254,215,170,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 56, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    if (reduced) {
      for (const s of SM_SLATS) drawSlatPoly(ctx, m, s.xTop, s.w, s.a);
      for (const [cx, cy, r, a] of [[142, 72, 1.8, 0.56], [174, 108, 1.4, 0.46], [122, 132, 1.2, 0.38]]) {
        ctx.fillStyle = `rgba(254,243,199,${a})`;
        ctx.beginPath(); ctx.arc(m.x(cx), m.y(cy), m.s(r), 0, Math.PI * 2); ctx.fill();
      }
      return;
    }

    for (const s of SM_SLATS) {
      const cloud = 0.78 + 0.32 * (0.5 + 0.5 * Math.sin(s.ph - t * 0.48));
      drawSlatPoly(ctx, m, s.xTop, s.w, s.a * cloud);
    }
    for (const mt of SM_MOTES) {
      const u = fract(mt.p + t * mt.spd);
      const y = 14 + u * 172;
      const x = mt.topX - 0.48 * y + Math.sin(t * 0.45 + mt.p * 12) * 7;
      const lit = pointInSlat(x, y) ? 1.0 : 0.18;
      const env = Math.pow(Math.sin(u * Math.PI), 0.7);
      const a = 0.62 * lit * env;
      if (a > 0.01) {
        const g = ctx.createRadialGradient(m.x(x), m.y(y), 0, m.x(x), m.y(y), m.s(mt.r * 2.4));
        g.addColorStop(0, `rgba(254,243,199,${a.toFixed(3)})`);
        g.addColorStop(1, "rgba(254,243,199,0)");
        ctx.fillStyle = g;
        ctx.beginPath(); ctx.arc(m.x(x), m.y(y), m.s(mt.r * 2.4), 0, Math.PI * 2); ctx.fill();
      }
    }
  }

  // =========================================================================
  // 15. FRESH ARRIVALS (Option A: Traveling Audio Wave)
  // =========================================================================
  const FA_BARS = [
    { x: 132, h: 22 }, { x: 142, h: 46 }, { x: 152, h: 14 }, { x: 162, h: 66 }, { x: 172, h: 38 },
    { x: 182, h: 74 }, { x: 192, h: 42 }, { x: 202, h: 58 }, { x: 212, h: 30 }, { x: 222, h: 18 }
  ];

  function renderFreshArrivals(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.80, isSquare ? h * 0.5 : h * 0.32, Math.max(w, h) * 0.64, [
      [0, "rgba(0,255,157,0.22)"],
      [1, "rgba(0,255,157,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 107, 17, 144, 144, "meet", "mid")
      : createMapper(w, h, 0, 0, 260, 260, "meet", "max");
    const cy = 89;

    if (reduced) {
      ctx.fillStyle = "rgba(51,255,176,0.28)";
      for (const b of FA_BARS) {
        ctx.beginPath();
        roundRectPath(ctx, m.x(b.x), m.y(cy - b.h * 0.5), m.s(4), m.s(b.h), m.s(2));
        ctx.fill();
      }
      return;
    }

    for (let i = 0; i < FA_BARS.length; i++) {
      const b = FA_BARS[i];
      const w1 = Math.sin(i * 0.68 - t * 1.45);
      const w2 = Math.sin(i * 1.25 - t * 0.92 + 1.1);
      const mod = 0.72 + 0.34 * (0.65 * w1 + 0.35 * w2);
      const bh = Math.max(10, b.h * mod);
      const alpha = 0.22 + 0.16 * clamp01(0.5 + 0.5 * w1);
      ctx.fillStyle = `rgba(51,255,176,${alpha.toFixed(3)})`;
      ctx.beginPath();
      roundRectPath(ctx, m.x(b.x), m.y(cy - bh * 0.5), m.s(4), m.s(bh), m.s(2));
      ctx.fill();
    }
  }

  // =========================================================================
  // 16. 90S MIX (Option B: Rose Foil Sweep)
  // =========================================================================
  function renderDecade90s(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 0, 0, 260, 260, "meet", "mid")
      : createMapper(w, h, 0, 0, 260, 260, "meet", "max");
    const x0 = isSquare ? 30 : 96, y0 = isSquare ? 30 : 0;
    const x1 = isSquare ? 230 : 260, y1 = isSquare ? 230 : 156;
    const baseA = isSquare ? 0.22 : 0.20;

    ctx.fillStyle = "rgba(253,164,175,0.16)";
    for (let y = y0 + 4; y < y1; y += 11) {
      for (let x = x0 + 4; x < x1; x += 11) {
        ctx.beginPath(); ctx.arc(m.x(x), m.y(y), m.s(1.15), 0, Math.PI * 2); ctx.fill();
      }
    }

    const textFill = reduced
      ? `rgba(253,164,175,${baseA})`
      : makeSeamlessFoilFill(ctx, w, h, [253, 164, 175], baseA, [255, 241, 242], 0.28, t, 7.8);
    drawDecadeText(ctx, w, h, isSquare, "90s", textFill);
  }

  // =========================================================================
  // 17. 2000S MIX (Option B: Y2K Chrome Sweep)
  // =========================================================================
  function renderDecade2000s(ctx, w, h, isSquare, t, reduced) {
    const m = isSquare
      ? createMapper(w, h, 0, 0, 260, 260, "slice", "mid")
      : createMapper(w, h, 0, 0, 260, 260, "meet", "max");
    const tri = isSquare ? [[0, 0], [260, 0], [260, 260]] : [[88, 0], [260, 0], [260, 172]];
    const baseA = isSquare ? 0.22 : 0.20;

    ctx.beginPath();
    ctx.moveTo(m.x(tri[0][0]), m.y(tri[0][1]));
    ctx.lineTo(m.x(tri[1][0]), m.y(tri[1][1]));
    ctx.lineTo(m.x(tri[2][0]), m.y(tri[2][1]));
    ctx.closePath();

    const g0 = ctx.createLinearGradient(m.x(tri[0][0]), m.y(0), m.x(260), m.y(tri[2][1]));
    g0.addColorStop(0, "rgba(56,189,248,0.24)");
    g0.addColorStop(0.52, "rgba(192,132,252,0.12)");
    g0.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = g0;
    ctx.fill();

    const textFill = reduced
      ? `rgba(125,211,252,${baseA})`
      : makeSeamlessFoilFill(ctx, w, h, [125, 211, 252], baseA, [240, 249, 255], 0.32, t, 7.8);
    drawDecadeText(ctx, w, h, isSquare, "00s", textFill);
  }

  // =========================================================================
  // 18. COMFORT ZONE / CONSERVATIVE (Option A: Smooth Phase Drift)
  // =========================================================================
  const CONS_WAVES = [
    { x0: 96, x1: 296, y0: 86, amp: 13, a: 0.34, sw: 1.3, spd: 0.78, ph: 0.0 },
    { x0: 84, x1: 308, y0: 102, amp: 13, a: 0.24, sw: 1.1, spd: 0.62, ph: 0.9 },
    { x0: 108, x1: 308, y0: 118, amp: 12, a: 0.15, sw: 1.0, spd: 0.48, ph: 1.8 }
  ];

  function renderConservative(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.80, isSquare ? h * 0.5 : h * 0.34, Math.max(w, h) * 0.62, [
      [0, "rgba(51,255,176,0.24)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 104, 4, 180, 180, "meet", "mid")
      : createMapper(w, h, 0, 0, 260, 260, "meet", "max");
    const cx = m.x(194), cy = m.y(94);

    ctx.strokeStyle = "rgba(51,255,176,0.18)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(26), 0, Math.PI * 2); ctx.stroke();

    const effT = reduced ? 0 : t;
    ctx.lineCap = "round";
    for (const wv of CONS_WAVES) {
      ctx.strokeStyle = `rgba(51,255,176,${wv.a.toFixed(3)})`;
      ctx.lineWidth = Math.max(0.75, m.s(wv.sw));
      ctx.beginPath();
      for (let i = 0; i <= 52; i++) {
        const x = wv.x0 + (wv.x1 - wv.x0) * (i / 52);
        const y = wv.y0 - Math.sin(((x - wv.x0) / (wv.x1 - wv.x0)) * Math.PI * 2 - effT * wv.spd + wv.ph) * wv.amp;
        if (i === 0) ctx.moveTo(m.x(x), m.y(y)); else ctx.lineTo(m.x(x), m.y(y));
      }
      ctx.stroke();
    }
    ctx.fillStyle = "rgba(51,255,176,0.68)";
    ctx.beginPath(); ctx.arc(cx, cy, m.s(3.5), 0, Math.PI * 2); ctx.fill();
  }

  // =========================================================================
  // 19. FRESH PICKS / BALANCED (Option C: Radar Ping & Blip Echo)
  // =========================================================================
  function renderBalanced(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.34, Math.max(w, h) * 0.62, [
      [0, "rgba(244,114,244,0.24)"],
      [0.55, "rgba(51,255,176,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 124, 14, 160, 160, "meet", "mid")
      : createMapper(w, h, 0, 0, 260, 260, "meet", "max");
    const cx = m.x(204), cy = m.y(94);
    const blipX = 234, blipY = 74;
    const blipAng = Math.atan2(blipY - 94, blipX - 204);
    const period = 9.0;
    const sweepAng = reduced ? blipAng : (blipAng + (t / period) * Math.PI * 2);

    const wedgeSpan = 0.85, steps = 16;
    for (let i = 0; i < steps; i++) {
      const f = (i + 1) / steps;
      const a0 = sweepAng - wedgeSpan * (1 - i / steps);
      const a1 = sweepAng - wedgeSpan * (1 - (i + 1) / steps) + 0.01;
      ctx.fillStyle = `rgba(51,255,176,${(0.11 * Math.pow(f, 2.2)).toFixed(4)})`;
      ctx.beginPath(); ctx.moveTo(cx, cy); ctx.arc(cx, cy, m.s(46), a0, a1); ctx.closePath(); ctx.fill();
    }

    ctx.strokeStyle = "rgba(244,114,244,0.30)";
    ctx.lineWidth = Math.max(0.75, m.s(1.1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(22), 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(244,114,244,0.20)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.setLineDash([m.s(18), m.s(10)]);
    ctx.beginPath(); ctx.arc(cx, cy, m.s(42), 0, Math.PI * 2); ctx.stroke();
    ctx.setLineDash([]);

    ctx.strokeStyle = "rgba(244,114,244,0.13)";
    ctx.lineWidth = Math.max(0.7, m.s(0.9));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(64), 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(51,255,176,0.48)";
    ctx.lineWidth = Math.max(0.85, m.s(1.2));
    ctx.lineCap = "round";
    ctx.beginPath(); ctx.moveTo(cx, cy); ctx.lineTo(cx + Math.cos(sweepAng) * m.s(46), cy + Math.sin(sweepAng) * m.s(46)); ctx.stroke();

    const sincePass = reduced ? 0.5 : fract(t / period);
    const phosphor = smoothstep(0.0, 0.035, sincePass) * Math.exp(-sincePass * 4.2);

    if (!reduced && sincePass < 0.48) {
      const eu = sincePass / 0.48;
      const er = 2.5 + 14 * Math.pow(eu, 0.65);
      const ea = 0.45 * smoothstep(0.0, 0.08, eu) * Math.pow(1 - eu, 1.9);
      if (ea > 0.004) {
        ctx.strokeStyle = `rgba(244,114,244,${ea.toFixed(3)})`;
        ctx.lineWidth = Math.max(0.7, m.s(0.95));
        ctx.beginPath(); ctx.arc(m.x(blipX), m.y(blipY), m.s(er), 0, Math.PI * 2); ctx.stroke();
      }
    }

    if (phosphor > 0.02) {
      const bg = ctx.createRadialGradient(m.x(blipX), m.y(blipY), 0, m.x(blipX), m.y(blipY), m.s(10));
      bg.addColorStop(0, `rgba(244,114,244,${(0.42 * phosphor).toFixed(3)})`);
      bg.addColorStop(1, "rgba(244,114,244,0)");
      ctx.fillStyle = bg;
      ctx.beginPath(); ctx.arc(m.x(blipX), m.y(blipY), m.s(10), 0, Math.PI * 2); ctx.fill();
    }

    ctx.fillStyle = "rgba(51,255,176,0.70)";
    ctx.beginPath(); ctx.arc(cx, cy, m.s(3.2), 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = `rgba(244,114,244,${(0.36 + 0.60 * phosphor).toFixed(3)})`;
    ctx.beginPath(); ctx.arc(m.x(blipX), m.y(blipY), m.s(2.0 + 0.6 * phosphor), 0, Math.PI * 2); ctx.fill();
  }

  // =========================================================================
  // 20. DEEP CUTS / ADVENTUROUS (Option A: Astrolabe Ring Orbit)
  // =========================================================================
  function renderAdventurous(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.80, isSquare ? h * 0.5 : h * 0.34, Math.max(w, h) * 0.60, [
      [0, "rgba(232,121,249,0.26)"],
      [0.55, "rgba(99,102,241,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 122, 14, 160, 160, "meet", "mid")
      : createMapper(w, h, 0, 0, 260, 260, "meet", "max");
    const cx = m.x(202), cy = m.y(94);

    ctx.save();
    ctx.translate(cx, cy);
    if (!reduced) ctx.rotate(t * (Math.PI * 2 / 36));
    ctx.strokeStyle = "rgba(240,171,252,0.20)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.setLineDash([m.s(6), m.s(6)]);
    ctx.beginPath(); ctx.arc(0, 0, m.s(48), 0, Math.PI * 2); ctx.stroke();
    ctx.setLineDash([]);
    ctx.restore();

    ctx.strokeStyle = "rgba(240,171,252,0.28)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(28), 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(240,171,252,0.34)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.lineCap = "round";
    for (const [x1, y1, x2, y2] of [[202, 38, 202, 44], [202, 144, 202, 150], [146, 94, 152, 94], [252, 94, 258, 94]]) {
      ctx.beginPath(); ctx.moveTo(m.x(x1), m.y(y1)); ctx.lineTo(m.x(x2), m.y(y2)); ctx.stroke();
    }

    ctx.save();
    ctx.beginPath();
    ctx.moveTo(m.x(202), m.y(64));
    ctx.quadraticCurveTo(m.x(204), m.y(92), m.x(232), m.y(94));
    ctx.quadraticCurveTo(m.x(204), m.y(96), m.x(202), m.y(124));
    ctx.quadraticCurveTo(m.x(200), m.y(96), m.x(172), m.y(94));
    ctx.quadraticCurveTo(m.x(200), m.y(92), m.x(202), m.y(64));
    ctx.closePath();
    if (!reduced) {
      const cyc = fract(t / 7.2);
      if (cyc < 0.60) {
        const u = cyc / 0.60;
        const env = smoothstep(0.0, 0.16, u) * (1 - smoothstep(0.84, 1.0, u));
        const gx = m.x(134 + u * 136);
        const r = Math.round(240 + (255 - 240) * env);
        const gr = Math.round(171 + (242 - 171) * env);
        const b = Math.round(252 + (255 - 252) * env);
        const sg = ctx.createLinearGradient(gx - m.s(20), m.y(64), gx + m.s(20), m.y(124));
        sg.addColorStop(0, "rgba(240,171,252,0.42)");
        sg.addColorStop(0.5, `rgba(${r},${gr},${b},${(0.42 + 0.34 * env).toFixed(3)})`);
        sg.addColorStop(1, "rgba(240,171,252,0.42)");
        ctx.fillStyle = sg;
      } else {
        ctx.fillStyle = "rgba(240,171,252,0.42)";
      }
    } else {
      ctx.fillStyle = "rgba(240,171,252,0.42)";
    }
    ctx.fill();
    ctx.restore();
  }

  // =========================================================================
  // 21. CURATED MIX FALLBACK (Option A: Orbiting Mint Satellite)
  // =========================================================================
  function renderCuratedMix(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.46, Math.max(w, h) * 0.58, [
      [0, "rgba(244,114,244,0.24)"],
      [0.52, "rgba(168,85,247,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 54, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const cx = m.x(154), cy = m.y(100);

    ctx.strokeStyle = "rgba(244,114,244,0.28)";
    ctx.lineWidth = Math.max(0.75, m.s(1.1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(26), 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(244,114,244,0.18)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.setLineDash([m.s(8), m.s(6)]);
    ctx.beginPath(); ctx.arc(cx, cy, m.s(46), 0, Math.PI * 2); ctx.stroke();
    ctx.setLineDash([]);

    ctx.strokeStyle = "rgba(244,114,244,0.11)";
    ctx.lineWidth = Math.max(0.7, m.s(0.9));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(66), 0, Math.PI * 2); ctx.stroke();

    const starBreath = reduced ? 0 : 0.12 * Math.sin(t * 0.9);
    ctx.fillStyle = `rgba(245,208,254,${(0.56 + starBreath).toFixed(3)})`;
    ctx.beginPath();
    ctx.moveTo(m.x(154), m.y(84));
    ctx.quadraticCurveTo(m.x(155.5), m.y(98.5), m.x(170), m.y(100));
    ctx.quadraticCurveTo(m.x(155.5), m.y(101.5), m.x(154), m.y(116));
    ctx.quadraticCurveTo(m.x(152.5), m.y(101.5), m.x(138), m.y(100));
    ctx.quadraticCurveTo(m.x(152.5), m.y(98.5), m.x(154), m.y(84));
    ctx.closePath();
    ctx.fill();

    const baseAng = Math.atan2(67 - 100, 186 - 154);
    const satAng = reduced ? baseAng : (baseAng + t * (Math.PI * 2 / 16));
    const sx = cx + Math.cos(satAng) * m.s(46);
    const sy = cy + Math.sin(satAng) * m.s(46);

    if (!reduced) {
      const steps = 12;
      for (let i = 0; i < steps; i++) {
        const f = (i + 1) / steps;
        const a0 = satAng - 0.72 * (1 - i / steps);
        const a1 = satAng - 0.72 * (1 - (i + 1) / steps) + 0.01;
        ctx.strokeStyle = `rgba(51,255,176,${(0.45 * Math.pow(f, 2.0)).toFixed(3)})`;
        ctx.lineWidth = Math.max(0.8, m.s(1.5 * f));
        ctx.beginPath(); ctx.arc(cx, cy, m.s(46), a0, a1); ctx.stroke();
      }
    }
    ctx.fillStyle = "rgba(51,255,176,0.68)";
    ctx.beginPath(); ctx.arc(sx, sy, m.s(2.2), 0, Math.PI * 2); ctx.fill();
  }

  // =========================================================================
  // 22. WINTER HOLIDAY (Option B: Floating Holiday Bokeh)
  // =========================================================================
  function drawBokeh(ctx, x, y, r, alpha) {
    if (alpha <= 0.004) return;
    const g = ctx.createRadialGradient(x, y, 0, x, y, r);
    g.addColorStop(0, `rgba(254,240,138,${(0.34 * alpha).toFixed(3)})`);
    g.addColorStop(0.60, `rgba(255,209,102,${(0.12 * alpha).toFixed(3)})`);
    g.addColorStop(1, "rgba(255,209,102,0)");
    ctx.fillStyle = g;
    ctx.beginPath(); ctx.arc(x, y, r, 0, Math.PI * 2); ctx.fill();
  }

  function renderWinterHoliday(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.44, Math.max(w, h) * 0.58, [
      [0, "rgba(255,209,102,0.28)"],
      [0.52, "rgba(52,211,153,0.11)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 56, -18, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    const drawStarCross = () => {
      const cx = m.x(156), cy = m.y(82);
      const vh = 112;
      const vg = ctx.createLinearGradient(0, m.y(82 - vh * 0.5), 0, m.y(82 + vh * 0.5));
      vg.addColorStop(0, "rgba(254,240,138,0)");
      vg.addColorStop(0.5, "rgba(255,251,235,0.85)");
      vg.addColorStop(1, "rgba(254,240,138,0)");
      ctx.fillStyle = vg;
      ctx.beginPath();
      roundRectPath(ctx, m.x(155.3), m.y(82 - vh * 0.5), Math.max(1, m.s(1.4)), m.s(vh), m.s(0.7));
      ctx.fill();

      const hw = 100;
      const hg = ctx.createLinearGradient(m.x(156 - hw * 0.5), 0, m.x(156 + hw * 0.5), 0);
      hg.addColorStop(0, "rgba(254,240,138,0)");
      hg.addColorStop(0.5, "rgba(255,251,235,0.85)");
      hg.addColorStop(1, "rgba(254,240,138,0)");
      ctx.fillStyle = hg;
      ctx.beginPath();
      roundRectPath(ctx, m.x(156 - hw * 0.5), m.y(81.3), m.s(hw), Math.max(1, m.s(1.4)), m.s(0.7));
      ctx.fill();

      ctx.strokeStyle = "rgba(254,240,138,0.24)";
      ctx.lineWidth = Math.max(0.7, m.s(0.9));
      ctx.lineCap = "round";
      const d = m.s(20);
      ctx.beginPath();
      ctx.moveTo(cx - d, cy - d); ctx.lineTo(cx + d, cy + d);
      ctx.moveTo(cx + d, cy - d); ctx.lineTo(cx - d, cy + d);
      ctx.stroke();

      ctx.fillStyle = "rgba(255,251,235,0.94)";
      ctx.beginPath(); ctx.arc(cx, cy, m.s(3.2), 0, Math.PI * 2); ctx.fill();
    };

    if (reduced) {
      drawBokeh(ctx, m.x(110), m.y(126), m.s(22), 0.62);
      drawBokeh(ctx, m.x(194), m.y(118), m.s(15), 0.52);
      drawBokeh(ctx, m.x(156), m.y(82), m.s(34), 0.85);
      drawStarCross();
      ctx.fillStyle = "rgba(110,231,183,0.52)"; ctx.beginPath(); ctx.arc(m.x(102), m.y(54), m.s(1.5), 0, Math.PI * 2); ctx.fill();
      ctx.fillStyle = "rgba(255,209,102,0.54)"; ctx.beginPath(); ctx.arc(m.x(204), m.y(140), m.s(1.6), 0, Math.PI * 2); ctx.fill();
      return;
    }

    drawBokeh(ctx, m.x(156), m.y(82), m.s(34), 0.85);
    for (const fl of [
      { x: 108, p: 0.12, spd: 5.5, r: 19, a: 0.55 },
      { x: 196, p: 0.58, spd: 4.8, r: 14, a: 0.46 },
      { x: 138, p: 0.82, spd: 6.2, r: 10, a: 0.38 }
    ]) {
      const u = fract(fl.p + t * fl.spd / 170);
      const y = 175 - u * 165;
      const x = fl.x + Math.sin(t * 0.4 + fl.p * 8) * 7;
      drawBokeh(ctx, m.x(x), m.y(y), m.s(fl.r), fl.a * Math.sin(u * Math.PI));
    }
    drawStarCross();
    for (const sp of [
      { x: 102, p: 0.2, c: "110,231,183" },
      { x: 204, p: 0.65, c: "255,209,102" },
      { x: 128, p: 0.44, c: "254,240,138" }
    ]) {
      const u = fract(sp.p + t * 0.035);
      const y = 168 - u * 145;
      ctx.fillStyle = `rgba(${sp.c},${(0.55 * Math.sin(u * Math.PI)).toFixed(3)})`;
      ctx.beginPath(); ctx.arc(m.x(sp.x), m.y(y), m.s(1.5), 0, Math.PI * 2); ctx.fill();
    }
  }

  // =========================================================================
  // 23. NEW YEAR'S EVE (Option C: Midnight Gala Searchlights + Willow Fireworks)
  // =========================================================================
  function willowPoint(cx, cy, ang, radius, gravity, f) {
    const r = radius * Math.pow(f, 0.78);
    const x = cx + Math.cos(ang) * r;
    const y = cy + Math.sin(ang) * r + gravity * f * f;
    return [x, y];
  }

  function drawWillowBurst(ctx, m, cx, cy, rayCount, maxR, grav, primaryRgb, tipRgb, phaseU, isStatic) {
    const u = isStatic ? 0.56 : clamp01(phaseU);
    const grow = isStatic ? 0.92 : smoothstep(0.0, 0.46, u);
    const fade = isStatic ? 1.0 : (smoothstep(0.0, 0.08, u) * Math.pow(1 - smoothstep(0.38, 1.0, u), 1.6));
    if (fade <= 0.005 || grow <= 0.01) return;

    const coreR = m.s(maxR * (0.45 + 0.35 * grow));
    const coreA = (isStatic ? 0.24 : 0.34 * Math.pow(1 - u, 1.3)) * fade;
    if (coreA > 0.005) {
      const cg = ctx.createRadialGradient(m.x(cx), m.y(cy), 0, m.x(cx), m.y(cy), coreR);
      cg.addColorStop(0, `rgba(255,251,235,${(coreA * 1.1).toFixed(3)})`);
      cg.addColorStop(0.45, `rgba(${primaryRgb},${(coreA * 0.65).toFixed(3)})`);
      cg.addColorStop(1, `rgba(${primaryRgb},0)`);
      ctx.fillStyle = cg;
      ctx.beginPath(); ctx.arc(m.x(cx), m.y(cy), coreR, 0, Math.PI * 2); ctx.fill();
    }

    ctx.lineCap = "round";
    for (let i = 0; i < rayCount; i++) {
      const ang = (i / rayCount) * Math.PI * 2 + (i % 2) * 0.09;
      const rScale = (i % 2 === 0) ? 1.0 : 0.72;
      const rayMaxR = maxR * rScale * (0.28 + 0.72 * grow);
      const rayGrav = grav * (isStatic ? 0.85 : (0.35 + 1.05 * u));
      const tailF = isStatic ? 0.14 : Math.max(0.08, u * 0.52);
      const headF = 1.0;

      const [sx, sy] = willowPoint(cx, cy, ang, rayMaxR, rayGrav, tailF);
      const [ex, ey] = willowPoint(cx, cy, ang, rayMaxR, rayGrav, headF);
      const g = ctx.createLinearGradient(m.x(sx), m.y(sy), m.x(ex), m.y(ey));
      g.addColorStop(0, `rgba(${primaryRgb},0)`);
      g.addColorStop(0.60, `rgba(${primaryRgb},${(0.42 * fade).toFixed(3)})`);
      g.addColorStop(1, `rgba(${tipRgb},${(0.82 * fade).toFixed(3)})`);
      ctx.strokeStyle = g;
      ctx.lineWidth = Math.max(0.7, m.s(i % 2 === 0 ? 1.25 : 0.95));
      ctx.beginPath();
      const segs = 10;
      for (let s = 0; s <= segs; s++) {
        const f = tailF + (headF - tailF) * (s / segs);
        const [px, py] = willowPoint(cx, cy, ang, rayMaxR, rayGrav, f);
        if (s === 0) ctx.moveTo(m.x(px), m.y(py)); else ctx.lineTo(m.x(px), m.y(py));
      }
      ctx.stroke();

      const tw = isStatic ? 1.0 : (0.72 + 0.28 * Math.sin(u * 22 + i * 2.1));
      ctx.fillStyle = `rgba(255,251,235,${(0.78 * fade * tw).toFixed(3)})`;
      ctx.beginPath(); ctx.arc(m.x(ex), m.y(ey), m.s(i % 2 === 0 ? 1.45 : 1.05), 0, Math.PI * 2); ctx.fill();
    }
  }

  function renderNewYearsEve(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.48 : h * 0.46, Math.max(w, h) * 0.60, [
      [0, "rgba(253,224,71,0.28)"],
      [0.48, "rgba(244,114,244,0.13)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 48, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    const hg = ctx.createLinearGradient(0, m.y(145), 0, m.y(200));
    hg.addColorStop(0, "rgba(244,114,244,0)");
    hg.addColorStop(1, "rgba(253,224,71,0.10)");
    ctx.fillStyle = hg;
    ctx.fillRect(0, m.y(145), w, m.s(60));

    if (reduced) {
      drawWillowBurst(ctx, m, 168, 76, 14, 48, 16, "253,224,71", "255,251,235", 0.56, true);
      drawWillowBurst(ctx, m, 114, 122, 10, 30, 11, "244,114,244", "254,240,138", 0.56, true);
      return;
    }

    const beams = [
      { bx: 112, ang: -1.18 + Math.sin(t * 0.55) * 0.24, c: "253,224,71" },
      { bx: 204, ang: -1.96 + Math.cos(t * 0.48) * 0.24, c: "244,114,244" }
    ];
    for (const bm of beams) {
      const ox = m.x(bm.bx), oy = m.y(205), len = m.s(210), hw = 0.13;
      const g = ctx.createRadialGradient(ox, oy, 0, ox, oy, len);
      g.addColorStop(0, `rgba(${bm.c},0.16)`);
      g.addColorStop(0.65, `rgba(${bm.c},0.05)`);
      g.addColorStop(1, `rgba(${bm.c},0)`);
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.moveTo(ox, oy);
      ctx.lineTo(ox + Math.cos(bm.ang - hw) * len, oy + Math.sin(bm.ang - hw) * len);
      ctx.lineTo(ox + Math.cos(bm.ang + hw) * len, oy + Math.sin(bm.ang + hw) * len);
      ctx.closePath();
      ctx.fill();
    }
    const u1 = fract(t / 6.2 + 0.15);
    const u2 = fract(t / 6.2 + 0.65);
    drawWillowBurst(ctx, m, 168, 76, 14, 48, 16, "253,224,71", "255,251,235", u1, false);
    drawWillowBurst(ctx, m, 114, 122, 10, 30, 11, "244,114,244", "254,240,138", u2, false);
  }

  // =========================================================================
  // 24. COZY WINTER (Option B: Nordic Aurora & Warm Ridge)
  // =========================================================================
  function renderCozyWinter(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.54 : h * 0.62, Math.max(w, h) * 0.60, [
      [0, "rgba(251,146,60,0.28)"],
      [0.52, "rgba(147,197,253,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 46, 0, 200, 200, "slice", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    if (!reduced) {
      for (let k = 0; k < 2; k++) {
        const ag = ctx.createLinearGradient(m.x(54), 0, m.x(232), 0);
        ag.addColorStop(0, "rgba(147,197,253,0)");
        ag.addColorStop(0.42, k === 0 ? "rgba(186,230,253,0.22)" : "rgba(253,186,116,0.16)");
        ag.addColorStop(0.75, k === 0 ? "rgba(253,186,116,0.18)" : "rgba(147,197,253,0.14)");
        ag.addColorStop(1, "rgba(147,197,253,0)");
        ctx.strokeStyle = ag;
        ctx.lineWidth = m.s(k === 0 ? 9 : 5);
        ctx.lineCap = "round";
        ctx.beginPath();
        for (let i = 0; i <= 44; i++) {
          const u = i / 44;
          const x = 54 + u * 178;
          const env = Math.sin(u * Math.PI);
          const y = 56 + k * 14 + Math.sin(u * Math.PI * 2.4 - t * (0.62 - k * 0.14) + k * 1.4) * 12 * env;
          if (i === 0) ctx.moveTo(m.x(x), m.y(y)); else ctx.lineTo(m.x(x), m.y(y));
        }
        ctx.stroke();
      }
    }

    const ox = m.x(158), oy = m.y(116);
    const orbG = ctx.createRadialGradient(ox, oy, 0, ox, oy, m.s(38));
    orbG.addColorStop(0, "rgba(254,235,200,0.46)");
    orbG.addColorStop(0.45, "rgba(251,146,60,0.22)");
    orbG.addColorStop(1, "rgba(251,146,60,0)");
    ctx.fillStyle = orbG;
    ctx.beginPath(); ctx.arc(ox, oy, m.s(38), 0, Math.PI * 2); ctx.fill();

    const r1Grad = ctx.createLinearGradient(m.x(36), m.y(140), m.x(186), m.y(120));
    r1Grad.addColorStop(0, "rgba(253,186,116,0)");
    r1Grad.addColorStop(0.42, "rgba(253,186,116,0.12)");
    r1Grad.addColorStop(1, "rgba(253,186,116,0.16)");
    ctx.fillStyle = r1Grad;
    ctx.beginPath();
    ctx.moveTo(m.x(36), m.y(200));
    ctx.lineTo(m.x(36), m.y(142));
    ctx.bezierCurveTo(m.x(88), m.y(118), m.x(132), m.y(142), m.x(178), m.y(116));
    ctx.bezierCurveTo(m.x(204), m.y(102), m.x(222), m.y(112), m.x(246), m.y(126));
    ctx.lineTo(m.x(246), m.y(200));
    ctx.closePath();
    ctx.fill();

    const r1Stroke = ctx.createLinearGradient(m.x(36), 0, m.x(150), 0);
    r1Stroke.addColorStop(0, "rgba(254,215,170,0)");
    r1Stroke.addColorStop(0.55, "rgba(254,215,170,0.34)");
    r1Stroke.addColorStop(1, "rgba(254,215,170,0.36)");
    ctx.strokeStyle = r1Stroke;
    ctx.lineWidth = Math.max(0.8, m.s(1.1));
    ctx.beginPath();
    ctx.moveTo(m.x(36), m.y(142));
    ctx.bezierCurveTo(m.x(88), m.y(118), m.x(132), m.y(142), m.x(178), m.y(116));
    ctx.bezierCurveTo(m.x(204), m.y(102), m.x(222), m.y(112), m.x(246), m.y(126));
    ctx.stroke();

    const r2Grad = ctx.createLinearGradient(m.x(30), 0, m.x(132), 0);
    r2Grad.addColorStop(0, "rgba(20,12,36,0)");
    r2Grad.addColorStop(0.55, "rgba(22,14,40,0.62)");
    r2Grad.addColorStop(1, "rgba(18,10,34,0.82)");
    ctx.fillStyle = r2Grad;
    ctx.beginPath();
    ctx.moveTo(m.x(30), m.y(200));
    ctx.lineTo(m.x(30), m.y(164));
    ctx.bezierCurveTo(m.x(92), m.y(144), m.x(140), m.y(134), m.x(184), m.y(152));
    ctx.bezierCurveTo(m.x(210), m.y(162), m.x(228), m.y(154), m.x(246), m.y(148));
    ctx.lineTo(m.x(246), m.y(200));
    ctx.closePath();
    ctx.fill();

    const r2Stroke = ctx.createLinearGradient(m.x(30), 0, m.x(136), 0);
    r2Stroke.addColorStop(0, "rgba(186,230,253,0)");
    r2Stroke.addColorStop(0.60, "rgba(186,230,253,0.28)");
    r2Stroke.addColorStop(1, "rgba(186,230,253,0.30)");
    ctx.strokeStyle = r2Stroke;
    ctx.lineWidth = Math.max(0.75, m.s(1.0));
    ctx.beginPath();
    ctx.moveTo(m.x(30), m.y(164));
    ctx.bezierCurveTo(m.x(92), m.y(144), m.x(140), m.y(134), m.x(184), m.y(152));
    ctx.bezierCurveTo(m.x(210), m.y(162), m.x(228), m.y(154), m.x(246), m.y(148));
    ctx.stroke();

    const skyDots = [
      { x: 108, y: 46, r: 1.4, p: 0.1 },
      { x: 156, y: 34, r: 1.7, p: 0.42 },
      { x: 198, y: 54, r: 1.3, p: 0.74 },
      { x: 132, y: 74, r: 1.1, p: 0.88 }
    ];
    for (const d of skyDots) {
      const tw = reduced ? 1 : (0.7 + 0.3 * Math.sin(t * 0.7 + d.p * 9));
      ctx.fillStyle = `rgba(224,242,254,${(0.42 * tw).toFixed(3)})`;
      ctx.beginPath(); ctx.arc(m.x(d.x), m.y(d.y), m.s(d.r), 0, Math.PI * 2); ctx.fill();
    }
  }

  // =========================================================================
  // 25. LUNAR NEW YEAR (Option C: Imperial Halo Ripple)
  // =========================================================================
  function renderLunarNewYear(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, h * 0.50, Math.max(w, h) * 0.58, [
      [0, "rgba(251,113,133,0.28)"],
      [0.52, "rgba(251,191,36,0.14)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 54, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const cx = m.x(154), cy = m.y(100);

    const dg = ctx.createRadialGradient(cx, cy, 0, cx, cy, m.s(34));
    dg.addColorStop(0, "rgba(253,230,138,0.42)");
    dg.addColorStop(0.72, "rgba(251,191,36,0.16)");
    dg.addColorStop(1, "rgba(251,113,133,0.04)");
    ctx.fillStyle = dg;
    ctx.beginPath(); ctx.arc(cx, cy, m.s(34), 0, Math.PI * 2); ctx.fill();

    ctx.strokeStyle = "rgba(251,191,36,0.38)";
    ctx.lineWidth = Math.max(0.8, m.s(1.2));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(48), 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(251,191,36,0.22)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.lineCap = "round";
    ctx.beginPath(); ctx.arc(cx, cy, m.s(64), Math.PI - 0.76, Math.PI + 0.76); ctx.stroke();
    ctx.beginPath(); ctx.arc(cx, cy, m.s(64), -0.76, 0.76); ctx.stroke();

    ctx.strokeStyle = "rgba(251,191,36,0.38)";
    ctx.lineWidth = Math.max(0.75, m.s(1.1));
    ctx.beginPath(); ctx.moveTo(m.x(154), m.y(22)); ctx.lineTo(m.x(154), m.y(42)); ctx.stroke();
    ctx.strokeStyle = "rgba(253,164,175,0.42)";
    ctx.beginPath(); ctx.moveTo(m.x(154), m.y(158)); ctx.lineTo(m.x(154), m.y(178)); ctx.stroke();
    ctx.fillStyle = "rgba(253,164,175,0.68)";
    ctx.beginPath(); ctx.arc(m.x(154), m.y(178), m.s(2.0), 0, Math.PI * 2); ctx.fill();

    if (!reduced) {
      for (let i = 0; i < 2; i++) {
        const u = fract(t / 5.4 + i * 0.5);
        const r = 34 + 34 * Math.pow(u, 0.75);
        const a = 0.26 * smoothstep(0, 0.15, u) * Math.pow(1 - u, 1.85);
        if (a > 0.004) {
          ctx.strokeStyle = `rgba(253,230,138,${a.toFixed(3)})`;
          ctx.lineWidth = Math.max(0.75, m.s(1));
          ctx.beginPath(); ctx.arc(cx, cy, m.s(r), 0, Math.PI * 2); ctx.stroke();
        }
      }
    }
  }

  // =========================================================================
  // 26. VALENTINES / DATE NIGHT (Option A: Synchronized Twin Orbits)
  // =========================================================================
  function renderValentines(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, h * 0.50, Math.max(w, h) * 0.56, [
      [0, "rgba(244,114,182,0.26)"],
      [0.54, "rgba(192,132,252,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 54, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const lx = m.x(136), rx = m.x(172), cy = m.y(100), rad = m.s(38);

    ctx.save();
    ctx.beginPath(); ctx.arc(lx, cy, rad, 0, Math.PI * 2); ctx.clip();
    ctx.beginPath(); ctx.arc(rx, cy, rad, 0, Math.PI * 2); ctx.clip();
    const lg = ctx.createRadialGradient(m.x(154), cy, 0, m.x(154), cy, m.s(36));
    lg.addColorStop(0, "rgba(251,207,232,0.34)");
    lg.addColorStop(0.55, "rgba(244,114,182,0.18)");
    lg.addColorStop(1, "rgba(192,132,252,0.04)");
    ctx.fillStyle = lg;
    ctx.fillRect(m.x(100), m.y(56), m.s(108), m.s(88));
    ctx.restore();

    ctx.strokeStyle = "rgba(244,114,182,0.42)";
    ctx.lineWidth = Math.max(0.85, m.s(1.15));
    ctx.beginPath(); ctx.arc(lx, cy, rad, 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(216,180,254,0.38)";
    ctx.lineWidth = Math.max(0.85, m.s(1.15));
    ctx.beginPath(); ctx.arc(rx, cy, rad, 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(253,230,138,0.14)";
    ctx.lineWidth = Math.max(0.7, m.s(0.85));
    ctx.beginPath(); ctx.arc(m.x(154), cy, m.s(58), 0, Math.PI * 2); ctx.stroke();

    const angL = reduced ? -0.9 : (-0.9 + t * (Math.PI * 2 / 14));
    const angR = reduced ? (Math.PI - 0.9) : (Math.PI - 0.9 - t * (Math.PI * 2 / 14));

    if (!reduced) {
      const steps = 14;
      ctx.lineCap = "round";
      for (let i = 0; i < steps; i++) {
        const f = (i + 1) / steps;
        const a0L = angL - 0.85 * (1 - i / steps), a1L = angL - 0.85 * (1 - (i + 1) / steps) + 0.01;
        ctx.strokeStyle = `rgba(251,207,232,${(0.68 * Math.pow(f, 2.2)).toFixed(3)})`;
        ctx.lineWidth = Math.max(1.0, m.s(1.6 * f));
        ctx.beginPath(); ctx.arc(lx, cy, rad, a0L, a1L); ctx.stroke();

        const a0R = angR + 0.85 * (1 - i / steps), a1R = angR + 0.85 * (1 - (i + 1) / steps) - 0.01;
        ctx.strokeStyle = `rgba(233,213,255,${(0.62 * Math.pow(f, 2.2)).toFixed(3)})`;
        ctx.lineWidth = Math.max(1.0, m.s(1.6 * f));
        ctx.beginPath(); ctx.arc(rx, cy, rad, a1R, a0R); ctx.stroke();
      }
    }

    const pLx = lx + Math.cos(angL) * rad, pLy = cy + Math.sin(angL) * rad;
    const pRx = rx + Math.cos(angR) * rad, pRy = cy + Math.sin(angR) * rad;
    ctx.fillStyle = "rgba(251,207,232,0.88)";
    ctx.beginPath(); ctx.arc(pLx, pLy, m.s(2.4), 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = "rgba(233,213,255,0.84)";
    ctx.beginPath(); ctx.arc(pRx, pRy, m.s(2.2), 0, Math.PI * 2); ctx.fill();
  }

  // =========================================================================
  // 27. CARNIVAL BEATS (Option C: Prism Diamond Drift)
  // =========================================================================
  const CRN_CURVES = [
    { pts: [[48, 154], [98, 102], [152, 128], [226, 48]], c: "253,224,71", a: 0.44, sw: 1.5, ph: 0.0 },
    { pts: [[62, 168], [112, 118], [166, 142], [232, 68]], c: "51,255,176", a: 0.36, sw: 1.3, ph: 0.33 },
    { pts: [[78, 180], [126, 134], [178, 156], [234, 90]], c: "244,114,244", a: 0.28, sw: 1.1, ph: 0.66 }
  ];
  const CRN_DIAMONDS = [
    [142, 64, 7, 8, "253,224,71", 0.56],
    [106, 102, 5, 6, "244,114,244", 0.52],
    [192, 133, 6, 7, "51,255,176", 0.50]
  ];

  function renderCarnival(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.80, isSquare ? h * 0.5 : h * 0.46, Math.max(w, h) * 0.58, [
      [0, "rgba(253,224,71,0.24)"],
      [0.48, "rgba(51,255,176,0.12)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 46, 10, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    ctx.lineCap = "round";
    for (const cv of CRN_CURVES) {
      ctx.strokeStyle = `rgba(${cv.c},${cv.a})`;
      ctx.lineWidth = Math.max(0.8, m.s(cv.sw));
      ctx.beginPath();
      for (let i = 0; i <= 40; i++) {
        const u = i / 40;
        let [x, y] = sampleCubic(cv.pts, u);
        if (!reduced) {
          const env = Math.sin(u * Math.PI);
          y += Math.sin(u * 9.5 - t * 1.2 + cv.ph * 6) * 4.2 * env;
        }
        if (i === 0) ctx.moveTo(m.x(x), m.y(y)); else ctx.lineTo(m.x(x), m.y(y));
      }
      ctx.stroke();
    }

    for (const [dx, dy, rx, ry, dc, da] of CRN_DIAMONDS) {
      drawDiamond(ctx, m, dx, dy, rx, ry, dc, da);
    }

    if (!reduced) {
      for (const cf of [
        { u0: 0.1, dy: -16, c: "253,224,71", s: 3.0 },
        { u0: 0.45, dy: 14, c: "51,255,176", s: 2.6 },
        { u0: 0.78, dy: -6, c: "244,114,244", s: 2.8 }
      ]) {
        const u = fract(cf.u0 + t * 0.11);
        const [x, y] = sampleCubic(CRN_CURVES[1].pts, u);
        drawDiamond(ctx, m, x, y + cf.dy, cf.s, cf.s * 1.2, cf.c, 0.48 * Math.sin(u * Math.PI));
      }
    }
  }

  // =========================================================================
  // 28. CELTIC FOLK (Option A: Triquetra Infinity Loop)
  // =========================================================================
  const TRIQ_LOOP_SEGS = [
    [[154, 100], [130, 74], [154, 48]],
    [[154, 48], [178, 74], [154, 100]],
    [[154, 100], [143.5, 133.8], [109, 126]],
    [[109, 126], [119.5, 92.2], [154, 100]],
    [[154, 100], [188.5, 92.2], [199, 126]],
    [[199, 126], [164.5, 133.8], [154, 100]]
  ];

  function sampleTriquetraContinuous(u) {
    const f = fract(u) * TRIQ_LOOP_SEGS.length;
    const idx = Math.floor(f);
    const seg = TRIQ_LOOP_SEGS[idx];
    return sampleQuad(seg[0], seg[1], seg[2], f - idx);
  }

  function renderCelticSpring(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, h * 0.50, Math.max(w, h) * 0.56, [
      [0, "rgba(52,211,153,0.26)"],
      [0.55, "rgba(16,185,129,0.08)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 54, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const cx = m.x(154), cy = m.y(100);

    ctx.strokeStyle = "rgba(110,231,183,0.18)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(56), 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(52,211,153,0.26)";
    ctx.lineWidth = Math.max(0.8, m.s(1.1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(26), 0, Math.PI * 2); ctx.stroke();

    ctx.save();
    ctx.translate(cx, cy);
    ctx.fillStyle = "rgba(52,211,153,0.06)";
    ctx.strokeStyle = "rgba(110,231,183,0.46)";
    ctx.lineWidth = Math.max(0.9, m.s(1.35));
    ctx.lineJoin = "round";
    for (let k = 0; k < 3; k++) {
      const sA = TRIQ_LOOP_SEGS[k * 2], sB = TRIQ_LOOP_SEGS[k * 2 + 1];
      ctx.beginPath();
      ctx.moveTo(m.s(sA[0][0] - 154), m.s(sA[0][1] - 100));
      ctx.quadraticCurveTo(m.s(sA[1][0] - 154), m.s(sA[1][1] - 100), m.s(sA[2][0] - 154), m.s(sA[2][1] - 100));
      ctx.quadraticCurveTo(m.s(sB[1][0] - 154), m.s(sB[1][1] - 100), m.s(sB[2][0] - 154), m.s(sB[2][1] - 100));
      ctx.closePath();
      ctx.fill();
      ctx.stroke();
    }
    ctx.restore();

    if (!reduced) {
      const head = fract(0.82 + t / 6.8);
      const trail = 0.28;
      const steps = 30;
      ctx.lineCap = "round";
      for (let i = 0; i < steps; i++) {
        const f = (i + 1) / steps;
        const u0 = head - trail * (1 - i / steps);
        const u1 = head - trail * (1 - (i + 1) / steps);
        const [x0, y0] = sampleTriquetraContinuous(u0);
        const [x1, y1] = sampleTriquetraContinuous(u1);
        const taper = Math.pow(f, 1.8) * smoothstep(1.0, 0.90, f);
        ctx.strokeStyle = `rgba(167,243,208,${(0.84 * Math.pow(f, 1.9)).toFixed(3)})`;
        ctx.lineWidth = Math.max(1.0, m.s(1.3 + 1.3 * taper));
        ctx.beginPath(); ctx.moveTo(m.x(x0), m.y(y0)); ctx.lineTo(m.x(x1), m.y(y1)); ctx.stroke();
      }
    }

    ctx.fillStyle = "rgba(167,243,208,0.72)";
    ctx.beginPath(); ctx.arc(cx, cy, m.s(3.0), 0, Math.PI * 2); ctx.fill();
  }

  // =========================================================================
  // 29. SPRING AWAKENING (Option A: Falling Sakura Petals)
  // =========================================================================
  function drawSakuraBloom(ctx, m, cx, cy, scale, rotBase) {
    ctx.save();
    ctx.translate(m.x(cx), m.y(cy));
    ctx.rotate(rotBase);
    const s = m.s(scale);

    const halo = ctx.createRadialGradient(0, 0, 0, 0, 0, 26 * s);
    halo.addColorStop(0, "rgba(251,207,232,0.18)");
    halo.addColorStop(1, "rgba(249,168,212,0)");
    ctx.fillStyle = halo;
    ctx.beginPath(); ctx.arc(0, 0, 26 * s, 0, Math.PI * 2); ctx.fill();

    for (let i = 0; i < 5; i++) {
      ctx.save();
      ctx.rotate((i / 5) * Math.PI * 2);
      const pg = ctx.createRadialGradient(0, -10 * s, 0, 0, -12 * s, 16 * s);
      pg.addColorStop(0, "rgba(253,242,248,0.32)");
      pg.addColorStop(0.65, "rgba(249,168,212,0.18)");
      pg.addColorStop(1, "rgba(249,168,212,0.04)");
      ctx.fillStyle = pg;
      ctx.strokeStyle = "rgba(251,207,232,0.30)";
      ctx.lineWidth = Math.max(0.65, 0.85 * s);
      ctx.beginPath();
      ctx.moveTo(0, -2.5 * s);
      ctx.bezierCurveTo(-8.5 * s, -8 * s, -9.5 * s, -18 * s, -2.2 * s, -20.5 * s);
      ctx.lineTo(0, -18.2 * s);
      ctx.lineTo(2.2 * s, -20.5 * s);
      ctx.bezierCurveTo(9.5 * s, -18 * s, 8.5 * s, -8 * s, 0, -2.5 * s);
      ctx.closePath();
      ctx.fill();
      ctx.stroke();
      ctx.restore();
    }

    ctx.fillStyle = "rgba(254,240,138,0.62)";
    ctx.beginPath(); ctx.arc(0, 0, 2.3 * s, 0, Math.PI * 2); ctx.fill();
    for (let i = 0; i < 5; i++) {
      const a = (i / 5) * Math.PI * 2 + 0.3;
      ctx.fillStyle = "rgba(254,249,195,0.48)";
      ctx.beginPath(); ctx.arc(Math.cos(a) * 4.4 * s, Math.sin(a) * 4.4 * s, 0.85 * s, 0, Math.PI * 2); ctx.fill();
    }
    ctx.restore();
  }

  function drawSakuraLeaf(ctx, m, x, y, rot, scale, alpha) {
    ctx.save();
    ctx.translate(m.x(x), m.y(y));
    ctx.rotate(rot);
    const s = m.s(scale);
    ctx.fillStyle = `rgba(110,231,183,${(0.14 * alpha).toFixed(3)})`;
    ctx.strokeStyle = `rgba(167,243,208,${(0.32 * alpha).toFixed(3)})`;
    ctx.lineWidth = Math.max(0.65, 0.85 * s);
    ctx.beginPath();
    ctx.moveTo(0, 0);
    ctx.quadraticCurveTo(8 * s, -10 * s, 0, -24 * s);
    ctx.quadraticCurveTo(-8 * s, -10 * s, 0, 0);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
    ctx.restore();
  }

  function drawFallingSakuraPetal(ctx, m, x, y, rot, sc, alpha) {
    if (alpha <= 0.005) return;
    ctx.save();
    ctx.translate(m.x(x), m.y(y));
    ctx.rotate(rot);
    const s = m.s(sc);
    ctx.fillStyle = `rgba(251,207,232,${alpha.toFixed(3)})`;
    ctx.beginPath();
    ctx.moveTo(0, 4.5 * s);
    ctx.bezierCurveTo(-4.5 * s, 1 * s, -5 * s, -4.5 * s, -1.2 * s, -5.5 * s);
    ctx.lineTo(0, -4.0 * s);
    ctx.lineTo(1.2 * s, -5.5 * s);
    ctx.bezierCurveTo(5 * s, -4.5 * s, 4.5 * s, 1 * s, 0, 4.5 * s);
    ctx.closePath();
    ctx.fill();
    ctx.restore();
  }

  const SAKURA_BLOOMS = [
    { cx: 172, cy: 78, sc: 1.05, rot: 0.18 },
    { cx: 126, cy: 118, sc: 0.72, rot: 0.72 },
    { cx: 206, cy: 118, sc: 0.58, rot: -0.35 }
  ];
  const SAKURA_PETALS = [
    { x0: 186, y0: 56, p: 0.06, sc: 1.05, spd: 0.068, spin: 0.75 },
    { x0: 218, y0: 94, p: 0.28, sc: 0.85, spd: 0.058, spin: -0.62 },
    { x0: 158, y0: 42, p: 0.52, sc: 0.92, spd: 0.064, spin: 0.88 },
    { x0: 202, y0: 118, p: 0.74, sc: 0.78, spd: 0.055, spin: -0.70 },
    { x0: 142, y0: 82, p: 0.91, sc: 0.80, spd: 0.062, spin: 0.60 }
  ];

  function renderSpring(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.48 : h * 0.46, Math.max(w, h) * 0.60, [
      [0, "rgba(110,231,183,0.22)"],
      [0.50, "rgba(249,168,212,0.14)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 48, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    const brGrad = ctx.createLinearGradient(m.x(242), m.y(16), m.x(106), m.y(132));
    brGrad.addColorStop(0, "rgba(110,231,183,0.42)");
    brGrad.addColorStop(0.75, "rgba(167,243,208,0.28)");
    brGrad.addColorStop(1, "rgba(167,243,208,0)");
    ctx.strokeStyle = brGrad;
    ctx.lineWidth = Math.max(0.9, m.s(1.35));
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(m.x(244), m.y(22));
    ctx.bezierCurveTo(m.x(204), m.y(52), m.x(174), m.y(82), m.x(112), m.y(126));
    ctx.stroke();

    ctx.lineWidth = Math.max(0.7, m.s(0.95));
    ctx.beginPath();
    ctx.moveTo(m.x(194), m.y(62));
    ctx.quadraticCurveTo(m.x(202), m.y(96), m.x(210), m.y(122));
    ctx.stroke();

    drawSakuraLeaf(ctx, m, 196, 62, 0.55, 0.95, 1.0);
    drawSakuraLeaf(ctx, m, 148, 102, -0.75, 0.82, 0.9);
    drawSakuraLeaf(ctx, m, 178, 86, 2.25, 0.72, 0.85);

    for (const b of SAKURA_BLOOMS) {
      const gentleRot = reduced ? b.rot : (b.rot + t * 0.028 * (b.sc > 0.8 ? 1 : -1));
      drawSakuraBloom(ctx, m, b.cx, b.cy, b.sc, gentleRot);
    }

    if (!reduced) {
      for (const pt of SAKURA_PETALS) {
        const u = fract(pt.p + t * pt.spd);
        const x = pt.x0 - u * 118;
        const y = pt.y0 + u * 86 + Math.sin(u * 5.2 + pt.p * 11) * 10;
        const env = Math.pow(Math.sin(u * Math.PI), 0.7);
        drawFallingSakuraPetal(ctx, m, x, y, t * pt.spin + pt.p * 9, pt.sc, 0.58 * env);
      }
    }
  }

  // =========================================================================
  // 30. SUMMER ANTHEMS (Option B: Golden Coast Haze)
  // =========================================================================
  const SUM_BARS = [
    { x: 66, y: 128, bw: 156, bh: 1.3, c: "254,215,170", a: 0.44, ph: 0.0, spd: 0.95 },
    { x: 94, y: 140, bw: 120, bh: 1.3, c: "253,186,116", a: 0.34, ph: 1.1, spd: 0.82 },
    { x: 112, y: 151, bw: 84, bh: 1.2, c: "253,186,116", a: 0.26, ph: 2.2, spd: 0.72 },
    { x: 128, y: 162, bw: 52, bh: 1.1, c: "253,224,71", a: 0.18, ph: 3.3, spd: 0.64 },
    { x: 140, y: 173, bw: 28, bh: 1.0, c: "253,224,71", a: 0.12, ph: 4.4, spd: 0.56 }
  ];

  function renderSummer(ctx, w, h, isSquare, t, reduced) {
    const breath = reduced ? 0 : 0.05 * Math.sin(t * 0.65);
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.44, Math.max(w, h) * 0.58, [
      [0, `rgba(251,146,60,${(0.30 + breath).toFixed(3)})`],
      [0.50, "rgba(253,224,71,0.12)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 54, -10, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const sx = m.x(154), sy = m.y(82);

    const sg = ctx.createLinearGradient(0, m.y(48), 0, m.y(116));
    sg.addColorStop(0, "rgba(254,240,138,0.52)");
    sg.addColorStop(0.65, "rgba(251,146,60,0.24)");
    sg.addColorStop(1, "rgba(244,114,182,0.06)");
    ctx.fillStyle = sg;
    ctx.beginPath(); ctx.arc(sx, sy, m.s(34), 0, Math.PI * 2); ctx.fill();

    ctx.strokeStyle = `rgba(254,215,170,${(0.20 + breath * 1.4).toFixed(3)})`;
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.beginPath(); ctx.arc(sx, sy, m.s(43 + (reduced ? 0 : 2 * Math.sin(t * 0.65))), 0, Math.PI * 2); ctx.stroke();

    for (const b of SUM_BARS) {
      if (reduced) {
        ctx.fillStyle = `rgba(${b.c},${b.a})`;
        ctx.beginPath();
        roundRectPath(ctx, m.x(b.x), m.y(b.y), m.s(b.bw), Math.max(1, m.s(b.bh)), m.s(0.6));
        ctx.fill();
      } else {
        const shift = Math.sin(t * 0.55 - b.ph) * 2.5;
        const c = 0.25 + 0.50 * (0.5 + 0.5 * Math.sin(t * b.spd * 1.1 - b.ph));
        const p0 = clamp01(c - 0.26), p1 = clamp01(c), p2 = clamp01(c + 0.26);
        const g = ctx.createLinearGradient(m.x(b.x + shift), 0, m.x(b.x + shift + b.bw), 0);
        g.addColorStop(0, `rgba(${b.c},${(b.a * 0.25).toFixed(3)})`);
        if (p0 > 0) g.addColorStop(p0, `rgba(${b.c},${(b.a * 0.72).toFixed(3)})`);
        g.addColorStop(p1, `rgba(255,251,235,${Math.min(0.88, b.a * 1.75).toFixed(3)})`);
        if (p2 < 1) g.addColorStop(p2, `rgba(${b.c},${(b.a * 0.72).toFixed(3)})`);
        g.addColorStop(1, `rgba(${b.c},${(b.a * 0.25).toFixed(3)})`);
        ctx.fillStyle = g;
        ctx.beginPath();
        roundRectPath(ctx, m.x(b.x + shift), m.y(b.y), m.s(b.bw), Math.max(1, m.s(b.bh)), m.s(0.6));
        ctx.fill();
      }
    }
  }

  // =========================================================================
  // 31. MIDSUMMER SOLSTICE (Option C: Zenith Solar Pulse)
  // =========================================================================
  function renderSummerSolstice(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.48, Math.max(w, h) * 0.58, [
      [0, "rgba(253,224,71,0.28)"],
      [0.48, "rgba(244,114,182,0.12)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 54, 0, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const cx = m.x(154), cy = m.y(100);
    const tilt = (-22 * Math.PI) / 180;

    ctx.save();
    ctx.translate(cx, cy);
    if (!reduced) ctx.rotate(t * (Math.PI * 2 / 62));
    ctx.strokeStyle = "rgba(253,224,71,0.36)";
    ctx.lineWidth = Math.max(1.2, m.s(2.2));
    ctx.setLineDash([m.s(1.8), m.s(10.76)]);
    ctx.beginPath(); ctx.arc(0, 0, m.s(48), 0, Math.PI * 2); ctx.stroke();
    ctx.setLineDash([]);
    ctx.restore();

    ctx.strokeStyle = "rgba(254,240,138,0.28)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(28), 0, Math.PI * 2); ctx.stroke();

    if (!reduced) {
      const u = fract(t / 5.4);
      const r = 13 + 42 * Math.pow(u, 0.72);
      const a = 0.24 * smoothstep(0, 0.14, u) * Math.pow(1 - u, 1.9);
      if (a > 0.004) {
        ctx.strokeStyle = `rgba(254,240,138,${a.toFixed(3)})`;
        ctx.lineWidth = Math.max(0.75, m.s(1));
        ctx.beginPath(); ctx.arc(cx, cy, m.s(r), 0, Math.PI * 2); ctx.stroke();
      }
    }

    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(tilt);
    ctx.strokeStyle = "rgba(249,168,212,0.36)";
    ctx.lineWidth = Math.max(0.8, m.s(1.1));
    ctx.beginPath(); ctx.ellipse(0, 0, m.s(68), m.s(20), 0, 0, Math.PI * 2); ctx.stroke();
    ctx.restore();

    const orbAng = reduced ? 0 : t * (Math.PI * 2 / 14);
    const ex = Math.cos(orbAng) * 68, ey = Math.sin(orbAng) * 20;
    const px = 154 + ex * Math.cos(tilt) - ey * Math.sin(tilt);
    const py = 100 + ex * Math.sin(tilt) + ey * Math.cos(tilt);
    const inFront = Math.sin(orbAng) >= 0;

    const drawSunCore = () => {
      ctx.fillStyle = "rgba(254,240,138,0.30)"; ctx.beginPath(); ctx.arc(cx, cy, m.s(13), 0, Math.PI * 2); ctx.fill();
      ctx.fillStyle = "rgba(255,251,235,0.78)"; ctx.beginPath(); ctx.arc(cx, cy, m.s(5.2), 0, Math.PI * 2); ctx.fill();
    };
    const drawPlanet = () => {
      ctx.fillStyle = `rgba(253,224,71,${(inFront ? 0.88 : 0.44).toFixed(3)})`;
      ctx.beginPath(); ctx.arc(m.x(px), m.y(py), m.s(2.4 * (inFront ? 1.08 : 0.85)), 0, Math.PI * 2); ctx.fill();
    };
    if (inFront) { drawSunCore(); drawPlanet(); } else { drawPlanet(); drawSunCore(); }
  }

  // =========================================================================
  // 32. LATE SUMMER RESET (Option B: Horizon Breathe & Arcs)
  // =========================================================================
  function renderLateSummerReset(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.48, Math.max(w, h) * 0.56, [
      [0, "rgba(240,171,252,0.26)"],
      [0.50, "rgba(251,146,60,0.12)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 54, 6, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const cx = m.x(154), cy = m.y(106);

    const dg = ctx.createLinearGradient(0, m.y(70), 0, m.y(106));
    dg.addColorStop(0, "rgba(240,171,252,0.38)");
    dg.addColorStop(1, "rgba(251,146,60,0.14)");
    ctx.fillStyle = dg;
    ctx.beginPath(); ctx.arc(cx, cy, m.s(36), Math.PI, 0, false); ctx.closePath(); ctx.fill();

    if (!reduced) {
      for (let i = 0; i < 2; i++) {
        const u = fract(t / 5.8 + i * 0.5);
        const r = 36 + 38 * Math.pow(u, 0.75);
        const a = 0.28 * smoothstep(0, 0.14, u) * Math.pow(1 - u, 1.85);
        if (a > 0.004) {
          ctx.strokeStyle = `rgba(240,171,252,${a.toFixed(3)})`;
          ctx.lineWidth = Math.max(0.75, m.s(1.0));
          ctx.beginPath(); ctx.arc(cx, cy, m.s(r), Math.PI, 0, false); ctx.stroke();
        }
      }
    }

    ctx.strokeStyle = "rgba(253,186,116,0.28)";
    ctx.lineWidth = Math.max(0.8, m.s(1.1));
    ctx.setLineDash([m.s(4), m.s(5)]);
    ctx.beginPath(); ctx.arc(cx, cy, m.s(36), 0, Math.PI, false); ctx.stroke();
    ctx.setLineDash([]);

    ctx.lineCap = "round";
    if (!reduced) {
      const u = fract(t / 5.8);
      const spread = 8 + 76 * Math.pow(u, 0.72);
      const env = smoothstep(0, 0.15, u) * Math.pow(1 - u, 1.6);
      ctx.strokeStyle = "rgba(240,171,252,0.34)";
      ctx.lineWidth = Math.max(0.8, m.s(1.1));
      ctx.beginPath(); ctx.moveTo(m.x(58), cy); ctx.lineTo(m.x(222), cy); ctx.stroke();
      if (env > 0.01) {
        const hg = ctx.createLinearGradient(m.x(154 - spread), 0, m.x(154 + spread), 0);
        hg.addColorStop(0, "rgba(253,186,116,0)");
        hg.addColorStop(0.25, `rgba(254,215,170,${(0.65 * env).toFixed(3)})`);
        hg.addColorStop(0.5, `rgba(240,171,252,${(0.35 * env).toFixed(3)})`);
        hg.addColorStop(0.75, `rgba(254,215,170,${(0.65 * env).toFixed(3)})`);
        hg.addColorStop(1, "rgba(253,186,116,0)");
        ctx.strokeStyle = hg;
        ctx.lineWidth = Math.max(1.1, m.s(1.5));
        ctx.beginPath();
        ctx.moveTo(m.x(Math.max(58, 154 - spread)), cy);
        ctx.lineTo(m.x(Math.min(222, 154 + spread)), cy);
        ctx.stroke();
      }
    } else {
      ctx.strokeStyle = "rgba(240,171,252,0.40)";
      ctx.lineWidth = Math.max(0.8, m.s(1.1));
      ctx.beginPath(); ctx.moveTo(m.x(58), cy); ctx.lineTo(m.x(222), cy); ctx.stroke();
    }

    ctx.strokeStyle = "rgba(240,171,252,0.18)";
    ctx.lineWidth = Math.max(0.75, m.s(1.0));
    ctx.beginPath(); ctx.moveTo(m.x(94), m.y(152)); ctx.lineTo(m.x(214), m.y(152)); ctx.stroke();
    ctx.strokeStyle = "rgba(253,186,116,0.14)";
    ctx.beginPath(); ctx.moveTo(m.x(118), m.y(166)); ctx.lineTo(m.x(190), m.y(166)); ctx.stroke();
  }

  // =========================================================================
  // 33. AUTUMN SESSIONS (Option A: Breeze Curve Drift)
  // =========================================================================
  function sampleBreeze(u) {
    const k = 1 - u;
    return [k * k * 48 + 2 * k * u * 132 + u * u * 226, k * k * 156 + 2 * k * u * 126 + u * u * 62];
  }

  function drawFacetLeaf(ctx, m, x, y, rotDeg, scale, fillC, fillA, strokeC, strokeA, spineC, spineA) {
    if (strokeA <= 0.004) return;
    ctx.save();
    ctx.translate(m.x(x), m.y(y));
    ctx.rotate((rotDeg * Math.PI) / 180);
    const s = m.s(scale);
    ctx.beginPath();
    ctx.moveTo(0, -24 * s); ctx.lineTo(13 * s, 0); ctx.lineTo(0, 24 * s); ctx.lineTo(-13 * s, 0); ctx.closePath();
    ctx.fillStyle = `rgba(${fillC},${fillA.toFixed(3)})`;
    ctx.strokeStyle = `rgba(${strokeC},${strokeA.toFixed(3)})`;
    ctx.lineWidth = Math.max(0.75, 1.1 * s);
    ctx.fill(); ctx.stroke();
    ctx.strokeStyle = `rgba(${spineC},${spineA.toFixed(3)})`;
    ctx.lineWidth = Math.max(0.65, 0.9 * s);
    ctx.beginPath(); ctx.moveTo(0, -24 * s); ctx.lineTo(0, 24 * s); ctx.stroke();
    ctx.restore();
  }

  const AUTUMN_LEAVES = [
    { x: 168, y: 78, rot: -24, sc: 1.0, fc: "251,191,36", fa: 0.13, stc: "251,191,36", sta: 0.46, spc: "253,230,138", spa: 0.34, ph: 0.08, dy: -16 },
    { x: 122, y: 116, rot: 16, sc: 0.76, fc: "251,146,60", fa: 0.11, stc: "253,186,116", sta: 0.36, spc: "254,215,170", spa: 0.28, ph: 0.42, dy: 4 },
    { x: 202, y: 128, rot: -38, sc: 0.56, fc: "245,158,11", fa: 0.10, stc: "251,191,36", sta: 0.28, spc: "253,230,138", spa: 0.22, ph: 0.76, dy: 34 }
  ];

  function renderAutumn(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.48, Math.max(w, h) * 0.58, [
      [0, "rgba(245,158,11,0.26)"],
      [0.52, "rgba(234,88,12,0.10)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 56, 2, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");

    ctx.strokeStyle = "rgba(251,191,36,0.20)";
    ctx.lineWidth = Math.max(0.75, m.s(1));
    ctx.lineCap = "round";
    ctx.beginPath(); ctx.moveTo(m.x(48), m.y(156)); ctx.quadraticCurveTo(m.x(132), m.y(126), m.x(226), m.y(62)); ctx.stroke();

    if (reduced) {
      for (const l of AUTUMN_LEAVES) {
        drawFacetLeaf(ctx, m, l.x, l.y, l.rot, l.sc, l.fc, l.fa, l.stc, l.sta, l.spc, l.spa);
      }
      return;
    }

    for (const l of AUTUMN_LEAVES) {
      const u = fract(l.ph + t * 0.068);
      const [bx, by] = sampleBreeze(1 - u);
      const env = Math.pow(Math.sin(u * Math.PI), 0.65);
      const rot = l.rot + t * (10 + l.sc * 6) * (l.rot < 0 ? -1 : 1);
      drawFacetLeaf(
        ctx, m, bx, by + l.dy * 0.7 + Math.sin(t * 0.6 + l.ph * 8) * 5,
        rot, l.sc, l.fc, l.fa * env, l.stc, l.sta * env, l.spc, l.spa * env
      );
    }
  }

  // =========================================================================
  // 34. DARKWAVE HALLOWEEN (Option C: Nocturnal Eclipse Embers)
  // =========================================================================
  const HALLOWEEN_EMBERS = [
    { x: 112, p: 0.12, c: "251,146,60", r: 1.2 },
    { x: 196, p: 0.44, c: "192,132,252", r: 1.3 },
    { x: 142, p: 0.76, c: "254,215,170", r: 1.1 },
    { x: 178, p: 0.28, c: "249,115,22", r: 1.1 }
  ];

  function renderHalloween(ctx, w, h, isSquare, t, reduced) {
    fillRadialGlow(ctx, isSquare ? w * 0.5 : w * 0.78, isSquare ? h * 0.5 : h * 0.48, Math.max(w, h) * 0.56, [
      [0, "rgba(249,115,22,0.28)"],
      [0.52, "rgba(168,85,247,0.14)"],
      [1, "rgba(0,0,0,0)"]
    ]);
    const m = isSquare
      ? createMapper(w, h, 56, -2, 200, 200, "meet", "mid")
      : createMapper(w, h, 0, 0, 240, 200, "meet", "max");
    const cx = m.x(156), cy = m.y(98);

    const breath = reduced ? 0 : 0.08 * Math.sin(t * 0.75);
    const cg = ctx.createRadialGradient(cx, cy, m.s(26), cx, cy, m.s(56));
    cg.addColorStop(0, `rgba(251,146,60,${(0.52 + breath).toFixed(3)})`);
    cg.addColorStop(0.45, `rgba(249,115,22,${(0.22 + breath * 0.5).toFixed(3)})`);
    cg.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = cg;
    ctx.beginPath(); ctx.arc(cx, cy, m.s(56), 0, Math.PI * 2); ctx.fill();

    ctx.strokeStyle = "rgba(249,115,22,0.24)";
    ctx.lineWidth = m.s(4);
    ctx.beginPath(); ctx.arc(cx, cy, m.s(34), 0, Math.PI * 2); ctx.stroke();

    ctx.strokeStyle = "rgba(251,146,60,0.72)";
    ctx.lineWidth = Math.max(1, m.s(1.5));
    ctx.beginPath(); ctx.arc(cx, cy, m.s(32), 0, Math.PI * 2); ctx.stroke();

    ctx.fillStyle = "#160822";
    ctx.beginPath(); ctx.arc(m.x(161), m.y(95), m.s(30), 0, Math.PI * 2); ctx.fill();

    const tw = reduced ? 1 : (0.72 + 0.28 * Math.sin(t * 0.85));
    ctx.fillStyle = `rgba(192,132,252,${(0.48 * tw).toFixed(3)})`;
    ctx.beginPath(); ctx.arc(m.x(104), m.y(60), m.s(1.5), 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = `rgba(251,146,60,${(0.50 * (1.5 - tw * 0.5)).toFixed(3)})`;
    ctx.beginPath(); ctx.arc(m.x(206), m.y(138), m.s(1.4), 0, Math.PI * 2); ctx.fill();

    if (!reduced) {
      for (const e of HALLOWEEN_EMBERS) {
        const u = fract(e.p + t * 0.055);
        const y = 172 - u * 145;
        const x = e.x + Math.sin(t * 0.45 + e.p * 9) * 6;
        ctx.fillStyle = `rgba(${e.c},${(0.48 * Math.sin(u * Math.PI)).toFixed(3)})`;
        ctx.beginPath(); ctx.arc(m.x(x), m.y(y), m.s(e.r), 0, Math.PI * 2); ctx.fill();
      }
    }
  }

  // =========================================================================
  // RENDERER REGISTRY (ALL 34 LOCKED SLEEVES)
  // =========================================================================
  const RENDERERS = {
    rainy_day: renderRainyDay,
    snow_day: renderSnowDay,
    storm_night: renderStormNight,
    sunny_day: renderSunnyDay,
    drive: renderDrive,
    late_night: renderLateNight,
    forgotten_gems: renderForgottenGems,
    decade_80s: renderDecade80s,
    morning: renderMorning,
    focus: renderFocus,
    evening_unwind: renderEveningUnwind,
    dinner_groove: renderDinnerGroove,
    friday_night: renderFridayNight,
    sunday_morning: renderSundayMorning,
    fresh_arrivals: renderFreshArrivals,
    decade_90s: renderDecade90s,
    decade_2000s: renderDecade2000s,
    conservative: renderConservative,
    balanced: renderBalanced,
    adventurous: renderAdventurous,
    curated_mix: renderCuratedMix,
    winter_holiday: renderWinterHoliday,
    new_years_eve: renderNewYearsEve,
    cozy_winter: renderCozyWinter,
    lunar_new_year: renderLunarNewYear,
    valentines: renderValentines,
    carnival: renderCarnival,
    celtic_spring: renderCelticSpring,
    spring: renderSpring,
    summer: renderSummer,
    summer_solstice: renderSummerSolstice,
    late_summer_reset: renderLateSummerReset,
    autumn: renderAutumn,
    halloween: renderHalloween
  };

  // =========================================================================
  // ZERO-WORK-WHEN-IDLE RUNTIME ENGINE
  // =========================================================================
  const registry = new Map();
  const runningSet = new Set();
  let rafId = null;
  let lastFrameNow = null;
  let tabHidden = typeof document !== "undefined" && document.visibilityState === "hidden";

  const reducedMql = typeof window.matchMedia === "function"
    ? window.matchMedia("(prefers-reduced-motion: reduce)")
    : null;
  let reducedMotion = Boolean(reducedMql && reducedMql.matches);

  function sizeCanvas(entry) {
    const rect = entry.canvas.getBoundingClientRect();
    const cw = Math.round(rect.width);
    const ch = Math.round(rect.height);
    entry.hasSize = cw > 0 && ch > 0;
    if (!entry.hasSize) return false;

    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const bw = Math.max(1, Math.round(cw * dpr));
    const bh = Math.max(1, Math.round(ch * dpr));
    if (entry.canvas.width !== bw || entry.canvas.height !== bh) {
      entry.canvas.width = bw;
      entry.canvas.height = bh;
    }
    entry.canvas._cssW = cw;
    entry.canvas._cssH = ch;
    entry.canvas._dpr = dpr;
    return true;
  }

  function drawEntry(entry, tSec, forceReduced) {
    const ctx = entry.ctx;
    const cw = entry.canvas._cssW;
    const ch = entry.canvas._cssH;
    const dpr = entry.canvas._dpr || 1;
    if (!ctx || !cw || !ch) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, cw, ch);
    const renderer = RENDERERS[entry.slug] || RENDERERS.curated_mix;
    renderer(ctx, cw, ch, entry.isSquare, tSec, Boolean(forceReduced));
  }

  function stopLoop() {
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    lastFrameNow = null;
  }

  function tick(now) {
    rafId = null;
    if (tabHidden || reducedMotion || runningSet.size === 0) {
      lastFrameNow = null;
      return;
    }

    const rawDt = lastFrameNow === null ? 0 : (now - lastFrameNow) / 1000;
    lastFrameNow = now;
    const dt = Math.min(Math.max(rawDt, 0), 0.1);

    for (const entry of runningSet) {
      if (!entry.canvas.isConnected) {
        unregisterCanvas(entry.canvas);
        continue;
      }
      if (!entry.canvas._cssW || !entry.canvas._cssH) {
        if (!sizeCanvas(entry)) continue;
      }
      entry.elapsedSec += dt;
      drawEntry(entry, entry.elapsedSec, false);
    }

    if (!tabHidden && !reducedMotion && runningSet.size > 0) {
      rafId = requestAnimationFrame(tick);
    } else {
      lastFrameNow = null;
    }
  }

  function ensureLoop() {
    if (rafId !== null || tabHidden || reducedMotion || runningSet.size === 0) return;
    lastFrameNow = performance.now();
    rafId = requestAnimationFrame(tick);
  }

  function unbindHover(entry) {
    if (!entry.hoverBound || !entry.host) return;
    entry.host.removeEventListener("pointerenter", entry.onPointerEnter);
    entry.host.removeEventListener("pointerleave", entry.onPointerLeave);
    entry.host.removeEventListener("focusin", entry.onFocusIn);
    entry.host.removeEventListener("focusout", entry.onFocusOut);
    entry.hoverBound = false;
    entry.host = null;
    entry.hovered = false;
    entry.focused = false;
  }

  function syncHoverBinding(entry) {
    if (!entry.hoverAttr) {
      unbindHover(entry);
      return;
    }
    const nextHost = entry.canvas.closest("[data-mix-sleeve-host]") || entry.canvas.parentElement;
    if (entry.hoverBound && entry.host === nextHost) return;
    unbindHover(entry);
    if (!nextHost) return;
    entry.host = nextHost;
    entry.hoverBound = true;
    nextHost.addEventListener("pointerenter", entry.onPointerEnter);
    nextHost.addEventListener("pointerleave", entry.onPointerLeave);
    nextHost.addEventListener("focusin", entry.onFocusIn);
    nextHost.addEventListener("focusout", entry.onFocusOut);
  }

  function syncAttributes(entry) {
    const ds = entry.canvas.dataset;
    const nextSlug = canonicalSlug(ds.mixSleeve);
    const nextSquare = ds.mixLayout === "square";
    const nextActive = ds.mixActive === "true";
    const nextHover = ds.mixHover === "true";
    const visualChanged = nextSlug !== entry.slug || nextSquare !== entry.isSquare;

    entry.slug = nextSlug;
    entry.isSquare = nextSquare;
    entry.activeAttr = nextActive;
    entry.hoverAttr = nextHover;
    entry.stage = entry.canvas.closest(".mix-sleeve-stage");
    syncHoverBinding(entry);

    if (visualChanged && entry.running) {
      sizeCanvas(entry);
      drawEntry(entry, entry.elapsedSec, false);
    }
  }

  function shouldRun(entry) {
    return (
      !reducedMotion &&
      entry.canvas.isConnected &&
      entry.visible &&
      (entry.activeAttr || (entry.hoverAttr && (entry.hovered || entry.focused)))
    );
  }

  function reconcileEntry(entry) {
    if (!entry.canvas.isConnected) {
      unregisterCanvas(entry.canvas);
      return;
    }
    const want = shouldRun(entry);
    if (want && !entry.running) {
      if (!sizeCanvas(entry)) return;
      entry.elapsedSec = 0;
      drawEntry(entry, 0, false);
      entry.running = true;
      if (entry.stage) entry.stage.dataset.animating = "true";
      runningSet.add(entry);
      ensureLoop();
    } else if (!want && entry.running) {
      entry.running = false;
      entry.elapsedSec = 0;
      if (entry.stage) delete entry.stage.dataset.animating;
      runningSet.delete(entry);
      if (runningSet.size === 0) stopLoop();
    }
  }

  function reconcileAll() {
    for (const entry of Array.from(registry.values())) {
      syncAttributes(entry);
      reconcileEntry(entry);
    }
    if (runningSet.size === 0 || reducedMotion || tabHidden) {
      stopLoop();
    } else {
      ensureLoop();
    }
  }

  const io = typeof IntersectionObserver !== "undefined"
    ? new IntersectionObserver((entries) => {
      for (const item of entries) {
        const entry = registry.get(item.target);
        if (!entry) continue;
        entry.visible = Boolean(item.isIntersecting);
        if (entry.visible && !entry.hasSize) sizeCanvas(entry);
        reconcileEntry(entry);
      }
    }, { threshold: 0.01 })
    : null;

  const ro = typeof ResizeObserver !== "undefined"
    ? new ResizeObserver((entries) => {
      for (const item of entries) {
        const entry = registry.get(item.target);
        if (!entry) continue;
        const ok = sizeCanvas(entry);
        if (ok && entry.running) {
          drawEntry(entry, entry.elapsedSec, false);
        }
        reconcileEntry(entry);
      }
    })
    : null;

  function registerCanvas(canvas) {
    if (!canvas || canvas.tagName !== "CANVAS" || !canvas.hasAttribute("data-mix-sleeve")) return null;
    let entry = registry.get(canvas);
    if (entry) {
      syncAttributes(entry);
      reconcileEntry(entry);
      return entry;
    }

    entry = {
      canvas,
      ctx: canvas.getContext("2d"),
      stage: canvas.closest(".mix-sleeve-stage"),
      host: null,
      hoverBound: false,
      hovered: false,
      focused: false,
      visible: io === null,
      hasSize: false,
      running: false,
      elapsedSec: 0,
      slug: "curated_mix",
      isSquare: false,
      activeAttr: false,
      hoverAttr: false,
      onPointerEnter: null,
      onPointerLeave: null,
      onFocusIn: null,
      onFocusOut: null
    };

    entry.onPointerEnter = (evt) => {
      if (evt && evt.pointerType === "touch") return;
      entry.hovered = true;
      reconcileEntry(entry);
    };
    entry.onPointerLeave = (evt) => {
      if (evt && evt.pointerType === "touch") return;
      entry.hovered = false;
      reconcileEntry(entry);
    };
    entry.onFocusIn = (evt) => {
      const target = evt && evt.target;
      let isFocusVisible = false;
      if (target && typeof target.matches === "function") {
        try {
          isFocusVisible = target.matches(":focus-visible");
        } catch (_) {
          isFocusVisible = false;
        }
      }
      if (!isFocusVisible) return;
      entry.focused = true;
      reconcileEntry(entry);
    };
    entry.onFocusOut = (evt) => {
      if (entry.host && evt && evt.relatedTarget && entry.host.contains(evt.relatedTarget)) return;
      entry.focused = false;
      reconcileEntry(entry);
    };

    registry.set(canvas, entry);
    sizeCanvas(entry);
    syncAttributes(entry);
    if (io) io.observe(canvas);
    if (ro) ro.observe(canvas);
    reconcileEntry(entry);
    return entry;
  }

  function unregisterCanvas(canvas) {
    const entry = registry.get(canvas);
    if (!entry) return;
    if (entry.running) {
      entry.running = false;
      runningSet.delete(entry);
      if (runningSet.size === 0) stopLoop();
    }
    if (entry.stage) delete entry.stage.dataset.animating;
    unbindHover(entry);
    if (io) io.unobserve(canvas);
    if (ro) ro.unobserve(canvas);
    registry.delete(canvas);
  }

  function scanTree(rootNode) {
    if (!rootNode || rootNode.nodeType !== 1) return;
    if (rootNode.tagName === "CANVAS" && rootNode.hasAttribute("data-mix-sleeve")) {
      registerCanvas(rootNode);
      return;
    }
    const list = rootNode.querySelectorAll ? rootNode.querySelectorAll("canvas[data-mix-sleeve]") : [];
    for (const c of list) registerCanvas(c);
  }

  function pruneTree(rootNode) {
    if (!rootNode || rootNode.nodeType !== 1) return;
    if (rootNode.tagName === "CANVAS" && registry.has(rootNode)) {
      unregisterCanvas(rootNode);
      return;
    }
    const list = rootNode.querySelectorAll ? rootNode.querySelectorAll("canvas[data-mix-sleeve]") : [];
    for (const c of list) unregisterCanvas(c);
  }

  function scanAll() {
    if (typeof document === "undefined") return;
    for (const c of Array.from(registry.keys())) {
      if (!c.isConnected) unregisterCanvas(c);
    }
    const list = document.querySelectorAll("canvas[data-mix-sleeve]");
    for (const c of list) registerCanvas(c);
  }

  if (typeof MutationObserver !== "undefined" && typeof document !== "undefined") {
    const mo = new MutationObserver((mutations) => {
      for (const mut of mutations) {
        if (mut.type === "childList") {
          for (const node of mut.removedNodes) pruneTree(node);
          for (const node of mut.addedNodes) scanTree(node);
        } else if (mut.type === "attributes" && mut.target && mut.target.tagName === "CANVAS") {
          if (mut.target.hasAttribute("data-mix-sleeve")) {
            registerCanvas(mut.target);
          } else {
            unregisterCanvas(mut.target);
          }
        }
      }
    });

    let observing = false;
    const startObserving = () => {
      if (observing) return;
      const target = document.documentElement || document.body;
      if (!target) return;
      observing = true;
      mo.observe(target, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ["data-mix-active", "data-mix-sleeve", "data-mix-layout", "data-mix-hover"]
      });
      scanAll();
    };

    if (document.readyState === "loading") {
      document.addEventListener("DOMContentLoaded", startObserving, { once: true });
    } else {
      startObserving();
    }
  }

  if (reducedMql) {
    const onReducedChange = (e) => {
      reducedMotion = Boolean(e.matches);
      reconcileAll();
    };
    if (typeof reducedMql.addEventListener === "function") {
      reducedMql.addEventListener("change", onReducedChange);
    } else if (typeof reducedMql.addListener === "function") {
      reducedMql.addListener(onReducedChange);
    }
  }

  if (typeof document !== "undefined") {
    document.addEventListener("visibilitychange", () => {
      tabHidden = document.visibilityState === "hidden";
      if (tabHidden) {
        stopLoop();
      } else if (!reducedMotion && runningSet.size > 0) {
        ensureLoop();
      }
    });

    if (document.fonts && document.fonts.ready) {
      document.fonts.ready.then(() => {
        if (runningSet.size === 0 || reducedMotion) return;
        for (const entry of runningSet) {
          sizeCanvas(entry);
          drawEntry(entry, entry.elapsedSec, false);
        }
      });
    }
  }

  window.__soulbeetMixAnim = {
    stats() {
      return {
        registered: registry.size,
        running: runningSet.size,
        rafActive: rafId !== null,
        reducedMotion,
        tabHidden,
        slugCount: Object.keys(RENDERERS).length
      };
    },
    renderAt(canvas, tMs) {
      if (!canvas || canvas.tagName !== "CANVAS") return false;
      const entry = registerCanvas(canvas);
      if (!entry) return false;
      if (!sizeCanvas(entry)) return false;
      drawEntry(entry, (Number(tMs) || 0) / 1000, false);
      return true;
    },
    refresh() {
      scanAll();
      reconcileAll();
    }
  };
})();
