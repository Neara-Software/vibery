import { useEffect, useRef, useState } from "react";
import { Route, Routes, useLocation, useNavigate, useSearchParams } from "react-router-dom";
import Sidebar from "./Sidebar";
import SearchPage, { markKeystroke } from "./SearchPage";
import EntityPage, { FiberyUrlPage } from "./EntityPage";
import Home from "./Home";
import { SyntaxPage } from "./Syntax";

function applyTheme(dark: boolean) {
  if (dark) {
    document.documentElement.dataset.theme = "dark";
  } else {
    delete document.documentElement.dataset.theme;
  }
}

function ThemeToggle() {
  const [dark, setDark] = useState(() => document.documentElement.dataset.theme === "dark");

  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key !== "vibery.theme") return;
      const next = e.newValue === "dark";
      setDark(next);
      applyTheme(next);
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  const toggleTheme = () => {
    const next = !dark;
    setDark(next);
    applyTheme(next);
    try { localStorage.setItem("vibery.theme", next ? "dark" : "light"); } catch {}
  };

  return (
    <button
      type="button"
      className="theme-btn"
      onClick={toggleTheme}
      title={dark ? "Switch to light mode" : "Switch to dark mode"}
      aria-label={dark ? "Switch to light mode" : "Switch to dark mode"}
    >
      {dark ? (
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
          <circle cx="12" cy="12" r="4" />
          <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41" />
        </svg>
      ) : (
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
          <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
        </svg>
      )}
    </button>
  );
}

function SearchBar() {
  const [params] = useSearchParams();
  const loc = useLocation();
  const nav = useNavigate();
  const ref = useRef<HTMLInputElement>(null);
  const q = loc.pathname === "/search" ? params.get("q") ?? "" : "";

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLElement && /^(INPUT|TEXTAREA)$/.test(e.target.tagName);
      if ((e.key === "k" && (e.metaKey || e.ctrlKey)) || (e.key === "/" && !typing)) {
        e.preventDefault();
        ref.current?.focus();
        ref.current?.select();
      } else if (e.key === "Escape" && e.target === ref.current) {
        ref.current?.blur();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div className="topbar">
      <div className="searchbox">
        <svg width="14" height="14" viewBox="0 0 16 16" className="searchicon">
          <circle cx="7" cy="7" r="5" fill="none" stroke="currentColor" strokeWidth="1.6" />
          <path d="M11 11l3.5 3.5" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
        </svg>
        <input
          ref={ref}
          value={q}
          placeholder="Search  (/ or ⌘K)   e.g.  #note rvo sort:recent"
          spellCheck={false}
          onChange={(e) => {
            markKeystroke();
            const v = e.target.value;
            nav(`/search?q=${encodeURIComponent(v)}`, { replace: loc.pathname === "/search" });
          }}
        />
      </div>
      <ThemeToggle />
    </div>
  );
}

function AppShell() {
  return (
    <div className="app">
      <Sidebar />
      <div className="main">
        <SearchBar />
        <div className="content">
          <Routes>
            <Route path="/" element={<Home />} />
            <Route path="/search" element={<SearchPage />} />
            <Route path="/e/:id" element={<EntityPage />} />
            <Route path="/:space/:db/:slug" element={<FiberyUrlPage />} />
            <Route path="*" element={<div className="empty">Not found</div>} />
          </Routes>
        </div>
      </div>
    </div>
  );
}

export default function App() {
  return (
    <Routes>
      <Route path="/syntax" element={<SyntaxPage headerAction={<ThemeToggle />} />} />
      <Route path="*" element={<AppShell />} />
    </Routes>
  );
}
