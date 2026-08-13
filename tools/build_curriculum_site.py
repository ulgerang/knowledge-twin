#!/usr/bin/env python3
"""Build a single-file interactive HTML slide deck from the curriculum Markdown files.

Reads docs/curriculum/week-*.md, splits each into slides at `## Slide N —` headers,
and produces docs/curriculum/site/index.html with keyboard navigation, code
highlighting, progress bar, and a slide overview grid. All CSS/JS is inlined,
so the file is fully self-contained and works from file://.

Usage:
    python3 tools/build_curriculum_site.py
"""

from __future__ import annotations

import html
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parent.parent
CURRICULUM_DIR = REPO_ROOT / "docs" / "curriculum"
OUTPUT_DIR = CURRICULUM_DIR / "site"
OUTPUT_FILE = OUTPUT_DIR / "index.html"


@dataclass
class Slide:
    number: int
    title: str
    body_html: str


@dataclass
class WeekDeck:
    slug: str
    title: str
    slides: list[Slide] = field(default_factory=list)


def split_into_slides(md_text: str) -> tuple[str, list[Slide]]:
    """Split markdown into slides. Returns (week_title, slides)."""
    # Week title = first H1
    h1_match = re.search(r"^# (.+)$", md_text, re.MULTILINE)
    week_title = h1_match.group(1).strip() if h1_match else "Untitled"

    # Split at "## Slide N — Title" headers
    pattern = re.compile(r"^## Slide\s+(\d+)\s*[—–-]\s*(.+)$", re.MULTILINE)
    matches = list(pattern.finditer(md_text))

    slides: list[Slide] = []
    for i, match in enumerate(matches):
        number = int(match.group(1))
        title = match.group(2).strip()
        body_start = match.end()
        body_end = matches[i + 1].start() if i + 1 < len(matches) else len(md_text)
        body = md_text[body_start:body_end].strip()
        # Remove leading horizontal rules
        body = re.sub(r"\A---\s*\n", "", body)
        body = re.sub(r"\n---\s*\n", "\n", body)
        body_html = md_to_html(body)
        slides.append(Slide(number=number, title=title, body_html=body_html))

    return week_title, slides


def md_to_html(text: str) -> str:
    """Minimal but sufficient Markdown to HTML for slide content."""
    lines = text.split("\n")
    result: list[str] = []
    in_code = False
    code_lang = ""
    code_lines: list[str] = []
    in_table = False
    table_rows: list[str] = []

    def flush_table() -> None:
        nonlocal in_table, table_rows
        if not table_rows:
            in_table = False
            return
        # Detect separator row (|---|---|)
        rows = table_rows[:]
        header = rows[0]
        if len(rows) > 1 and re.match(r"^\s*\|[\s\-:|]+\|\s*$", rows[1]):
            data_rows = rows[2:]
        else:
            data_rows = rows[1:]
        cells_header = parse_table_cells(header)
        out = ['<table class="md-table"><thead><tr>']
        for c in cells_header:
            out.append(f"<th>{inline_md(c)}</th>")
        out.append("</tr></thead><tbody>")
        for row in data_rows:
            cells = parse_table_cells(row)
            out.append("<tr>")
            for c in cells:
                out.append(f"<td>{inline_md(c)}</td>")
            out.append("</tr>")
        out.append("</tbody></table>")
        result.append("".join(out))
        in_table = False
        table_rows = []

    for raw_line in lines:
        line = raw_line.rstrip()
        # Code fence
        if line.lstrip().startswith("```"):
            if not in_code:
                in_code = True
                code_lang = line.lstrip()[3:].strip()
                code_lines = []
            else:
                code = "\n".join(code_lines)
                result.append(
                    f'<pre class="code-block" data-lang="{html.escape(code_lang)}">'
                    f'<code>{html.escape(code)}</code></pre>'
                )
                in_code = False
                code_lang = ""
                code_lines = []
            continue
        if in_code:
            code_lines.append(raw_line)
            continue
        # Table detection
        stripped = line.strip()
        if stripped.startswith("|") and stripped.endswith("|"):
            in_table = True
            table_rows.append(stripped)
            continue
        if in_table:
            flush_table()
        # Blank line
        if not stripped:
            result.append("")
            continue
        # Heading
        m = re.match(r"^(#{3,4})\s+(.+)$", line)
        if m:
            level = len(m.group(1))
            result.append(f"<h{level + 1}>{inline_md(m.group(2))}</h{level + 1}>")
            continue
        # Blockquote
        if stripped.startswith(">"):
            content = stripped.lstrip("> ").rstrip()
            result.append(f"<blockquote>{inline_md(content)}</blockquote>")
            continue
        # Horizontal rule (shouldn't appear post-cleanup, but just in case)
        if re.match(r"^-{3,}$", stripped):
            result.append('<hr class="slide-sep">')
            continue
        # List item
        m = re.match(r"^(\s*)[-*]\s+(.+)$", line)
        if m:
            indent = len(m.group(1))
            content = m.group(2)
            cls = "task" if content.startswith("[ ]") or content.startswith("[x]") else "li"
            result.append(
                f'<li class="indent-{indent // 2} {cls}">{inline_md(content)}</li>'
            )
            continue
        # Ordered list
        m = re.match(r"^(\s*)\d+\.\s+(.+)$", line)
        if m:
            indent = len(m.group(1))
            content = m.group(2)
            result.append(
                f'<li class="ordered indent-{indent // 2}">{inline_md(content)}</li>'
            )
            continue
        # Paragraph
        result.append(f"<p>{inline_md(stripped)}</p>")

    if in_code:
        code = "\n".join(code_lines)
        result.append(
            f'<pre class="code-block"><code>{html.escape(code)}</code></pre>'
        )
    if in_table:
        flush_table()

    # Join and wrap consecutive <li> in <ul>
    html_parts: list[str] = []
    in_ul = False
    for part in result:
        if part.startswith("<li"):
            if not in_ul:
                html_parts.append("<ul>")
                in_ul = True
            html_parts.append(part)
        else:
            if in_ul:
                html_parts.append("</ul>")
                in_ul = False
            html_parts.append(part)
    if in_ul:
        html_parts.append("</ul>")
    return "\n".join(html_parts)


