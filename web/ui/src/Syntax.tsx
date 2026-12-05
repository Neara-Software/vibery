import { lazy, Suspense, useEffect, useMemo, useState, MouseEvent, ReactNode } from "react";
import { Link } from "react-router-dom";
import { getSyntax } from "./api";

const LazyMarkdown = lazy(() => import("./Markdown"));

const escPipe = (s: string) => s.replace(/\|/g, "\\|");

function isSectionHeader(line: string): boolean {
  if (!line || /^\s/.test(line)) return false;
  const head = line.split("(", 1)[0].trim();
  return head.length > 0 && head === head.toUpperCase() && /[A-Z]/.test(head);
}

function titleCase(s: string): string {
  return s.toLowerCase().replace(/\b\w/g, (c) => c.toUpperCase());
}

function looksLikeNote(text: string): boolean {
  return /^(any `|units:|Words are |BM25 |An optional )/.test(text);
}

export function syntaxToMarkdown(raw: string, includeTitle = true): string {
  const lines = raw.split(/\r?\n/);
  const out: string[] = [];
  let i = 0;

  if (lines.length >= 2 && /^[═=-]+$/.test(lines[1].trim())) {
    if (includeTitle) {
      out.push(`# ${lines[0].trim()}`, "");
    }
    i = 2;
  }

  let tableRows: [string, string][] = [];
  let paraBuf: string[] = [];

  const flushTable = () => {
    if (!tableRows.length) return;
    out.push("| Query | Meaning |", "| --- | --- |");
    for (const [expr, desc] of tableRows) {
      const cleanExpr = expr.replace(/\s{2,}/g, " ");
      out.push(`| \`${escPipe(cleanExpr)}\` | ${escPipe(desc)} |`);
    }
    out.push("");
    tableRows = [];
  };

  const flushPara = () => {
    if (!paraBuf.length) return;
    out.push(paraBuf.join(" "), "");
    paraBuf = [];
  };

  while (i < lines.length) {
    const line = lines[i];
    const stripped = line.trim();

    if (!stripped) {
      flushTable();
      flushPara();
      i++;
      continue;
    }

    if (isSectionHeader(line)) {
      flushTable();
      flushPara();
      const m = /^([A-Z][A-Z0-9 /-]*?)\s*(?:\((.+)\))?$/.exec(stripped);
      if (m) {
        out.push(`## ${titleCase(m[1].trim())}`, "");
        if (m[2]) out.push(`*${m[2]}*`, "");
      } else {
        out.push(`## ${stripped}`, "");
      }
      i++;
      continue;
    }

    const indent = line.length - line.trimStart().length;
    if (indent >= 16 && tableRows.length > 0) {
      const last = tableRows[tableRows.length - 1];
      const cont = last[1] ? stripped : stripped.replace(/^[—–-]\s*/, "");
      last[1] = last[1] ? `${last[1]} ${cont}` : cont;
      i++;
      continue;
    }

    const nextLine = lines[i + 1] ?? "";
    const nextIndent = nextLine.trim() ? nextLine.length - nextLine.trimStart().length : 0;

    if (paraBuf.length === 0 && !looksLikeNote(stripped)) {
      const pair = /^(.+?)\s{3,}(.+)$/.exec(stripped);
      if (pair) {
        tableRows.push([pair[1].trim(), pair[2].trim()]);
        i++;
        continue;
      }
      if (nextIndent >= 16) {
        tableRows.push([stripped, ""]);
        i++;
        continue;
      }
      if (/^[a-z#@-][\w:/<>"'.*|-]*(\s*\|\s*[\w-]+)*$/.test(stripped)) {
        tableRows.push([stripped, ""]);
        i++;
        continue;
      }
    }

    flushTable();
    paraBuf.push(stripped);
    i++;
  }

  flushTable();
  flushPara();
  return out.join("\n").trim() + "\n";
}

export function popOutSyntax() {
  const w = window.open(
    "/syntax",
    "vibery-syntax",
    "popup,width=780,height=860,resizable=yes,scrollbars=yes",
  );
  w?.focus();
}

function PopOutIcon() {
  return (
    <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M6.5 3.5H3.5a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1v-3" />
      <path d="M9.5 2.5h4v4" />
      <path d="M13.5 2.5 7 9" />
    </svg>
  );
}

export function PopOutLink({
  label,
  className = "popout-btn",
  title = "Open query syntax in a new window",
}: {
  label?: string;
  className?: string;
  title?: string;
}) {
  const onClick = (e: MouseEvent<HTMLAnchorElement>) => {
    if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
    e.preventDefault();
    popOutSyntax();
  };
  return (
    <a href="/syntax" target="vibery-syntax" rel="noopener" className={className} onClick={onClick} title={title} aria-label={label ? undefined : title}>
      <PopOutIcon />
      {label && <span>{label}</span>}
    </a>
  );
}

function useSyntaxText() {
  const [text, setText] = useState<string>("");
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    getSyntax().then(
      (t) => { if (live) setText(t); },
      (e) => { if (live) setErr(String(e)); },
    );
    return () => { live = false; };
  }, []);
  return { text, err };
}

function RenderedSyntax({ includeTitle }: { includeTitle: boolean }) {
  const { text, err } = useSyntaxText();
  const md = useMemo(() => (text ? syntaxToMarkdown(text, includeTitle) : ""), [text, includeTitle]);
  if (err) return <div className="error">{err}</div>;
  if (!md) return null;
  return (
    <Suspense fallback={<pre className="syntax-fallback">{text}</pre>}>
      <LazyMarkdown text={md} />
    </Suspense>
  );
}

export function SyntaxPanel() {
  return (
    <div className="syntax-panel">
      <div className="syntax-head">
        <span className="facet-title">Query syntax</span>
        <PopOutLink label="Pop out" />
      </div>
      <div className="syntax-md">
        <RenderedSyntax includeTitle={false} />
      </div>
    </div>
  );
}

export function SyntaxPage({ headerAction }: { headerAction?: ReactNode }) {
  useEffect(() => { document.title = "Query syntax — vibery"; }, []);
  return (
    <div className="syntax-page">
      <header className="syntax-page-head">
        <Link to="/" className="ws syntax-brand" title="Open vibery">
          <span className="ws-logo">n</span>
          <span className="ws-name">vibery</span>
        </Link>
        <span className="syntax-page-title">Query syntax</span>
        <span className="spacer" />
        {headerAction}
      </header>
      <main className="syntax-page-body">
        <RenderedSyntax includeTitle={false} />
      </main>
    </div>
  );
}
