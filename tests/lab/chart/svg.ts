// SVG primitives in one visual system: a component datasheet, not a slide.
//
// The rules that produce the look, so a new chart type does not drift:
// a boxed plot frame with ticks turned inward on all four sides, a hairline
// grid under the data, monospace throughout, no gradients, no rounded corners,
// no drop shadows, and one accent colour used sparingly against near-black
// ink. Percentiles never means, log axes for latency, and the raw scatter
// ghosted under any summary line.

export const THEME = {
  ink: "#16181d",
  mute: "#8a9099",
  hair: "#d8dbe0",
  grid: "#eceef1",
  paper: "#ffffff",
  accent: "#0b62d6",
  warn: "#c2410c",
  good: "#127a4b",
  band: "#f2f4f7",
  font: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
} as const;

/** The series palette. Distinguishable in greyscale as well as colour. */
export const SERIES = ["#0b62d6", "#c2410c", "#127a4b", "#6d28d9", "#a16207"];

export const esc = (s: string) =>
  s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

export interface Axis {
  label: string;
  scale?: "linear" | "log";
  min?: number;
  max?: number;
  /** Explicit ticks; otherwise chosen from the data range. */
  ticks?: number[];
  /** Render a tick value for display. */
  format?: (v: number) => string;
}

export interface Frame {
  width: number;
  height: number;
  pad: { top: number; right: number; bottom: number; left: number };
}

export const FRAME: Frame = {
  width: 1000,
  height: 620,
  pad: { top: 92, right: 40, bottom: 92, left: 88 },
};

export class Plot {
  readonly parts: string[] = [];
  readonly x0: number;
  readonly x1: number;
  readonly y0: number;
  readonly y1: number;

  constructor(
    readonly frame: Frame,
    readonly xa: Required<Pick<Axis, "min" | "max">> & Axis,
    readonly ya: Required<Pick<Axis, "min" | "max">> & Axis,
  ) {
    this.x0 = frame.pad.left;
    this.x1 = frame.width - frame.pad.right;
    this.y0 = frame.height - frame.pad.bottom;
    this.y1 = frame.pad.top;
  }

  /** Data x to device x. */
  px(v: number): number {
    const { min, max, scale } = this.xa;
    const t = scale === "log"
      ? (Math.log10(v) - Math.log10(min)) / (Math.log10(max) - Math.log10(min))
      : (v - min) / (max - min);
    return this.x0 + t * (this.x1 - this.x0);
  }

  /** Data y to device y. */
  py(v: number): number {
    const { min, max, scale } = this.ya;
    const t = scale === "log"
      ? (Math.log10(v) - Math.log10(min)) / (Math.log10(max) - Math.log10(min))
      : (v - min) / (max - min);
    return this.y0 - t * (this.y0 - this.y1);
  }

  line(points: [number, number][], colour: string, width = 2, dash?: string) {
    const d = points
      .map(([x, y], i) => `${i ? "L" : "M"}${this.px(x).toFixed(2)},${this.py(y).toFixed(2)}`)
      .join("");
    this.parts.push(
      `<path d="${d}" fill="none" stroke="${colour}" stroke-width="${width}"` +
        `${dash ? ` stroke-dasharray="${dash}"` : ""} stroke-linejoin="round"/>`,
    );
  }

  dots(points: [number, number][], colour: string, r = 2.1, opacity = 1) {
    const d = points
      .map(([x, y]) => `M${this.px(x).toFixed(2)},${this.py(y).toFixed(2)}h0`)
      .join("");
    this.parts.push(
      `<path d="${d}" stroke="${colour}" stroke-width="${r * 2}" ` +
        `stroke-linecap="round" fill="none" opacity="${opacity}"/>`,
    );
  }

  /** A vertical event marker with a label rotated along it. */
  event(x: number, label: string, colour = THEME.warn) {
    const px = this.px(x).toFixed(2);
    this.parts.push(
      `<line x1="${px}" y1="${this.y1}" x2="${px}" y2="${this.y0}" stroke="${colour}" ` +
        `stroke-width="1"/>` +
        `<text x="${px}" y="${this.y1 - 6}" text-anchor="middle" font-family="${THEME.font}" ` +
        `font-size="11" fill="${colour}">${esc(label)}</text>`,
    );
  }

