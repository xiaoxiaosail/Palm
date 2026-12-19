import { useEffect, useRef, useState } from "react";
import { Search } from "lucide-react";
import { CATEGORIES } from "../api";
import { Modal, useStore } from "../ui";
import { byFeatured } from "./Discover";
import { SETTINGS } from "./Settings";

type Hit = { name: string; kind: string; go: () => void };

/** Ctrl+K: jump to a mod, a page or a setting from anywhere. */
export function Finder({ onClose }: { onClose: () => void }) {
  const s = useStore();
  const [q, setQ] = useState("");
  const [at, setAt] = useState(0);
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => void list.current?.children[at]?.scrollIntoView({ block: "nearest" }), [at]);

  const mods = s.catalogue?.mods ?? [];
  const here = new Set(s.installed.map((i) => i.record.info.uid));
  const all: Hit[] = [
    { name: "首页", kind: "页面", go: () => s.go("home") },
    { name: "发现", kind: "页面", go: () => s.go("discover") },
    { name: "我的模组（已安装）", kind: "页面", go: () => s.go("installed") },
    { name: "下载", kind: "页面", go: () => s.go("downloads") },
    ...SETTINGS.map(([id, name]) => ({ name, kind: "设置", go: () => s.go("settings", id) })),
    { name: "检查更新", kind: "操作", go: () => void s.checkUpdates() },
    ...s.installed.map((i) => ({
      name: i.record.info.name,
      kind: "已安装",
      go: () => (mods.some((m) => m.uid === i.record.info.uid) ? s.openMod(i.record.info.uid) : s.go("installed", "all")),
    })),
    ...mods
      .filter((m) => !here.has(m.uid))
      .sort(byFeatured)
      .map((m) => ({ name: m.name, kind: CATEGORIES[m.category] ?? "其他", go: () => s.openMod(m.uid) })),
  ];
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const hits = all
    .filter((h) => words.every((w) => `${h.name} ${h.kind}`.toLowerCase().includes(w)))
    // A name that starts with the search comes first; otherwise the order above stays.
    .sort((a, b) => Number(b.name.toLowerCase().startsWith(q.toLowerCase())) - Number(a.name.toLowerCase().startsWith(q.toLowerCase())))
    .slice(0, 40);
  const pick = (h?: Hit) => {
    if (!h) return;
    onClose();
    h.go();
  };

  return (
    <Modal title="快速搜索" onClose={onClose}>
      <label className="search">
        <Search size={19} aria-hidden />
        <input
          data-focus
          value={q}
          placeholder="模组、页面或设置"
          aria-label="快速搜索"
          onChange={(e) => {
            setQ(e.target.value);
            setAt(0);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") pick(hits[at]);
            else if (e.key === "ArrowDown") setAt(Math.min(hits.length - 1, at + 1));
            else if (e.key === "ArrowUp") setAt(Math.max(0, at - 1));
            else return;
            e.preventDefault();
          }}
        />
      </label>
      {hits.length ? (
        <ul className="hits" ref={list}>
          {hits.map((h, i) => (
            <li key={`${h.kind}${h.name}${i}`}>
              <button type="button" className={i === at ? "at" : ""} onMouseMove={() => i !== at && setAt(i)} onClick={() => pick(h)}>
                <span>{h.name}</span>
                <small>{h.kind}</small>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="soft">没有匹配的结果。</p>
      )}
    </Modal>
  );
}
