import { useMemo, useState } from "react";
import { Link2, RefreshCw, Search, X } from "lucide-react";
import { ago, api, CATEGORIES, type Listed } from "../api";
import { Button, Empty, Ghosts, isNew, Modal, ModCard, Tabs, useStore } from "../ui";

const proof = (m: Listed) => ({ works: 6, early: 3, author: 2, none: 1, mixed: 0, broken: -6 })[m.vodka.kind];
const score = (m: Listed) => (m.image ? 8 : 0) + proof(m) + Math.log2(1 + m.stars + m.likes * 2 + m.vodka.yes);
export const byFeatured = (a: Listed, b: Listed) => score(b) - score(a);

const SORTS: Record<string, [string, (a: Listed, b: Listed) => number]> = {
  featured: ["推荐", byFeatured],
  popular: ["最多点赞", (a, b) => b.stars + b.likes - (a.stars + a.likes)],
  updated: ["最近更新", (a, b) => (b.updated ?? "").localeCompare(a.updated ?? "")],
  listed: ["最新上架", (a, b) => (b.listed ?? "").localeCompare(a.listed ?? "")],
  name: ["名称", (a, b) => a.name.localeCompare(b.name)],
};
const group = (c: string) => (c === "unsorted" ? "other" : c);

// Kept while the app runs, so going back from a mod lands on the same list.
const kept = { q: "", cat: "", sort: "featured", works: false, saved: false, fresh: false, hide: false };
/** Open Discover on one filter alone. */
export const showOnly = (f: "saved" | "fresh") => Object.assign(kept, { q: "", cat: "", works: false, saved: false, fresh: false, hide: false, [f]: true });

export function Discover() {
  const s = useStore();
  const [q, setQ] = useState(kept.q);
  const [cat, setCat] = useState(kept.cat);
  const [sort, setSort] = useState(kept.sort);
  const [works, setWorks] = useState(kept.works);
  const [saved, setSaved] = useState(kept.saved);
  const [fresh, setFresh] = useState(kept.fresh);
  const [hide, setHide] = useState(kept.hide);
  const [adding, setAdding] = useState(false);
  const [link, setLink] = useState("");
  const [busy, setBusy] = useState(false);
  Object.assign(kept, { q, cat, sort, works, saved, fresh, hide });

  const favs = s.boot.settings.favourites;
  const all = useMemo(() => s.catalogue?.mods ?? [], [s.catalogue]);
  // Every filter except the type, so each type's count says what choosing it would show.
  const matching = useMemo(() => {
    const words = q.toLowerCase().split(/\s+/).filter(Boolean);
    const here = new Set(s.installed.map((i) => i.record.info.uid));
    return all
      .filter((m) => !works || m.vodka.kind === "works")
      .filter((m) => !saved || favs.includes(m.uid))
      .filter((m) => !fresh || isNew(m))
      .filter((m) => !hide || !here.has(m.uid))
      .filter((m) => words.every((w) => `${m.name} ${m.summary} ${m.author}`.toLowerCase().includes(w)))
      .sort(SORTS[sort][1]);
  }, [all, q, sort, works, saved, fresh, hide, favs, s.installed]);
  const shown = matching.filter((m) => !cat || group(m.category) === cat);
  const cats = Object.keys(CATEGORIES).filter((c) => c !== "unsorted" && all.some((m) => group(m.category) === c));
  const filters: [name: string, on: boolean, set: (v: boolean) => void, title: string][] = [
    ["本周新增", fresh, setFresh, "最近七天内首次上架的模组"],
    ["Vodka 已验证", works, setWorks, "至少 3 位测试者，其中四分之三表示可用"],
    ["已收藏", saved, setSaved, "你用爱心标记的模组"],
    ["隐藏已安装", hide, setHide, "不显示你已经安装的模组"],
  ];  const reset = () => {
    setQ("");
    setCat("");
    setWorks(false);
    setSaved(false);
    setFresh(false);
    setHide(false);
  };

  const add = async () => {
    setBusy(true);
    const ok = await s.attempt(async () => {
      const m = await api.addLink(link);
      await s.refreshCatalogue(false);
      s.openMod(m.uid);
    });
    setBusy(false);
    if (ok) setAdding(false);
  };

  return (
    <>
      <div className="tools">
        <label className="search">
          <Search size={19} aria-hidden />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={`搜索 ${all.length || ""} 个 GTA VI 模组`} aria-label="搜索模组" />
          {q && (
            <button type="button" className="icon" aria-label="清除搜索" onClick={() => setQ("")}>
              <X size={16} />
            </button>
          )}
        </label>
        <select value={sort} onChange={(e) => setSort(e.target.value)} aria-label="排序方式">
          {Object.entries(SORTS).map(([id, [name]]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
        <button type="button" className="icon box" aria-label="通过链接添加模组" title="通过链接添加模组" onClick={() => setAdding(true)}>
          <Link2 size={18} />
        </button>
        <button type="button" className="icon box" aria-label="刷新" title="刷新" disabled={s.loading} onClick={() => void s.refreshCatalogue(true)}>
          <RefreshCw size={18} className={s.loading ? "spin" : ""} />
        </button>
      </div>
      <Tabs
        label="模组类型"
        value={cat}
        onChange={setCat}
        items={["", ...cats].map((c) => [c, c ? CATEGORIES[c] : "全部", c ? matching.filter((m) => group(m.category) === c).length : matching.length])}
      />
      <div className="chips" role="group" aria-label="筛选">
        {filters.map(([name, on, set, title]) => (
          <button key={name} type="button" aria-pressed={on} title={title} onClick={() => set(!on)}>
            {name}
          </button>
        ))}
        {(q || cat || filters.some((f) => f[1])) && (
          <Button kind="quiet" onClick={reset}>
            清除筛选
          </Button>
        )}
      </div>
      {s.catalogue?.sources
        .filter((x) => x.error || x.stale)
        .map((x) => (
          <div key={x.id} className="note">
            <p>
              {s.boot.sources.find((i) => i.id === x.id)?.name}{" "}
              {x.error ? `读取失败：${x.error}` : `无法访问，正在显示 ${ago(x.fetchedAt)} 的列表。`}
            </p>
          </div>
        ))}
      {shown.length ? (
        <div className="grid">
          {shown.map((m) => (
            <ModCard key={m.uid} mod={m} />
          ))}
        </div>
      ) : s.loading || !s.catalogue ? (
        <Ghosts n={9} />
      ) : all.length ? (
        <Empty title="没有匹配的模组" text={saved && !favs.length ? "点击模组上的爱心，把它收藏起来稍后再看。" : "试试减少关键词，或换一个分类。"}>
          <Button onClick={reset}>显示全部模组</Button>
        </Empty>
      ) : (
        <Empty title="暂无可显示的模组" text="所有来源都无法读取。请检查网络连接后刷新。" />
      )}
      {adding && (
        <Modal
          title="从 GitHub 添加模组"
          onClose={() => setAdding(false)}
          foot={
            <Button kind="main" busy={busy} disabled={!link.trim()} onClick={add}>
              添加模组
            </Button>
          }
        >
          <label className="field">
            仓库地址
            <input data-focus value={link} onChange={(e) => setLink(e.target.value)} placeholder="https://github.com/author/mod" />
          </label>
          <p className="soft">你自己添加的模组未经任何人审核，请只添加你信任的模组。</p>
        </Modal>
      )}
    </>
  );
}