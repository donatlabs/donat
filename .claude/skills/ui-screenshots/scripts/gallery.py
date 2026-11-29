#!/usr/bin/env python3
"""Builds the review gallery from a shots.mjs run.

    python3 -I gallery.py <shots dir> <gallery dir> "<heading>" "<one-line intro>" [fact ...]

Copies the PNGs to <gallery dir>/shots/ and writes <gallery dir>/index.html:
one row per screen, light and dark side by side, grouped by where the screen
lives, with a table of contents. Publish it with the Artifact tool (root =
<gallery dir>, files = every shots/*.png). Facts are short chips under the
intro, e.g. "vitest 208 ✓" "Playwright 29/29 ✓" — write only what you ran.
"""
import html
import json
import shutil
import sys
from pathlib import Path

GROUPS = {"auth": "Outside the panel", "data": "Data", "agent": "Agent", "shell": "Shell and account"}


def main() -> None:
    if len(sys.argv) < 5:
        sys.exit(__doc__)
    shots, gallery = Path(sys.argv[1]), Path(sys.argv[2])
    heading, intro, facts = sys.argv[3], sys.argv[4], sys.argv[5:]
    screens = json.loads((shots / "manifest.json").read_text())
    (gallery / "shots").mkdir(parents=True, exist_ok=True)
    missing = []
    for screen in screens:
        for theme in ("light", "dark"):
            name = f"{theme}-{screen['key']}.png"
            if (shots / name).exists():
                shutil.copy(shots / name, gallery / "shots" / name)
            else:
                missing.append(name)
    if missing:
        sys.exit(f"missing screenshots: {', '.join(missing)}")

    e = html.escape
    toc = "".join(f'<a href="#s{e(s["key"])}">{e(s["title"])}</a>' for s in screens)
    sections = []
    for group, label in GROUPS.items():
        rows = [s for s in screens if s["group"] == group]
        if not rows:
            continue
        body = "".join(
            f"""<article class="screen{' mobile' if 'mobile' in s['key'] else ''}" id="s{e(s['key'])}">
  <header><span class="num">{e(s['key'][:2])}</span><div><h3>{e(s['title'])}</h3><p>{e(s['note'])}</p></div></header>
  <div class="pair">
    <figure><img src="shots/light-{e(s['key'])}.png" alt="{e(s['title'])}, light" loading="lazy"><figcaption>Light</figcaption></figure>
    <figure><img src="shots/dark-{e(s['key'])}.png" alt="{e(s['title'])}, dark" loading="lazy"><figcaption>Dark</figcaption></figure>
  </div>
</article>"""
            for s in rows
        )
        sections.append(f'<section class="group"><h2>{e(label)}</h2>{body}</section>')
    chips = "".join(f"<span>{e(f)}</span>" for f in facts)

    page = f"""<title>{e(heading)}</title>
<meta name="claude:viewport-fit-sides" content="cover">
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=DM+Sans:opsz,wght@9..40,400;9..40,500;9..40,600&family=Geist+Mono:wght@400;500&display=swap">
<style>
/* Layout: a contact sheet — one row per screen, light and dark side by side. Tokens mirror the Donat system. */
:root {{
  --bg: oklch(1 0 0); --fg: oklch(0.145 0 0); --muted: oklch(0.52 0 0); --line: oklch(0.922 0 0);
  --panel: oklch(0.97 0 0); --accent: oklch(0.841 0.238 128.85);
  --sans: "DM Sans", ui-sans-serif, system-ui, sans-serif; --mono: "Geist Mono", ui-monospace, monospace;
}}
@media (prefers-color-scheme: dark) {{ :root:not([data-theme="light"]) {{ --bg: oklch(0.145 0 0); --fg: oklch(0.985 0 0); --muted: oklch(0.708 0 0); --line: oklch(0.275 0 0); --panel: oklch(0.205 0 0); color-scheme: dark; }} }}
:root[data-theme="dark"] {{ --bg: oklch(0.145 0 0); --fg: oklch(0.985 0 0); --muted: oklch(0.708 0 0); --line: oklch(0.275 0 0); --panel: oklch(0.205 0 0); color-scheme: dark; }}
body {{ background: var(--bg); color: var(--fg); font-family: var(--sans); font-size: 15px; line-height: 1.5; }}
.wrap {{ max-width: 1240px; margin: 0 auto; padding-block: 40px 80px; padding-left: max(16px, env(safe-area-inset-left, 0px)); padding-right: max(16px, env(safe-area-inset-right, 0px)); display: flex; flex-direction: column; gap: 40px; }}
.intro {{ display: flex; flex-direction: column; gap: 12px; max-width: 70ch; }}
.mark {{ display: flex; align-items: center; gap: 10px; font-weight: 600; }}
.mark i {{ width: 28px; height: 28px; border-radius: 8px; background: var(--accent); display: inline-block; }}
h1 {{ font-size: clamp(28px, 4vw, 40px); line-height: 1.1; font-weight: 500; letter-spacing: -0.02em; margin: 0; text-wrap: balance; }}
.intro p {{ margin: 0; color: var(--muted); }}
.facts {{ display: flex; flex-wrap: wrap; gap: 8px; }}
.facts span {{ font-family: var(--mono); font-size: 12px; border: 1px solid var(--line); border-radius: 999px; padding: 3px 10px; color: var(--muted); }}
nav.toc {{ display: flex; flex-wrap: wrap; gap: 6px 14px; font-size: 13px; border-block: 1px solid var(--line); padding-block: 14px; }}
nav.toc a {{ color: var(--muted); text-decoration: none; }}
nav.toc a:hover, nav.toc a:focus-visible {{ color: var(--fg); text-decoration: underline; text-underline-offset: 3px; }}
.group {{ display: flex; flex-direction: column; gap: 28px; }}
.group h2 {{ font-size: 13px; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); font-weight: 500; margin: 0; }}
.screen {{ display: flex; flex-direction: column; gap: 14px; scroll-margin-top: 16px; }}
.screen header {{ display: flex; gap: 14px; align-items: baseline; }}
.num {{ font-family: var(--mono); font-size: 12px; color: var(--muted); font-variant-numeric: tabular-nums; min-width: 2ch; }}
.screen h3 {{ margin: 0; font-size: 18px; font-weight: 600; letter-spacing: -0.01em; }}
.screen header p {{ margin: 2px 0 0; color: var(--muted); font-size: 14px; max-width: 75ch; }}
.pair {{ display: grid; grid-template-columns: 1fr 1fr; gap: 16px; }}
.screen.mobile .pair {{ grid-template-columns: repeat(2, minmax(0, 300px)); }}
figure {{ margin: 0; display: flex; flex-direction: column; gap: 6px; min-width: 0; }}
figure img {{ width: 100%; height: auto; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); display: block; }}
figcaption {{ font-size: 12px; color: var(--muted); }}
@media (max-width: 760px) {{ .pair, .screen.mobile .pair {{ grid-template-columns: 1fr; }} }}
</style>
<div class="wrap">
  <div class="intro">
    <div class="mark"><i aria-hidden="true"></i>donat</div>
    <h1>{e(heading)}</h1>
    <p>{e(intro)}</p>
    <div class="facts">{chips}</div>
  </div>
  <nav class="toc" aria-label="Screens">{toc}</nav>
  {''.join(sections)}
</div>
"""
    (gallery / "index.html").write_text(page)
    print(f"{gallery / 'index.html'}: {len(screens)} screens")


if __name__ == "__main__":
    main()