def parse_table_cells(row: str) -> list[str]:
    row = row.strip()
    if row.startswith("|"):
        row = row[1:]
    if row.endswith("|"):
        row = row[:-1]
    return [c.strip() for c in row.split("|")]


def inline_md(text: str) -> str:
    """Process inline markdown: bold, italic, code, links."""
    # Escape first
    text = html.escape(text)
    # Inline code (do before others to protect content)
    text = re.sub(
        r"`([^`]+)`",
        lambda m: f'<code class="inline-code">{m.group(1)}</code>',
        text,
    )
    # Bold
    text = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", text)
    # Italic (single * not part of **)
    text = re.sub(r"(?<!\*)\*([^*]+)\*(?!\*)", r"<em>\1</em>", text)
    # Links [text](url)
    text = re.sub(
        r"\[([^\]]+)\]\(([^)]+)\)",
        r'<a href="\2" class="md-link">\1</a>',
        text,
    )
    # Task list checkboxes
    text = text.replace("[ ]", '<span class="task-box">☐</span>')
    text = text.replace("[x]", '<span class="task-box done">☑</span>')
    return text


def build_site() -> None:
    week_files = sorted(CURRICULUM_DIR.glob("week-*.md"))
    if not week_files:
        print(f"error: no week-*.md files in {CURRICULUM_DIR}", file=sys.stderr)
        sys.exit(1)

    decks: list[WeekDeck] = []
    for wf in week_files:
        md = wf.read_text(encoding="utf-8")
        title, slides = split_into_slides(md)
        slug = wf.stem  # e.g. week-01-introduction
        decks.append(WeekDeck(slug=slug, title=title, slides=slides))
        print(f"  {slug}: {len(slides)} slides")

    total_slides = sum(len(d.slides) for d in decks)
    print(f"\nTotal: {len(decks)} weeks, {total_slides} slides")

    html_doc = render_html(decks, total_slides)
    OUTPUT_DIR.mkdir(parents=True, exist_ok=True)
    OUTPUT_FILE.write_text(html_doc, encoding="utf-8")
    print(f"\nWritten: {OUTPUT_FILE} ({OUTPUT_FILE.stat().st_size:,} bytes)")


