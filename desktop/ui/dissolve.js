// The Done dissolve: a port of DoneDissolve.swift. The row's lettering is drawn once onto a canvas,
// swept away along an uneven edge, and released as specks that drift toward the Done key.
"use strict";

const Dissolve = (() => {
  const CHECK_TIME = 90;     // ms before the dissolve starts, so the key's tick is seen
  const DURATION = 400;      // ms
  const CONFIRMED = "#91E6BE";
  const BRIGHT = "#F4F4F2";

  const ripple = (y) => 0.023 * Math.sin(11 * y) + 0.015 * Math.sin(29 * y) + 0.009 * Math.sin(67 * y);

  // Draws what the row shows, from its own elements: text, the branch icon and the confirmed key.
  function still(fg, scale) {
    const box = fg.getBoundingClientRect();
    const canvas = document.createElement("canvas");
    canvas.width = Math.ceil(box.width * scale);
    canvas.height = Math.ceil(box.height * scale);
    const ctx = canvas.getContext("2d");
    ctx.scale(scale, scale);

    for (const el of fg.querySelectorAll("[data-ink]")) {
      const r = el.getBoundingClientRect();
      const x = r.left - box.left, y = r.top - box.top;
      const style = getComputedStyle(el);
      if (el.dataset.ink === "text") {
        ctx.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
        ctx.fillStyle = style.color;
        ctx.textBaseline = "alphabetic";
        let text = el.textContent;
        const width = r.width + 0.5;
        if (ctx.measureText(text).width > width) {
          while (text.length && ctx.measureText(text + "…").width > width) text = text.slice(0, -1);
          text += "…";
        }
        const m = ctx.measureText(text);
        const ascent = m.fontBoundingBoxAscent ?? parseFloat(style.fontSize) * 0.8;
        const descent = m.fontBoundingBoxDescent ?? parseFloat(style.fontSize) * 0.2;
        ctx.fillText(text, x, y + r.height / 2 + (ascent - descent) / 2);
      } else if (el.dataset.ink === "branch") {
        const u = r.width / 16;
        ctx.save();
        ctx.translate(x, y);
        ctx.strokeStyle = style.color;
        ctx.lineWidth = 1.5 * u;
        ctx.lineCap = ctx.lineJoin = "round";
        ctx.beginPath();
        for (const [cx, cy] of [[4.25, 3.25], [11.75, 3.25], [4.25, 12.75]]) {
          ctx.moveTo((cx + 1.5) * u, cy * u);
          ctx.arc(cx * u, cy * u, 1.5 * u, 0, Math.PI * 2);
        }
        ctx.moveTo(4.25 * u, 4.75 * u); ctx.lineTo(4.25 * u, 11.25 * u);
        ctx.moveTo(11.75 * u, 4.75 * u); ctx.lineTo(11.75 * u, 6 * u);
        ctx.quadraticCurveTo(11.75 * u, 7.75 * u, 10 * u, 7.75 * u);
        ctx.lineTo(6 * u, 7.75 * u);
        ctx.quadraticCurveTo(4.25 * u, 7.75 * u, 4.25 * u, 9.5 * u);
        ctx.stroke();
        ctx.restore();
      } else if (el.dataset.ink === "key") {
        ctx.save();
        ctx.beginPath();
        ctx.roundRect(x + 0.5, y + 0.5, r.width - 1, r.height - 1, 6);
        ctx.fillStyle = "#203D34";
        ctx.fill();
        ctx.strokeStyle = "rgba(145, 230, 190, .32)";
        ctx.stroke();
        const s = 17, cx = x + (r.width - s) / 2, cy = y + (r.height - s) / 2, u = s / 24;
        ctx.beginPath();
        ctx.moveTo(cx + 5 * u, cy + 12 * u); ctx.lineTo(cx + 9 * u, cy + 16 * u); ctx.lineTo(cx + 19 * u, cy + 6 * u);
        ctx.strokeStyle = CONFIRMED;
        ctx.lineWidth = 1.7;
        ctx.lineCap = ctx.lineJoin = "round";
        ctx.stroke();
        ctx.restore();
      }
    }
    return { canvas, width: box.width, height: box.height };
  }

  // Roughly one sample per 2px square, skipping transparent pixels and the key's dark fill.
  function specks(image) {
    const w = Math.ceil(image.width / 2), h = Math.ceil(image.height / 2);
    const small = document.createElement("canvas");
    small.width = w; small.height = h;
    const ctx = small.getContext("2d");
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(image.canvas, 0, 0, w, h);
    const data = ctx.getImageData(0, 0, w, h).data;
    let seed = 17;
    const random = () => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return seed / 0xFFFFFFFF;
    };
    const points = [];
    for (let i = 0; i < w * h; i++) {
      // The Swift version reads premultiplied green.
      if (data[4 * i + 1] * data[4 * i + 3] / 255 <= 44) continue;
      const x = ((i % w) + random()) / w;
      const y = (Math.floor(i / w) + random()) / h;
      const key = x > 0.85;
      const cluster = Math.sin(x * 51 + y * 4) * Math.cos(y * 14 - x * 7);
      const weight = random() ** 3;
      const start = 0.39 * x + 0.08 * random() + (key ? 0.19 : ripple(y));
      points.push({
        x, y, start: Math.max(0, start),
        drift: -22 + random() * 100 + 22 * cluster,
        lift: random() * 53 - 29 + 10 * cluster,
        radius: 0.42 + weight * 1.36,
        life: 0.63 + 0.23 * random() + 0.14 * weight,
        brightness: 0.54 + 0.27 * random() + 0.19 * weight,
        mint: key || random() < 0.32,
      });
    }
    return points;
  }

  function frame(ctx, image, points, progress, scale) {
    const { width, height } = image;
    ctx.setTransform(scale, 0, 0, scale, 0, 0);
    ctx.clearRect(0, 0, width + 32, height + 32);
    ctx.translate(16, 16);

    // Sweep across the type first. Keep the key intact until the dust arrives.
    const ink = Math.max(0, Math.min(1, (0.66 - progress) / 0.13));
    if (ink > 0) {
      ctx.save();
      ctx.beginPath();
      ctx.moveTo(width, 0);
      for (let line = 0; line <= Math.ceil(height); line++) {
        const edge = (progress - 0.05 - ripple(line / height)) / 0.39;
        ctx.lineTo(Math.min(0.85, Math.max(0, edge)) * width, line);
      }
      ctx.lineTo(width, height);
      ctx.closePath();
      ctx.clip();
      ctx.globalAlpha = ink;
      ctx.drawImage(image.canvas, 0, 0, width, height);
      ctx.restore();
    }

    const tx = width - 22, ty = height - 10;
    for (const p of points) {
      const t = (progress - p.start) / ((1 - p.start) * p.life);
      if (!(t > 0 && t < 1)) continue;
      const ox = p.x * width, oy = p.y * height;
      // Ease each flight on its own so late flecks still land softly.
      const travel = t * t * (3 - 2 * t);
      const arc = Math.sin(travel * Math.PI);
      const pull = travel * travel;
      const isKey = p.x > 0.85;
      const x = ox + (isKey ? (p.drift - 50) * travel * 0.65 : p.drift * arc + (tx - ox) * pull);
      const bend = (0.46 - p.y) * height * 0.48 + 6 * Math.sin(x * 0.035);
      const y = oy + (p.lift + bend) * arc + (ty - oy) * pull;
      const r = p.radius * (1 - 0.53 * t);
      const clearance = Math.min(x, width - x, y, height - y);
      const feather = Math.max(0, Math.min(1, (clearance + 14) / 12));
      ctx.globalAlpha = Math.max(0, p.brightness * Math.min(1, t * 10) * (1 - travel * travel) * feather);
      ctx.fillStyle = p.mint ? CONFIRMED : BRIGHT;
      ctx.beginPath();
      ctx.arc(x, y, r, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.globalAlpha = 1;
  }

  // Runs the dissolve over the row's foreground. The row element must stay in the page.
  function run(row) {
    const fg = row.querySelector(".fg");
    if (!fg) return;
    const scale = window.devicePixelRatio || 1;
    const image = still(fg, scale);
    if (!image.width || !image.height) return;
    const points = specks(image);
    const canvas = document.createElement("canvas");
    canvas.className = "dust";
    canvas.width = Math.ceil((image.width + 32) * scale);
    canvas.height = Math.ceil((image.height + 32) * scale);
    canvas.style.width = `${image.width + 32}px`;
    canvas.style.height = `${image.height + 32}px`;
    const rowBox = row.getBoundingClientRect(), fgBox = fg.getBoundingClientRect();
    canvas.style.left = `${fgBox.left - rowBox.left - 16}px`;
    canvas.style.top = `${fgBox.top - rowBox.top - 16}px`;
    row.appendChild(canvas);
    row.classList.add("dissolving");
    const ctx = canvas.getContext("2d");
    const start = performance.now();
    const tick = (now) => {
      const progress = (now - start) / DURATION;
      if (progress >= 1 || !canvas.isConnected) return canvas.remove();
      frame(ctx, image, points, progress, scale);
      requestAnimationFrame(tick);
    };
    frame(ctx, image, points, 0, scale);
    requestAnimationFrame(tick);
  }

  return { run, CHECK_TIME, DURATION };
})();