  band(xa: number, xb: number, label?: string) {
    const a = this.px(xa), b = this.px(xb);
    this.parts.push(
      `<rect x="${a.toFixed(2)}" y="${this.y1}" width="${(b - a).toFixed(2)}" ` +
        `height="${this.y0 - this.y1}" fill="${THEME.band}"/>`,
    );
    if (label) {
      this.parts.push(
        `<text x="${((a + b) / 2).toFixed(2)}" y="${this.y1 + 14}" text-anchor="middle" ` +
          `font-family="${THEME.font}" font-size="10" fill="${THEME.mute}">${esc(label)}</text>`,
      );
    }
  }
}

function niceTicks(min: number, max: number, count = 6): number[] {
  const span = max - min;
  if (!(span > 0)) return [min];
  const raw = span / count;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? mag * 10;
  const first = Math.ceil(min / step) * step;
  const out: number[] = [];
  for (let v = first; v <= max + step * 1e-9; v += step) out.push(Number(v.toFixed(10)));
  return out;
}

function logTicks(min: number, max: number): number[] {
  const out: number[] = [];
  for (let e = Math.floor(Math.log10(min)); e <= Math.ceil(Math.log10(max)); e++) {
    for (const m of [1, 2, 5]) {
      const v = m * 10 ** e;
      if (v >= min && v <= max) out.push(v);
    }
  }
  return out;
}

export const axisTicks = (a: Required<Pick<Axis, "min" | "max">> & Axis): number[] =>
  a.ticks ?? (a.scale === "log" ? logTicks(a.min, a.max) : niceTicks(a.min, a.max));

const fmt = (a: Axis, v: number): string =>
  a.format ? a.format(v) : (Math.abs(v) >= 1000 ? v.toLocaleString("en-US") : String(v));

/**
 * The frame: grid, inward ticks on four sides, axis labels.
 *
 * `sharedX` drops the x axis *title* but keeps its tick labels, for the upper
 * panel of a stack. Both panels need readable ticks — the top one is far
 * enough from the bottom axis that tracing a value down the figure is real
 * work — but the title only needs saying once.
 */
export function chrome(p: Plot, sharedX = false): string {
  const out: string[] = [];
  const xs = axisTicks(p.xa);
  const ys = axisTicks(p.ya);

  for (const t of xs) {
    const x = p.px(t).toFixed(2);
    out.push(`<line x1="${x}" y1="${p.y0}" x2="${x}" y2="${p.y1}" stroke="${THEME.grid}"/>`);
  }
  for (const t of ys) {
    const y = p.py(t).toFixed(2);
    out.push(`<line x1="${p.x0}" y1="${y}" x2="${p.x1}" y2="${y}" stroke="${THEME.grid}"/>`);
  }
  out.push(
    `<rect x="${p.x0}" y="${p.y1}" width="${p.x1 - p.x0}" height="${p.y0 - p.y1}" ` +
      `fill="none" stroke="${THEME.ink}" stroke-width="1"/>`,
  );
  // Ticks turn inward, datasheet style, on all four sides.
  for (const t of xs) {
    const x = p.px(t).toFixed(2);
    out.push(
      `<line x1="${x}" y1="${p.y0}" x2="${x}" y2="${p.y0 - 5}" stroke="${THEME.ink}"/>` +
        `<line x1="${x}" y1="${p.y1}" x2="${x}" y2="${p.y1 + 5}" stroke="${THEME.ink}"/>` +
        `<text x="${x}" y="${p.y0 + 18}" text-anchor="middle" ` +
        `font-family="${THEME.font}" font-size="11" fill="${THEME.ink}">` +
        `${esc(fmt(p.xa, t))}</text>`,
    );
  }
  for (const t of ys) {
    const y = p.py(t).toFixed(2);
    out.push(
      `<line x1="${p.x0}" y1="${y}" x2="${p.x0 + 5}" y2="${y}" stroke="${THEME.ink}"/>` +
        `<line x1="${p.x1}" y1="${y}" x2="${p.x1 - 5}" y2="${y}" stroke="${THEME.ink}"/>` +
        `<text x="${p.x0 - 9}" y="${(Number(y) + 4).toFixed(2)}" text-anchor="end" ` +
        `font-family="${THEME.font}" font-size="11" fill="${THEME.ink}">${
          esc(fmt(p.ya, t))
        }</text>`,
    );
  }
  const cx = ((p.x0 + p.x1) / 2).toFixed(2);
  if (!sharedX) {
    out.push(
      `<text x="${cx}" y="${p.y0 + 40}" text-anchor="middle" font-family="${THEME.font}" ` +
        `font-size="12" fill="${THEME.ink}">${esc(p.xa.label)}</text>`,
    );
  }
  const cy = ((p.y0 + p.y1) / 2).toFixed(2);
  out.push(
    `<text x="${p.x0 - 58}" y="${cy}" text-anchor="middle" font-family="${THEME.font}" ` +
      `font-size="12" fill="${THEME.ink}" transform="rotate(-90 ${p.x0 - 58} ${cy})">` +
      `${esc(p.ya.label)}</text>`,
  );
  return out.join("");
}