def render_html(decks: list[WeekDeck], total_slides: int) -> str:
    # Build flat slide list for navigation
    all_slides: list[tuple[str, str, str, str]] = []  # (week_slug, week_title, slide_title, body_html)
    for deck in decks:
        for slide in deck.slides:
            all_slides.append(
                (deck.slug, deck.title, slide.title, slide.body_html)
            )

    slides_json = ",\n".join(
        "    {{ \"week\": \"{}\", \"weekTitle\": \"{}\", \"title\": \"{}\", \"body\": `{}` }}".format(
            html.escape(s[0]),
            html.escape(s[1]),
            html.escape(s[2]),
            s[3].replace("`", "\\`").replace("\\", "\\\\"),
        )
        for s in all_slides
    )

    weeks_json = ",\n".join(
        '    {{ "slug": "{}", "title": "{}", "count": {} }}'.format(
            html.escape(d.slug), html.escape(d.title), len(d.slides)
        )
        for d in decks
    )

    return HTML_TEMPLATE.format(
        total_slides=total_slides,
        total_weeks=len(decks),
        slides_json=slides_json,
        weeks_json=weeks_json,
    )


HTML_TEMPLATE = r"""<!DOCTYPE html>
<html lang="ko">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Knowledge Twin — 8주 실습 커리큘럼</title>
<style>
:root {{
  --bg: #0d1117;
  --bg-card: #161b22;
  --bg-hover: #1f2933;
  --border: #30363d;
  --text: #e6edf3;
  --text-dim: #8b949e;
  --text-bright: #f0f6fc;
  --accent: #58a6ff;
  --accent-dim: #1f6feb;
  --green: #3fb950;
  --yellow: #d29922;
  --red: #f85149;
  --purple: #bc8cff;
  --orange: #f0883e;
  --code-bg: #0a0e14;
  --code-text: #b3c1d1;
  --radius: 8px;
  --font-sans: -apple-system, BlinkMacSystemFont, "Segoe UI", "Noto Sans KR",
               Helvetica, Arial, sans-serif;
  --font-mono: "SF Mono", "Fira Code", "Cascadia Code", "JetBrains Mono",
               "Noto Sans Mono CJK KR", Consolas, monospace;
}}

/* Light mode override */
body.light {{
  --bg: #ffffff;
  --bg-card: #f6f8fa;
  --bg-hover: #eaeef2;
  --border: #d0d7de;
  --text: #1f2328;
  --text-dim: #636c76;
  --text-bright: #0a0c10;
  --accent: #0969da;
  --accent-dim: #0550ae;
  --code-bg: #f6f8fa;
  --code-text: #24292f;
}}

* {{ box-sizing: border-box; margin: 0; padding: 0; }}

html, body {{
  height: 100%;
  font-family: var(--font-sans);
  background: var(--bg);
  color: var(--text);
  line-height: 1.6;
  font-size: 15px;
  -webkit-font-smoothing: antialiased;
}}

/* === Top bar === */
.topbar {{
  position: fixed;
  top: 0; left: 0; right: 0;
  height: 52px;
  background: var(--bg-card);
  border-bottom: 1px solid var(--border);
  display: flex;
  align-items: center;
  padding: 0 20px;
  z-index: 100;
  gap: 16px;
}}
.topbar .brand {{
  font-weight: 700;
  font-size: 14px;
  color: var(--text-bright);
  white-space: nowrap;
}}
.topbar .brand .accent {{ color: var(--accent); }}
.topbar .spacer {{ flex: 1; }}
.topbar button {{
  background: transparent;
  border: 1px solid var(--border);
  color: var(--text-dim);
  padding: 6px 12px;
  border-radius: var(--radius);
  cursor: pointer;
  font-size: 13px;
  font-family: var(--font-sans);
  transition: all 0.15s;
}}
.topbar button:hover {{
  border-color: var(--accent);
  color: var(--accent);
}}
.topbar button.active {{
  background: var(--accent-dim);
  color: #fff;
  border-color: var(--accent-dim);
}}

/* === Progress bar === */
.progress-bar {{
  position: fixed;
  top: 52px; left: 0;
  height: 3px;
  background: var(--accent);
  transition: width 0.2s ease;
  z-index: 99;
}}

/* === Slide container === */
.deck {{
  display: none;
  padding-top: 70px;
  padding-bottom: 60px;
  min-height: 100vh;
}}
.deck.active {{ display: block; }}

.slide {{
  display: none;
  max-width: 900px;
  margin: 0 auto;
  padding: 30px 40px;
  animation: fadeIn 0.25s ease;
}}
.slide.active {{ display: block; }}

@keyframes fadeIn {{
  from {{ opacity: 0; transform: translateY(8px); }}
  to {{ opacity: 1; transform: translateY(0); }}
}}

.slide-header {{
  display: flex;
  align-items: baseline;
  gap: 12px;
  margin-bottom: 24px;
  padding-bottom: 16px;
  border-bottom: 1px solid var(--border);
}}
.slide-number {{
  font-family: var(--font-mono);
  font-size: 13px;
  color: var(--accent);
  font-weight: 600;
  white-space: nowrap;
}}
.slide-title {{
  font-size: 24px;
  font-weight: 700;
  color: var(--text-bright);
  line-height: 1.3;
}}
.slide-week-badge {{
  display: inline-block;
  background: var(--bg-hover);
  color: var(--text-dim);
  font-size: 11px;
  padding: 3px 8px;
  border-radius: 12px;
  border: 1px solid var(--border);
  white-space: nowrap;
}}

/* === Slide body elements === */
.slide-body p {{ margin: 10px 0; color: var(--text); }}
.slide-body h3 {{
  font-size: 17px;
  font-weight: 600;
  color: var(--text-bright);
  margin: 20px 0 8px;
}}
.slide-body h4 {{
  font-size: 15px;
  font-weight: 600;
  color: var(--accent);
  margin: 16px 0 6px;
}}
.slide-body ul {{ margin: 10px 0; padding-left: 0; list-style: none; }}
.slide-body li {{
  margin: 6px 0;
  padding-left: 20px;
  position: relative;
  color: var(--text);
}}
.slide-body li:not(.ordered):not(.task)::before {{
  content: "▪";
  position: absolute;
  left: 4px;
  color: var(--accent);
}}
.slide-body li.ordered::before {{
  counter-increment: item;
  content: counter(item);
  position: absolute;
  left: 0;
  top: 0;
  font-family: var(--font-mono);
  font-size: 12px;
  background: var(--accent-dim);
  color: #fff;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  display: flex;
  align-items: center;
  justify-content: center;
  font-weight: 700;
}}
.slide-body ul:has(.ordered) {{ counter-reset: item; }}
.slide-body li.indent-1 {{ padding-left: 40px; }}
.slide-body li.indent-2 {{ padding-left: 60px; }}
.slide-body li.task {{ padding-left: 28px; }}
.slide-body li.task::before {{ content: ""; }}
.slide-body .task-box {{ color: var(--text-dim); margin-right: 4px; }}
.slide-body .task-box.done {{ color: var(--green); }}

.slide-body strong {{ color: var(--text-bright); font-weight: 700; }}
.slide-body em {{ color: var(--yellow); font-style: italic; }}
.slide-body a.md-link {{
  color: var(--accent);
  text-decoration: none;
  border-bottom: 1px dashed var(--accent);
}}
.slide-body a.md-link:hover {{ opacity: 0.8; }}

.slide-body blockquote {{
  border-left: 3px solid var(--accent);
  background: var(--bg-card);
  padding: 12px 16px;
  margin: 12px 0;
  border-radius: 0 var(--radius) var(--radius) 0;
  color: var(--text-dim);
  font-style: italic;
}}
.slide-body blockquote strong {{ color: var(--accent); }}

/* Tables */
.md-table {{
  border-collapse: collapse;
  width: 100%;
  margin: 14px 0;
  font-size: 13.5px;
  border-radius: var(--radius);
  overflow: hidden;
  border: 1px solid var(--border);
}}
.md-table th {{
  background: var(--bg-card);
  color: var(--text-bright);
  font-weight: 600;
  text-align: left;
  padding: 10px 14px;
  border-bottom: 1px solid var(--border);
}}
.md-table td {{
  padding: 9px 14px;
  border-bottom: 1px solid var(--border);
  color: var(--text);
  vertical-align: top;
}}
.md-table tr:last-child td {{ border-bottom: none; }}
.md-table tr:hover td {{ background: var(--bg-hover); }}

/* Code */
.code-block {{
  background: var(--code-bg);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 14px 16px;
  margin: 12px 0;
  overflow-x: auto;
  font-family: var(--font-mono);
  font-size: 13px;
  line-height: 1.5;
  color: var(--code-text);
  white-space: pre;
  position: relative;
}}
.code-block[data-lang]::before {{
  content: attr(data-lang);
  position: absolute;
  top: 6px;
  right: 10px;
  font-size: 10px;
  color: var(--text-dim);
  text-transform: uppercase;
  letter-spacing: 0.5px;
}}
.inline-code {{
  background: var(--bg-hover);
  color: var(--purple);
  padding: 2px 6px;
  border-radius: 4px;
  font-family: var(--font-mono);
  font-size: 0.9em;
  border: 1px solid var(--border);
}}

/* === Landing / overview === */
.landing {{
  display: none;
  max-width: 1000px;
  margin: 0 auto;
  padding: 80px 40px 60px;
}}
.landing.active {{ display: block; }}
.landing-hero {{
  text-align: center;
  padding: 40px 0 50px;
}}
.landing-hero h1 {{
  font-size: 38px;
  font-weight: 800;
  color: var(--text-bright);
  margin-bottom: 12px;
  letter-spacing: -0.5px;
}}
.landing-hero h1 .accent {{ color: var(--accent); }}
.landing-hero .subtitle {{
  font-size: 17px;
  color: var(--text-dim);
  max-width: 600px;
  margin: 0 auto;
}}
.landing-stats {{
  display: flex;
  justify-content: center;
  gap: 40px;
  margin-top: 36px;
  flex-wrap: wrap;
}}
.landing-stat {{
  text-align: center;
}}
.landing-stat .num {{
  font-size: 36px;
  font-weight: 800;
  color: var(--accent);
  font-family: var(--font-mono);
}}
.landing-stat .label {{
  font-size: 13px;
  color: var(--text-dim);
  text-transform: uppercase;
  letter-spacing: 1px;
  margin-top: 4px;
}}
.week-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
  gap: 16px;
  margin-top: 40px;
}}
.week-card {{
  background: var(--bg-card);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 20px;
  cursor: pointer;
  transition: all 0.2s;
  position: relative;
  overflow: hidden;
}}
.week-card::before {{
  content: "";
  position: absolute;
  top: 0; left: 0; right: 0;
  height: 3px;
  background: linear-gradient(90deg, var(--accent), var(--purple));
}}
.week-card:hover {{
  border-color: var(--accent);
  transform: translateY(-2px);
  box-shadow: 0 8px 24px rgba(88, 166, 255, 0.1);
}}
.week-card .week-num {{
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--accent);
  font-weight: 700;
  letter-spacing: 1px;
}}
.week-card .week-title {{
  font-size: 16px;
  font-weight: 700;
  color: var(--text-bright);
  margin: 6px 0 8px;
  line-height: 1.3;
}}
.week-card .week-meta {{
  font-size: 12px;
  color: var(--text-dim);
}}

/* === Navigation arrows === */
.nav-arrows {{
  position: fixed;
  bottom: 20px;
  right: 24px;
  display: flex;
  gap: 8px;
  z-index: 50;
}}
.nav-arrows button {{
  width: 44px;
  height: 44px;
  border-radius: 50%;
  background: var(--bg-card);
  border: 1px solid var(--border);
  color: var(--text);
  font-size: 20px;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
  transition: all 0.15s;
  box-shadow: 0 2px 8px rgba(0,0,0,0.3);
}}
.nav-arrows button:hover {{
  border-color: var(--accent);
  color: var(--accent);
}}
.nav-arrows button:disabled {{
  opacity: 0.3;
  cursor: not-allowed;
}}

/* === Slide counter === */
.slide-counter {{
  position: fixed;
  bottom: 28px;
  left: 24px;
  font-family: var(--font-mono);
  font-size: 13px;
  color: var(--text-dim);
  z-index: 50;
  background: var(--bg-card);
  padding: 6px 12px;
  border-radius: var(--radius);
  border: 1px solid var(--border);
}}

/* === Help overlay === */
.help-overlay {{
  position: fixed;
  inset: 0;
  background: rgba(0,0,0,0.7);
  display: none;
  align-items: center;
  justify-content: center;
  z-index: 200;
}}
.help-overlay.active {{ display: flex; }}
.help-card {{
  background: var(--bg-card);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 30px;
  max-width: 420px;
}}
.help-card h3 {{
  color: var(--text-bright);
  margin-bottom: 16px;
  font-size: 18px;
}}
.help-card table {{ width: 100%; }}
.help-card td {{
  padding: 6px 0;
  color: var(--text);
  font-size: 14px;
}}
.help-card td:first-child {{
  font-family: var(--font-mono);
  color: var(--accent);
  font-weight: 600;
  padding-right: 20px;
}}

@media (max-width: 768px) {{
  .slide {{ padding: 20px; }}
  .slide-title {{ font-size: 20px; }}
  .code-block {{ font-size: 12px; }}
  .md-table {{ font-size: 12px; }}
}}
</style>
</head>
<body>

<div class="topbar">
  <div class="brand"><span class="accent">◆</span> Knowledge Twin <span style="color:var(--text-dim)">· 8주 커리큘럼</span></div>
  <div class="spacer"></div>
  <button id="btn-home" onclick="goHome()">🏠 홈</button>
  <button id="btn-overview" onclick="toggleOverview()">▦ 전체</button>
  <button id="btn-theme" onclick="toggleTheme()">🌙 테마</button>
  <button id="btn-help" onclick="toggleHelp()">? 도움</button>
</div>
<div class="progress-bar" id="progress" style="width:0%"></div>

<!-- Landing -->
<div class="landing active" id="landing">
  <div class="landing-hero">
    <h1>Knowledge Twin <span class="accent">8주 실습 커리큘럼</span></h1>
    <p class="subtitle">
      도메인 중립 시간적 지식 시스템의 전체 스택을 8주에 걸쳐 학습합니다.
      커널 → 도메인 팩 → 저장소 → 쿼리 → API → 벤치마크까지.
    </p>
    <div class="landing-stats">
      <div class="landing-stat"><div class="num">8</div><div class="label">주차</div></div>
      <div class="landing-stat"><div class="num">{total_slides}</div><div class="label">슬라이드</div></div>
      <div class="landing-stat"><div class="num">4</div><div class="label">Rust 크레이트</div></div>
      <div class="landing-stat"><div class="num">3</div><div class="label">벤치마크</div></div>
    </div>
  </div>
  <div class="week-grid" id="week-grid"></div>
</div>

<!-- Slide decks rendered here -->
<div id="decks-container"></div>

<!-- Navigation -->
<div class="nav-arrows">
  <button id="btn-prev" onclick="navigate(-1)" title="이전 (←)">‹</button>
  <button id="btn-next" onclick="navigate(1)" title="다음 (→)">›</button>
</div>
<div class="slide-counter" id="counter" style="display:none;"></div>

<!-- Help overlay -->
<div class="help-overlay" id="help" onclick="if(event.target===this)toggleHelp()">
  <div class="help-card">
    <h3>⌨️ 키보드 단축키</h3>
    <table>
      <tr><td>→ / Space / n</td><td>다음 슬라이드</td></tr>
      <tr><td>← / p</td><td>이전 슬라이드</td></tr>
      <tr><td>Home</td><td>주차 첫 슬라이드</td></tr>
      <tr><td>End</td><td>주차 마지막 슬라이드</td></tr>
      <tr><td>g</td><td>과목 첫 슬라이드로</td></tr>
      <tr><td>Esc / h</td><td>홈으로</td></tr>
      <tr><td>t</td><td>다크/라이트 테마</td></tr>
      <tr><td>?</td><td>이 도움말</td></tr>
      <tr><td>1-8</td><td>해당 주차로 이동</td></tr>
    </table>
  </div>
</div>

<script>
const SLIDES = [
{slides_json}
];

const WEEKS = [
{weeks_json}
];

let currentSlide = -1;  // -1 = landing
const totalSlides = SLIDES.length;

// === Render week cards on landing ===
function renderWeekGrid() {{
  const grid = document.getElementById('week-grid');
  grid.innerHTML = WEEKS.map((w, i) => {{
    const weekNum = i + 1;
    return `
      <div class="week-card" onclick="jumpToWeek(${{weekNum}})">
        <div class="week-num">WEEK ${{weekNum.toString().padStart(2,'0')}}</div>
        <div class="week-title">${{w.title}}</div>
        <div class="week-meta">${{w.count}} 슬라이드 · 실습 포함</div>
      </div>
    `;
  }}).join('');
}}

// === Navigation ===
function showSlide(index) {{
  if (index < -1 || index >= totalSlides) return;
  currentSlide = index;

  const landing = document.getElementById('landing');
  const counter = document.getElementById('counter');

  if (index === -1) {{
    landing.classList.add('active');
    document.querySelectorAll('.deck').forEach(d => d.classList.remove('active'));
    counter.style.display = 'none';
    document.getElementById('progress').style.width = '0%';
    document.getElementById('btn-prev').disabled = true;
    document.getElementById('btn-next').disabled = false;
    return;
  }}

  landing.classList.remove('active');
  counter.style.display = 'block';

  const slide = SLIDES[index];
  // Find or create deck container
  let deck = document.getElementById('deck-' + slide.week);
  if (!deck) {{
    deck = document.createElement('div');
    deck.id = 'deck-' + slide.week;
    deck.className = 'deck';
    document.getElementById('decks-container').appendChild(deck);
  }}

  // Hide all decks, show current
  document.querySelectorAll('.deck').forEach(d => d.classList.remove('active'));
  deck.classList.add('active');

  // Render the slide
  const weekNum = WEEKS.findIndex(w => w.slug === slide.week) + 1;
  deck.innerHTML = `
    <div class="slide active">
      <div class="slide-header">
        <div class="slide-number">W${{weekNum.toString().padStart(2,'0')}} · ${{index + 1}}/${{totalSlides}}</div>
        <div class="slide-title">${{slide.title}}</div>
        <span class="slide-week-badge">${{slide.weekTitle}}</span>
      </div>
      <div class="slide-body">${{slide.body}}</div>
    </div>
  `;

  // Update counter and progress
  counter.textContent = `${{index + 1}} / ${{totalSlides}}`;
  document.getElementById('progress').style.width = ((index + 1) / totalSlides * 100) + '%';

  // Button states
  document.getElementById('btn-prev').disabled = false;
  document.getElementById('btn-next').disabled = (index >= totalSlides - 1);

  // Scroll to top
  window.scrollTo(0, 0);
}}

function navigate(dir) {{
  const next = currentSlide + dir;
  if (next >= -1 && next < totalSlides) {{
    showSlide(next);
  }}
}}

function goHome() {{
  showSlide(-1);
}}

function jumpToWeek(weekNum) {{
  const week = WEEKS[weekNum - 1];
  if (!week) return;
  const firstIdx = SLIDES.findIndex(s => s.week === week.slug);
  if (firstIdx >= 0) showSlide(firstIdx);
}}

function jumpToSlideGlobal(index) {{
  showSlide(index);
}}

// === Overview modal (not used, cards on landing instead) ===
function toggleOverview() {{
  goHome();
}}

// === Theme ===
function toggleTheme() {{
  document.body.classList.toggle('light');
  const isLight = document.body.classList.contains('light');
  document.getElementById('btn-theme').textContent = isLight ? '☀️ 테마' : '🌙 테마';
  try {{ localStorage.setItem('kt-theme', isLight ? 'light' : 'dark'); }} catch(e){{}}
}}

function loadTheme() {{
  try {{
    const saved = localStorage.getItem('kt-theme');
    if (saved === 'light') {{
      document.body.classList.add('light');
      document.getElementById('btn-theme').textContent = '☀️ 테마';
    }}
  }} catch(e){{}}
}}

// === Help ===
function toggleHelp() {{
  document.getElementById('help').classList.toggle('active');
}}

// === Keyboard ===
document.addEventListener('keydown', (e) => {{
  if (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA') return;

  // Number keys 1-8 = jump to week
  if (e.key >= '1' && e.key <= '8' && !e.ctrlKey && !e.metaKey) {{
    jumpToWeek(parseInt(e.key));
    return;
  }}

  switch(e.key) {{
    case 'ArrowRight':
    case ' ':
    case 'n':
      e.preventDefault();
      navigate(1);
      break;
    case 'ArrowLeft':
    case 'p':
      e.preventDefault();
      navigate(-1);
      break;
    case 'Home':
      e.preventDefault();
      if (currentSlide === -1) return;
      const w = SLIDES[currentSlide].week;
      const firstIdx = SLIDES.findIndex(s => s.week === w);
      showSlide(firstIdx);
      break;
    case 'End':
      e.preventDefault();
      if (currentSlide === -1) return;
      const we = SLIDES[currentSlide].week;
      let lastIdx = currentSlide;
      for (let i = SLIDES.length - 1; i >= 0; i--) {{
        if (SLIDES[i].week === we) {{ lastIdx = i; break; }}
      }}
      showSlide(lastIdx);
      break;
    case 'g':
      showSlide(0);
      break;
    case 'Escape':
    case 'h':
      toggleHelp();
      if (currentSlide !== -1 && e.key === 'Escape') goHome();
      break;
    case 't':
      toggleTheme();
      break;
    case '?':
      toggleHelp();
      break;
  }}
}});

// === Init ===
renderWeekGrid();
loadTheme();
showSlide(-1);
</script>
</body>
</html>
"""


if __name__ == "__main__":
    build_site()
