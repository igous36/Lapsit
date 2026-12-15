// Handwritten wordmark

export const WORDMARK_HEIGHT = 26;

export const wordmarkWrite = {
  delay: 200,
  ease: 'cubic-bezier(0.42, 0, 0.38, 1)',
  crossEase: 'ease-out',
  dotEase: 'cubic-bezier(0.3, 1.6, 0.5, 1)',
  lapsit: { main: [0, 1100] as const, dot: [1130, 200] as const, cross: [1230, 200] as const },
};

export interface MarkStroke {
  d: string;
  write: readonly [number, number];
  ease?: string;
}

export interface Mark {
  viewBox: { x: number; y: number; w: number; h: number };
  stroke: number;
  strokes: readonly MarkStroke[];
  dot?: { cx: number; cy: number; k: number; write: readonly [number, number] };
  label: string;
}

const W = wordmarkWrite;

export const LAPSIT: Mark = {
  viewBox: { x: 44, y: 22, w: 486, h: 190 },
  stroke: 16,
  strokes: [
    {
      d: 'M130 98 C131.3 93.3 135 78.7 138 70 C141 61.3 145.3 52 148 46 C150.7 40 154.3 37 154 34 C153.7 31 149.7 28.3 146 28 C142.3 27.7 136 29 132 32 C128 35 125 38.7 122 46 C119 53.3 116.7 64.3 114 76 C111.3 87.7 108.7 102.7 106 116 C103.3 129.3 100.7 144.7 98 156 C95.3 167.3 93 177.3 90 184 C87 190.7 83.7 192.7 80 196 C76.3 199.3 71.7 203.3 68 204 C64.3 204.7 59.3 202.3 58 200 C56.7 197.7 57 192.5 60 190 C63 187.5 69.3 184.7 76 185 C82.7 185.3 91.7 189.5 100 192 C108.3 194.5 117.7 199 126 200 C134.3 201 143 200.3 150 198 C157 195.7 162.3 192.3 168 186 C173.7 179.7 178.7 168.3 184 160 C189.3 151.7 195.3 141.3 200 136 C204.7 130.7 210 129.3 212 128 C209.3 126.8 201.7 121.3 196 121 C190.3 120.7 183.3 122.2 178 126 C172.7 129.8 167.3 136.7 164 144 C160.7 151.3 158 162 158 170 C158 178 160.3 187 164 192 C167.7 197 174.7 200.3 180 200 C185.3 199.7 191.7 195.7 196 190 C200.3 184.3 203.3 174.3 206 166 C208.7 157.7 210.7 146.7 212 140 C213.3 133.3 213.7 128.3 214 126 C213.7 131.7 212.3 150 212 160 C211.7 170 210.7 179.7 212 186 C213.3 192.3 216 196 220 198 C224 200 231 200 236 198 C241 196 246 192.3 250 186 C254 179.7 257.3 169 260 160 C262.7 151 264.7 137.7 266 132 C267.3 126.3 267.7 127 268 126 C267.7 133.3 266.7 154.3 266 170 C265.3 185.7 264.7 205.3 264 220 C263.3 234.7 262.3 251.7 262 258 C262.2 250.7 262.3 229 263 214 C263.7 199 264.2 180 266 168 C267.8 156 270 148.7 274 142 C278 135.3 284.7 130.3 290 128 C295.3 125.7 301.7 126 306 128 C310.3 130 314 134.7 316 140 C318 145.3 319 153.3 318 160 C317 166.7 314 175.3 310 180 C306 184.7 299.3 187 294 188 C288.7 189 282 187.3 278 186 C274 184.7 271.3 181 270 180 C272.3 181.7 279 187 284 190 C289 193 294.3 197 300 198 C305.7 199 312.3 198.7 318 196 C323.7 193.3 329.3 188.7 334 182 C338.7 175.3 342.7 165.3 346 156 C349.3 146.7 352.7 131 354 126 C355.3 130 359.3 142.3 362 150 C364.7 157.7 369.3 165 370 172 C370.7 179 369 187.2 366 192 C363 196.8 357 200 352 201 C347 202 339.7 199.8 336 198 C332.3 196.2 331 191.3 330 190 C332.7 191.3 340.3 196.2 346 198 C351.7 199.8 358.3 200.7 364 201 C369.7 201.3 377.3 200.2 380 200 C386 200.3 394.3 199 400 194 C405.7 189 410 181.3 414 170 C418 158.7 422.3 133.3 424 126 C423.7 134.3 421.3 164.3 422 176 C422.7 187.7 424 192.3 428 196 C432 199.7 440.3 202.3 446 198 C451.7 193.7 457.3 184.3 462 170 C466.7 155.7 471.3 128.7 474 112 C476.7 95.3 477.3 77 478 70 C477.2 80 474 111.7 473 130 C472 148.3 470.8 168.7 472 180 C473.2 191.3 475.3 195 480 198 C484.7 201 493.7 200.3 500 198 C506.3 195.7 515 186.3 518 184',
      write: W.lapsit.main,
    },
    { d: 'M450 110 C459 108.7 495 103.3 504 102', write: W.lapsit.cross, ease: W.crossEase },
  ],
  dot: { cx: 426, cy: 94, k: 0.62, write: W.lapsit.dot },
  label: 'Lapsit',
};

