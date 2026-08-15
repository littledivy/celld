// The house frame around an @observablehq/plot chart: title row, an
// optional dot legend, and the conditions block that makes a figure
// reproducible. Plot owns everything inside the axes — this wrapper owns
// only the metadata chrome, so "don't reinvent plotting" and "every
// figure states its conditions" both hold.
import { parseHTML } from "npm:linkedom@0.16.11";

export const SERIES = ["#0b62d6", "#c2410c", "#127a4b", "#6d28d9", "#a16207"];
export const THEME = {
  font: "ui-monospace, SFMono-Regular, Menlo, monospace",
  ink: "#1a1a1a",
  mute: "#8a8a8a",
  warn: "#b45309",
};

export const esc = (s: string) =>
  s.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");

export function plotDocument(): Document {
  return parseHTML("<html><body></body></html>").document;
}

export interface FrameMeta {
  title: string;
  subtitle: string;
  version: string;
  date: string;
  conditions: [string, string][];
  legend?: { name: string; colour: string }[];
}

/** Wraps a Plot-emitted SVG element in the house chrome. */
export function frame(
  chart: { outerHTML: string },
  width: number,
  plotHeight: number,
  meta: FrameMeta,
): string {
  const HEAD = 92;
  const FOOT = 40 + meta.conditions.length * 17;
  const legend = (meta.legend ?? []).map((it, i) =>
    `<circle cx="${width - 60 * (meta.legend!.length - i)}" cy="56" r="4" fill="${it.colour}"/>` +
    `<text x="${
      width - 60 * (meta.legend!.length - i) + 9
    }" y="60" font-size="12" fill="${THEME.ink}">${esc(it.name)}</text>`
  ).join("");
  const rows = meta.conditions.map(([key, value], i) =>
    `<text x="24" y="${HEAD + plotHeight + 46 + i * 17}" font-size="11" fill="${THEME.mute}">${
      esc(key)
    }</text>` +
    `<text x="130" y="${HEAD + plotHeight + 46 + i * 17}" font-size="11" fill="${THEME.ink}">${
      esc(value)
    }</text>`
  ).join("");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width + 48}" height="${
    HEAD + plotHeight + FOOT
  }" font-family="${THEME.font}">
<rect width="100%" height="100%" fill="white"/>
<text x="24" y="40" font-size="22" font-weight="700" fill="${THEME.ink}">${esc(meta.title)}</text>
<text x="24" y="62" font-size="12" fill="${THEME.mute}">${esc(meta.subtitle)}</text>
${legend}
<text x="24" y="${
    HEAD + plotHeight + 24
  }" font-size="12" font-weight="700" fill="${THEME.ink}">CONDITIONS</text>
<text x="${width + 24}" y="${
    HEAD + plotHeight + 24
  }" font-size="11" text-anchor="end" fill="${THEME.mute}">${
    esc(`${meta.version} · ${meta.date}`)
  }</text>
${rows}
<svg x="24" y="${HEAD}" width="${width}" height="${plotHeight}">${chart.outerHTML}</svg>
</svg>`;
}
