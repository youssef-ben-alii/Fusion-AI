'use strict';
// The threads: from each agent, through the project, into each part. They gather and slip under the edge of the bubbles.
const Fibers = (() => {
  const cv = document.getElementById('cv'), x = cv.getContext('2d');
  const still = matchMedia('(prefers-reduced-motion:reduce)').matches;
  const EACH = 34, STEPS = 40;
  let W = 0, H = 0, tall = false, G = {}, threads = [], team = [], parts = 0, moves = [], quiet = false;
  // The pointer: where the light is, how strong, and how far the threads near it are pulled.
  const REACH = 150, aim = [0, 0], light = { x: 0, y: 0, on: 0, want: 0, dx: 0, dy: 0, vx: 0, vy: 0, live: false };
  let seed = 7;
  const rnd = () => (seed = seed * 16807 % 2147483647) / 2147483647;

  function layout() {
    const s = document.getElementById('stage');
    W = s.clientWidth; H = s.clientHeight; tall = W < H * 1.05 || W < 760;
    s.classList.toggle('tall', tall);
    const d = Math.min(devicePixelRatio || 1, 1.5);
    cv.width = W * d; cv.height = H * d; x.setTransform(d, 0, 0, d, 0, 0);
    G = tall ? { a0: 176, a1: H - 128, c: W / 2, span: W / 2 - 36 }
      : { a0: Math.min(212, W * .17 + 16), a1: W - Math.min(268, W * .24), c: H / 2 + 6, span: Math.min((H - 300) / 2, 330) };
    return tall;
  }
  const at = (u, off) => { const a = G.a0 + (G.a1 - G.a0) * u; return tall ? [G.c + off, a] : [a, G.c + off]; };
  const lane = (i, n) => n < 2 ? 0 : (i / (n - 1) * 2 - 1) * G.span;

  /** How wide a bubble can be when n of them share a side. */
  const size = n => Math.min(tall ? 44 : 56, Math.max(26, (n > 1 ? 2 * G.span / (n - 1) : 99) - 8));

  /** team: [{id, color}], parts: how many. */
  function weave(newTeam, newParts) {
    team = newTeam; parts = newParts; seed = 7; threads = [];
    team.forEach((_, r) => {
      for (let k = 0; k < EACH; k++) {
        threads.push({ r, t: parts ? (k + r) % parts : -1, a: rnd() * 2 - 1, b: rnd() * 2 - 1, end: rnd() * 2 - 1, p: rnd() * 6.28, m: [rnd(), rnd()] });
      }
    });
  }

  /** Where a thread is at u: 0 in the agent's bubble, .5 in the project, 1 in the part's bubble. */
  function point(f, u, T, hot) {
    const first = u < .5, v = Math.min(1, Math.abs(u - .5) * 2); // 1 in the bubble, 0 in the middle
    const open = Math.sin(Math.PI * v), ease = v * v * (3 - 2 * v);
    const home = first ? lane(f.r, team.length) : f.t < 0 ? f.end * G.span : lane(f.t, parts);
    const room = G.span / Math.max(first ? team.length : parts || 1, 2);
    const loose = !first && f.t < 0;
    let o = home * ease + (first ? f.a : f.b) * (open ** 1.3 * (20 + room * .75) + size(first ? team.length : parts) * .16);
    o += Math.sin(f.p + v * 5 + T * .7) * (hot ? 9 : 5) * open;
    const p = at(loose ? .5 + (u - .5) * (.62 + .3 * Math.abs(f.b)) : u, o);
    if (light.on > .01 && !still) {
      const dx = p[0] - light.x, dy = p[1] - light.y, k = Math.exp(-(dx * dx + dy * dy) / 9800) * open * light.on;
      if (k > .01) { p[0] += light.dx * k; p[1] += light.dy * k; }
    }
    return p;
  }

  function trace(list, T, hot) {
    x.beginPath();
    for (const f of list) for (let k = 0; k <= STEPS; k++) { const p = point(f, k / STEPS, T, hot); k ? x.lineTo(...p) : x.moveTo(...p); }
    x.stroke();
  }

  /** The light glides after the pointer. The pull follows its speed and swings back softly. Returns true while something moves. */
  function follow(ms) {
    const L = light, s = Math.min(ms, 50) / 1000, ease = 1 - Math.exp(-s * 11), was = [L.x, L.y];
    if (L.on < .02 && L.want) [L.x, L.y] = aim; // it lights up where the pointer is, without a jump
    else { L.x += (aim[0] - L.x) * ease; L.y += (aim[1] - L.y) * ease; }
    L.on += (L.want - L.on) * (1 - Math.exp(-s * (L.want ? 7 : 3.5)));
    const pull = (v, d, move) => { const goal = Math.max(-26, Math.min(26, move / (s || 1) * .045)); return v + ((goal - d) * 90 - v * 11) * s; };
    L.vx = pull(L.vx, L.dx, L.x - was[0]); L.vy = pull(L.vy, L.dy, L.y - was[1]);
    L.dx += L.vx * s; L.dy += L.vy * s;
    return L.on > .02 && (Math.hypot(aim[0] - L.x, aim[1] - L.y) > .5 || Math.hypot(L.dx, L.dy, L.vx * .1, L.vy * .1) > .2) || Math.abs(L.want - L.on) > .02;
  }

  /** The threads near the pointer catch the light, brightest in the middle. */
  function shine(T) {
    if (light.on < .02) return;
    const near = threads.filter(f => { for (let k = 0; k <= STEPS; k += 4) { const p = point(f, k / STEPS, T, false); if (Math.hypot(p[0] - light.x, p[1] - light.y) < REACH + 40) return true; } });
    const g = x.createRadialGradient(light.x, light.y, 0, light.x, light.y, REACH);
    g.addColorStop(0, 'rgba(236,242,255,.95)'); g.addColorStop(.35, 'rgba(176,204,255,.5)'); g.addColorStop(1, 'rgba(120,160,255,0)');
    x.save(); x.beginPath(); x.arc(light.x, light.y, REACH, 0, 7); x.clip();
    x.strokeStyle = g; x.globalAlpha = .75 * light.on; x.lineWidth = 1; trace(near, T, false);
    x.restore();
  }

  function paint(T) {
    if (!W) return;
    x.globalCompositeOperation = 'source-over'; x.clearRect(0, 0, W, H); x.globalCompositeOperation = 'lighter';
    const beat = .5 + .5 * Math.sin(T * 2.4), A = at(0, 0), B = at(1, 0);
    team.forEach((who, r) => {
      const g = x.createLinearGradient(...A, ...B);
      g.addColorStop(0, who.color); g.addColorStop(.3, who.color); g.addColorStop(.5, '#7f93ff'); g.addColorStop(.72, '#36e0ee'); g.addColorStop(1, '#27c3b0');
      const mine = threads.filter(f => f.r === r);
      const lit = f => moves.some(m => (m.r === r || m.r === null) && (m.t === null || m.t === f.t));
      x.strokeStyle = g;
      for (const hot of [false, true]) {
        const some = mine.filter(f => lit(f) === hot);
        if (!some.length) continue;
        if (hot) { x.lineWidth = 5; x.globalAlpha = .05 + .05 * beat; trace(some, T, hot); }
        x.lineWidth = hot ? 1.3 : .8; x.globalAlpha = hot ? .6 + .3 * beat : .3; trace(some, T, hot);
        x.beginPath();
        for (const f of some) for (const m of f.m) { const u = (m + (still ? 0 : T * .011)) % 1, p = point(f, u, T, hot); x.moveTo(p[0] + 1.3, p[1]); x.arc(...p, 1.3, 0, 7); }
        x.fillStyle = '#bfeaff'; x.globalAlpha = .8; x.fill();
      }
    });
    shine(T);
    const c = at(.5, 0), R = tall ? 34 : 40, live = moves.length ? 1 : .35, glow = x.createRadialGradient(...c, 0, ...c, R * 3.4);
    glow.addColorStop(0, `rgba(132,150,255,${.42 + .14 * beat * live})`); glow.addColorStop(.4, 'rgba(98,84,255,.13)'); glow.addColorStop(1, 'rgba(90,60,255,0)');
    x.globalAlpha = 1; x.fillStyle = glow; x.beginPath(); x.arc(...c, R * 3.4, 0, 7); x.fill();
    x.lineWidth = 1.4;
    [[1.22, .5, '#f02bea'], [1.42, -.34, '#36e0ee'], [1.62, .22, '#8fa4ff']].forEach(([size, turn, color], i) => {
      const a = (still ? 1 : T) * turn * (.6 + live) + i * 2.1;
      x.strokeStyle = color; x.globalAlpha = .5; x.beginPath(); x.arc(...c, R * size, a, a + 1.5 + i * .4); x.stroke();
    });
    for (const m of moves) {
      const some = threads.filter(f => (m.r === null || f.r === m.r) && (m.t === null || f.t === m.t)).slice(0, 8);
      some.forEach((f, k) => {
        const z = (k / some.length + T * (.15 + .03 * (k % 3))) % 1, u = m.a + (m.b - m.a) * z, p = point(f, u, T, true), s = Math.min(1, Math.sin(Math.PI * z) * 3);
        x.fillStyle = m.c; x.globalAlpha = .2 * s; x.beginPath(); x.arc(...p, 10, 0, 7); x.fill();
        x.globalAlpha = s; x.beginPath(); x.arc(...p, k % 3 ? 2.6 : 4.4, 0, 7); x.fill();
      });
    }
    x.globalAlpha = 1;
  }

  // Nothing going on: fewer pictures per second, to leave the PC alone.
  let last = 0;
  function frame(n) {
    requestAnimationFrame(frame);
    const wait = light.live ? 15 : moves.length ? 32 : document.hasFocus() ? 48 : 200;
    if (document.hidden || quiet || n - last < wait) return;
    light.live = follow(n - last); last = n; paint(n / 1000);
  }
  addEventListener('pointermove', e => { aim[0] = e.clientX; aim[1] = e.clientY; light.want = 1; light.live = true; });
  document.addEventListener('pointerleave', () => { light.want = 0; light.live = true; });
  requestAnimationFrame(frame);

  return {
    layout, weave, at, lane, size, paint,
    get tall() { return tall; },
    get middle() { return G.c; },
    /** What moves now: {r: agent or null, t: part or null, a: from, b: to, c: color} */
    move(list) { moves = list; if (still) paint(0); },
    /** Go into a bubble, or back out. */
    zoom(p) { cv.style.transformOrigin = p ? `${p[0]}px ${p[1]}px` : cv.style.transformOrigin; cv.style.transform = p ? 'scale(2.4)' : ''; clearTimeout(this.t); quiet = false; if (p) this.t = setTimeout(() => quiet = true, 900); },
  };
})();