export function markWidth(mark: Mark, height: number): number {
  return Math.round(((height * mark.viewBox.w) / mark.viewBox.h) * 10) / 10;
}

const NS = 'http://www.w3.org/2000/svg';

export function markSvg(mark: Mark, height: number = WORDMARK_HEIGHT, className = ''): SVGSVGElement {
  const v = mark.viewBox;
  const svg = document.createElementNS(NS, 'svg');
  if (className) svg.setAttribute('class', className);
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-label', mark.label);
  svg.setAttribute('width', String(markWidth(mark, height)));
  svg.setAttribute('height', String(height));
  svg.setAttribute('viewBox', `${v.x} ${v.y} ${v.w} ${v.h}`);
  svg.setAttribute('overflow', 'visible');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', String(mark.stroke));
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  mark.strokes.forEach((s, i) => {
    const p = document.createElementNS(NS, 'path');
    p.setAttribute('d', s.d);
    p.setAttribute('pathLength', '1');
    p.dataset.stroke = String(i);
    svg.append(p);
  });
  if (mark.dot) {
    const dot = document.createElementNS(NS, 'circle');
    dot.setAttribute('cx', String(mark.dot.cx));
    dot.setAttribute('cy', String(mark.dot.cy));
    dot.setAttribute('r', String(Math.round(mark.stroke * mark.dot.k * 10) / 10));
    dot.setAttribute('fill', 'currentColor');
    dot.setAttribute('stroke', 'none');
    dot.style.transformBox = 'fill-box';
    dot.style.transformOrigin = 'center';
    dot.dataset.dot = '';
    svg.append(dot);
  }
  return svg;
}

const reducedMotion = typeof window !== 'undefined' ? window.matchMedia('(prefers-reduced-motion: reduce)') : null;

export function writeMark(svg: SVGSVGElement, mark: Mark, delay: number = wordmarkWrite.delay): void {
  for (const a of svg.getAnimations({ subtree: true })) a.cancel();
  if (reducedMotion?.matches) return;
  svg.querySelectorAll<SVGPathElement>('path[data-stroke]').forEach((p) => {
    const s = mark.strokes[Number(p.dataset.stroke)];
    if (!s) return;
    p.animate(
      [
        { strokeDasharray: '1 2', strokeDashoffset: '1' },
        { strokeDasharray: '1 2', strokeDashoffset: '0' },
      ],
      { delay: delay + s.write[0], duration: s.write[1], easing: s.ease ?? wordmarkWrite.ease, fill: 'backwards' },
    );
  });
  const dot = svg.querySelector<SVGCircleElement>('circle[data-dot]');
  if (dot && mark.dot) {
    dot.animate(
      [
        { opacity: 0, transform: 'scale(0.2)' },
        { opacity: 1, transform: 'scale(1)' },
      ],
      { delay: delay + mark.dot.write[0], duration: mark.dot.write[1], easing: wordmarkWrite.dotEase, fill: 'backwards' },
    );
  }
}