export interface Meta {
  /** A falsifiable sentence, not a topic. */
  title: string;
  subtitle?: string;
  note: number;
  /** The release the figure belongs to. Never a commit — this tree is private. */
  version: string;
  date: string;
  /**
   * Test conditions, as label/value rows.
   *
   * A datasheet states the conditions a figure was taken under, because a
   * number without them is not a measurement. At minimum: what it ran on,
   * what drove the load, and what the request actually did.
   */
  conditions: [string, string][];
}

/**
 * Refuse to emit text that will run off the page.
 *
 * Monospace makes the width predictable, so an overlong title or subtitle is
 * catchable here rather than discovered in a rasterised screenshot after it
 * has been published.
 */
function fit(what: string, text: string, size: number, room: number) {
  const width = text.length * size * 0.6;
  if (width > room) {
    throw new Error(
      `${what} is ${Math.ceil(width)}px wide but only ${room}px is free: ` +
        `shorten it by about ${Math.ceil((width - room) / (size * 0.6))} characters`,
    );
  }
}

export function document(frame: Frame, meta: Meta, body: string, legend = ""): string {
  const w = frame.width, h = frame.height;
  fit("title", meta.title, 19, w - 80 - `celld lab note #${meta.note}`.length * 7.5);
  if (meta.subtitle) fit("subtitle", meta.subtitle, 12, w - 80);
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}" width="${w}" ` +
    `height="${h}" font-family="${THEME.font}">` +
    `<rect width="${w}" height="${h}" fill="${THEME.paper}"/>` +
    `<text x="40" y="40" font-size="19" font-weight="600" fill="${THEME.ink}">` +
    `${esc(meta.title)}</text>` +
    (meta.subtitle
      ? `<text x="40" y="62" font-size="12" fill="${THEME.mute}">${esc(meta.subtitle)}</text>`
      : "") +
    `<text x="${w - 40}" y="40" text-anchor="end" font-size="12" fill="${THEME.mute}">` +
    `celld lab note #${meta.note}</text>` +
    body + legend + conditions(meta, w, h) +
    `</svg>`;
}

/** The conditions block: a labelled rule, then one row per condition. */
function conditions(meta: Meta, w: number, h: number): string {
  const top = h - 24 - meta.conditions.length * 14;
  const rows = meta.conditions.map(([label, value], i) => {
    const y = top + 14 + i * 14;
    return `<text x="40" y="${y}" font-size="10" fill="${THEME.mute}">${esc(label)}</text>` +
      `<text x="112" y="${y}" font-size="10" fill="${THEME.ink}">${esc(value)}</text>`;
  }).join("");
  return `<line x1="40" y1="${top - 12}" x2="${w - 40}" y2="${top - 12}" ` +
    `stroke="${THEME.hair}"/>` +
    `<text x="40" y="${top - 1}" font-size="10" font-weight="600" fill="${THEME.ink}">` +
    `CONDITIONS</text>` +
    `<text x="${w - 40}" y="${top - 1}" text-anchor="end" font-size="10.5" ` +
    `fill="${THEME.mute}">${esc(meta.version)} · ${esc(meta.date)}</text>` +
    rows;
}

export function legend(
  items: { name: string; colour: string; dash?: boolean }[],
  x: number,
  y: number,
): string {
  return items.map((it, i) => {
    const yy = y + i * 18;
    return `<line x1="${x}" y1="${yy}" x2="${x + 22}" y2="${yy}" stroke="${it.colour}" ` +
      `stroke-width="2"${it.dash ? ` stroke-dasharray="4 3"` : ""}/>` +
      `<text x="${x + 29}" y="${yy + 4}" font-size="11" fill="${THEME.ink}">${esc(it.name)}</text>`;
  }).join("");
}
