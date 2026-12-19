import { useEffect, useState } from "react";
import { Check, ChevronDown, Copy, Download, ExternalLink, FolderOpen, Package, RefreshCw, Search, Share2, SlidersHorizontal, Trash2, X } from "lucide-react";
import { api, CATEGORIES, day, pickMod, size, VISE, type Installed, type Loose, type ModSets, type Preview } from "../api";
import { Art, Button, Category, Empty, Findings, gameMoved, Get, Head, Modal, Switch, Tabs, useStore, verdictText, VodkaTag } from "../ui";
import { Share } from "./Share";
import { Transfer } from "./Transfer";

const STATE = { on: "已启用", off: "已关闭", partly: "部分启用", fixed: "始终启用", damaged: "文件缺失" };
const NEEDS: Record<string, string> = { vise: "VISE", vicehook: "ViceHook", "scripthook-vi": "ScriptHook VI" };
const base = (p: string) => p.replace(/^.*[\\/]/, "");
const files = (n: number) => `${n} 个文件`;
function Remove({ mod, onClose }: { mod: Installed; onClose: () => void }) {
  const s = useStore();
  const [p, setP] = useState<Preview | null>(null);
  const [all, setAll] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const { id, info } = mod.record;
  useEffect(() => void api.uninstallPreview(id).then(setP, (e) => setError(String(e))), [id]);

  const go = async () => {
    setBusy(true);
    try {
      const kept = await api.uninstall(id, all);
      s.toast(kept.length ? `已卸载。安装后修改过的 ${files(kept.length)} 保留在原处。` : "已卸载");
      onClose();
      await s.reload();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };

  return (
    <Modal
      title={`卸载 ${info.name}？`}
      onClose={onClose}
      locked={busy}
      foot={
        <>
          <Button onClick={onClose} disabled={busy}>
            取消
          </Button>
          <Button kind="danger" busy={busy} disabled={!p} onClick={go}>
            卸载
          </Button>
        </>
      }
    >
      {error && (
        <p className="bad-text" role="alert">
          {error}
        </p>
      )}
      {p && (
        <>
          {p.dependents.length > 0 && (
            <p className="bad-text">这些模组依赖它，卸载后将无法使用：{p.dependents.join("、")}</p>
          )}
          <p>
            将移除 {files(p.remove.length)}{p.restore.length ? `，并恢复 ${files(p.restore.length)} 的原始文件` : ""}。Palm 会保留备份，你可以
            在设置中撤销此操作。
          </p>
          {p.kept.length > 0 && <p className="soft">游戏文件夹中的 {files(p.kept.length)} 之后发生了变化（可能是游戏更新导致的），Palm 会把它们保持原样。</p>}
      {p.missing.length > 0 && <p className="soft">已不存在：{files(p.missing.length)}。</p>}
          {p.changed.length > 0 && (
            <>
              <p>安装后发生变更的文件（由你或模组改动）：</p>
              <ul className="paths">
                {p.changed.map((f) => (
                  <li key={f}>{f}</li>
                ))}
              </ul>
              <label className="check">
                <input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} /> 同时移除这些
              </label>
            </>
          )}
        </>
      )}
    </Modal>
  );
}

/** Edit the text files a mod keeps its options in. */
function Options({ id, name, paths, onClose }: { id: string; name: string; paths: string[]; onClose: () => void }) {
  const s = useStore();
  const [path, setPath] = useState(paths[0]);
  const [was, setWas] = useState<string | null>(null);
  const [now, setNow] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    setWas(null);
    setError("");
    api.readOptions(id, path).then(
      (t) => {
        setWas(t);
        // A text box has no carriage returns; they are put back on saving.
        setNow(t.replace(/\r\n/g, "\n"));
      },
      (e) => setError(String(e)),
    );
  }, [id, path]);
  const changed = was !== null && now !== was.replace(/\r\n/g, "\n");
  const save = async () => {
    setBusy(true);
    try {
      await api.writeOptions(id, path, was!, was!.includes("\r\n") ? now.replace(/\n/g, "\r\n") : now);
      s.toast(`${base(path)} 已保存`);
      onClose();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };
  return (
    <Modal
      wide
      title={`${name} 设置`}
      onClose={onClose}
      locked={busy}
      foot={
        <>
          <Button onClick={onClose} disabled={busy}>
            {changed ? "放弃更改" : "关闭"}
          </Button>
          <Button kind="main" busy={busy} disabled={!changed} onClick={save}>
            保存
          </Button>
        </>
      }
    >
      {paths.length > 1 && (
        <select value={path} disabled={changed} onChange={(e) => setPath(e.target.value)} aria-label="文件">
          {paths.map((p) => (
            <option key={p} value={p}>
              {base(p)}
            </option>
          ))}
        </select>
      )}
      {error && (
        <p className="bad-text" role="alert">
          {error}
        </p>
      )}
      {was !== null && (
        <textarea className="edit" spellCheck={false} aria-label={base(path)} value={now} onChange={(e) => setNow(e.target.value)} />
      )}
      <p className="soft">大多数模组会在游戏启动时读取此文件。每一行的作用由模组作者决定。</p>
    </Modal>
  );
}

/** Switch a whole selection of mods at once. `brief` only offers sets that exist. */
export function Sets({ brief }: { brief?: boolean }) {
  const s = useStore();
  const [all, setAll] = useState<ModSets | null>(null);
  const [name, setName] = useState<string | null>(null);
  const [drop, setDrop] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => void api.modSets().then(setAll, () => setAll(null)), [s.tick]);
  const run = async (action: Parameters<typeof api.setAction>[0], n = "", done?: string) => {
    setBusy(true);
    const ok = await s.attempt(() => api.setAction(action, n), done);
    await s.reload();
    setBusy(false);
    return ok;
  };
  if (!all || !s.boot.runner) return null;
  const stop = busy || s.boot.runner.running;
  const free = (name ?? "").trim();
  const save = () => void run("save", free, `已保存组合「${free}」`).then((ok) => ok && setName(null));
  return (
    <div className="sets" role="group" aria-label="模组组合">
      <b>模组组合</b>
      <Button
        kind={all.paused ? "main" : "plain"}
        disabled={stop}
        onClick={() => void (all.paused ? run("back", "", "你的模组已恢复启用") : run("off", "", "已关闭全部模组，可在此重新开启。"))}
      >
        {all.paused ? "重新启用模组" : "关闭全部模组"}
      </Button>
      <div className="chips">
        {all.sets.map((x) => (
          <span key={x.name} className="chip">
            <button type="button" aria-pressed={x.active} disabled={stop} title={`只启用 ${x.name} 中的模组`} onClick={() => void run("use", x.name, `已启用 ${x.name}`)}>
              {x.name}
            </button>
            {!brief && (
              <button type="button" className="icon" aria-label={`删除组合 ${x.name}`} onClick={() => setDrop(x.name)}>
                <X size={13} />
              </button>
            )}
          </span>
        ))}
      </div>
      {!brief && (
        <Button kind="quiet" disabled={busy} onClick={() => setName("")}>
          保存为组合
        </Button>
      )}
      {name !== null && (
        <Modal
          title="保存为组合"
          onClose={() => setName(null)}
          foot={
            <Button kind="main" busy={busy} disabled={!free} onClick={save}>
              {all.sets.some((x) => x.name === free) ? "替换组合" : "保存组合"}
            </Button>
          }
        >
          <label className="field">
            名称
            <input data-focus maxLength={40} value={name} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && free && save()} placeholder="例如：写实风格" />
          </label>
          <p className="soft">Palm 会记住现在启用的模组。之后选择该组合时，将只启用这些模组并关闭其他所有模组（包括你今天之后新增的模组）。</p>
        </Modal>
      )}
      {drop && (
        <Modal
          title={`删除组合 ${drop}？`}
          onClose={() => setDrop("")}
          foot={
            <>
              <Button onClick={() => setDrop("")}>取消</Button>
              <Button kind="danger" busy={busy} onClick={() => void run("delete", drop).then(() => setDrop(""))}>
                删除组合
              </Button>
            </>
          }
        >
          <p>你的模组仍保持安装状态，不会发生任何变化。</p>
        </Modal>
      )}
    </div>
  );
}

/** A reminder the user writes for themself, such as the key that opens a menu. */
function Note({ uid, name }: { uid: string; name: string }) {
  const s = useStore();
  const { settings } = s.boot;
  const was = settings.notes[uid] ?? "";
  const [text, setText] = useState(was);
  const save = () => {
    const now = text.trim();
    if (now === was) return;
    const { [uid]: _, ...notes } = settings.notes;
    if (now) notes[uid] = now;
    void s.attempt(async () => s.setBoot(await api.saveSettings({ ...settings, notes })), now ? "备注已保存" : "备注已移除");
  };
  return (
    <label className="field">
      你的备注
      <input
        maxLength={200}
        value={text}
        aria-label={`关于 ${name} 的备注`}
        placeholder="例如：打开其菜单的快捷键"
        onChange={(e) => setText(e.target.value)}
        onBlur={save}
        onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
      />
    </label>
  );
}

const isOn = (m: Installed, vise?: { enabled: boolean } | null) => (m.record.info.uid === VISE && vise ? vise.enabled : m.state !== "off");

function Row({ mod, onRemove }: { mod: Installed; onRemove: () => void }) {
  const s = useStore();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [options, setOptions] = useState<string[]>([]);
  const [editing, setEditing] = useState(false);
  const { record: r, state, health } = mod;
  useEffect(() => {
    if (open) void api.optionFiles(r.id).then(setOptions, () => setOptions([]));
  }, [open, r.id, s.tick]);
  const running = s.boot.runner?.running;
  const vise = r.info.uid === VISE && s.boot.runner?.vise;
  const on = isOn(mod, vise || null);
  const note = s.boot.settings.notes[r.info.uid];
  return (
    <li className={`mod ${open ? "open" : ""} ${on ? "" : "dim"}`}>
      <div className="line">
        <Art mod={r.info} />
        <div className="who">
          <b>{r.info.name}</b>
          <small>{[r.version, r.info.author || "手动添加", on && mod.vodka.kind === "none" && "未在 Vodka 测试"].filter(Boolean).join(" · ")}</small>
          {note && <small className="mine">{note}</small>}
        </div>
        {on && health.verdict !== "green" && (
          <button type="button" className={`health ${health.verdict}`} onClick={() => setOpen(true)}>
            <span className={`dot ${health.verdict === "red" ? "bad" : "warn"}`} />
            {verdictText(health)}
          </button>
        )}
        {(s.updates?.updates[r.id] || s.jobs[r.info.uid]) && <Get mod={r.info} />}
        {!vise && (state === "fixed" || state === "damaged" || state === "partly") && <small>{STATE[state]}</small>}
        {(vise || (state !== "fixed" && state !== "damaged")) && (
          <Switch
            on={on}
            disabled={busy || running}
            label={`${on ? "关闭" : "启用"} ${r.info.name}`}
            onChange={async (v) => {
              setBusy(true);
              await s.attempt(() => (vise ? api.toggleVise(v) : api.setEnabled(r.id, v)));
              await s.reload();
              setBusy(false);
            }}
          />
        )}
        <button type="button" className="icon" aria-expanded={open} aria-label={`${r.info.name} 的详情`} onClick={() => setOpen(!open)}>
          <ChevronDown size={18} />
        </button>
      </div>
      {open && (
        <div className="more">
          <div className="row">
            <Category id={r.info.category} />
            <VodkaTag word={mod.vodka} />
            <small>安装于 {day(r.installedAt)}</small>
          </div>
          {r.adopted && (
            <p className="soft">这个文件原本就在你的模组文件夹中。Palm 只跟踪这一个文件，不跟踪模组可能用到的其他文件。</p>
          )}
          {r.needs.length > 0 && <p className="soft">需要 {r.needs.map((n) => NEEDS[n] ?? n).join("、")}</p>}
          <Findings list={health.findings.filter((f) => f.level === "block" || f.level === "warn")} />
          {gameMoved(mod) && (
            <Button icon={<Check size={15} />} onClick={() => void s.attempt(() => api.stillWorks([r.id]), "已记录").then(s.reload)}>
              它仍然可用
            </Button>
          )}
          <Note uid={r.info.uid} name={r.info.name} />
          <details>
            <summary>
              {files(r.files.length)}
              {r.files.some((f) => f.game) && "，其中一些位于你的游戏文件夹。在你卸载此模组之前，它们会一直保持替换状态"}
            </summary>
            <ul className="paths">
              {r.files.map((f) => (
                <li key={f.path}>
                  {f.path}
                  {f.backup ? "（已保留原文件）" : ""}
                </li>
              ))}
            </ul>
          </details>
          <div className="row">
            {options.length > 0 && (
              <Button icon={<SlidersHorizontal size={15} />} onClick={() => setEditing(true)}>
                模组设置
              </Button>
            )}
            {r.info.repo && <Button onClick={() => s.openMod(r.info.uid)}>详情</Button>}
            {r.info.page && (
              <Button icon={<ExternalLink size={15} />} onClick={() => void s.attempt(() => api.openUrl(r.info.page))}>
                原页面
              </Button>
            )}
            {r.files[0] && (
              <Button icon={<FolderOpen size={15} />} onClick={() => void s.attempt(() => api.reveal(r.files[0].path.replace(/[\\/][^\\/]+$/, "")))}>
                打开文件夹
              </Button>
            )}
            <Button kind="danger" icon={<Trash2 size={15} />} onClick={onRemove} disabled={running}>
              卸载
            </Button>
          </div>
        </div>
      )}
      {editing && <Options id={r.id} name={r.info.name} paths={options} onClose={() => setEditing(false)} />}
    </li>
  );
}

/** Mods in Vodka's folders that Palm did not put there. */
function ByHand({ list }: { list: Loose[] }) {
  const s = useStore();
  const [busy, setBusy] = useState(false);
  const run = async (f: () => Promise<unknown>, done?: string) => {
    setBusy(true);
    await s.attempt(f, done);
    await s.reload();
    setBusy(false);
  };
  if (!list.length) return null;
  const stop = busy || s.boot.runner?.running;
  return (
    <section>
      <h2>手动添加</h2>
      <p className="soft">这些文件已经存在于你的 {s.boot.runner?.name ?? "Vodka"} 文件夹中。点击「接管」即可用 Palm 检查并卸载它。</p>
      <ul className="mods tight">
        {list.map((f) => (
          <li key={f.path} className={`mod ${f.enabled ? "" : "dim"}`}>
            <div className="line">
              <div className="who">
                <b className="path">{f.name}</b>
                <small>
                  {size(f.size)}
                  {f.shadowed ? "。已跳过，因为有同名文件优先加载" : ""}
                </small>
              </div>
              <Button kind="quiet" disabled={stop} onClick={() => void run(() => api.adopt(f.path), "Palm 现在接管了它")}>
                接管
              </Button>
              <Switch
                on={f.enabled}
                disabled={stop}
                label={`${f.enabled ? "关闭" : "启用"} ${f.name}`}
                onChange={(on) => void run(() => api.toggleFile(f.path, on))}
              />
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}

const SORTS: Record<string, string> = { attention: "问题优先", name: "名称", changed: "最近变更", type: "模组类型" };
const VERDICT = { red: 0, yellow: 1, green: 2 };
const typeOf = (m: Installed) => CATEGORIES[m.record.info.category] ?? "其他";
// Kept while the app runs.
const kept = { sort: "attention" };

export function InstalledPage() {
  const s = useStore();
  const [removing, setRemoving] = useState<Installed | null>(null);
  const [busy, setBusy] = useState(false);
  const [sharing, setSharing] = useState(false);
  const [copying, setCopying] = useState(false);
  const [q, setQ] = useState("");
  const [sort, setSort] = useState(kept.sort);
  const [loose, setLoose] = useState<Loose[]>([]);
  kept.sort = sort;
  useEffect(() => void api.modFiles().then((f) => setLoose(f.filter((x) => !x.owner)), () => setLoose([])), [s.tick]);

  const vise = s.boot.runner?.vise;
  const byName = (a: Installed, b: Installed) => a.record.info.name.localeCompare(b.record.info.name);
  const order: Record<string, (a: Installed, b: Installed) => number> = {
    attention: (a, b) => VERDICT[a.health.verdict] - VERDICT[b.health.verdict],
    name: () => 0,
    changed: (a, b) => b.record.updatedAt.localeCompare(a.record.updatedAt),
    type: (a, b) => typeOf(a).localeCompare(typeOf(b)),
  };
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const text = (m: Installed) =>
    [m.record.info.name, m.record.info.author, typeOf(m), s.boot.settings.notes[m.record.info.uid]].join(" ").toLowerCase();
  const found = s.installed.filter((m) => words.every((w) => text(m).includes(w))).sort((a, b) => order[sort](a, b) || byName(a, b));
  const hand = loose.filter((f) => words.every((w) => f.name.toLowerCase().includes(w)));
  const parts: Record<string, Installed[]> = {
    all: found,
    attention: found.filter((m) => isOn(m, vise) && m.health.verdict !== "green"),
    updates: found.filter((m) => s.updates?.updates[m.record.id]),
    off: found.filter((m) => !isOn(m, vise)),
    hand: [],
  };
  const view = s.views.installed && s.views.installed in parts ? s.views.installed : "all";
  const list = parts[view];
  const groups = sort === "type" ? [...new Set(list.map(typeOf))].map((t) => [t, list.filter((m) => typeOf(m) === t)] as const) : [["", list] as const];
  const waiting = s.installed.filter((m) => s.updates?.updates[m.record.id] && !s.jobs[m.record.info.uid]);
  const none: Record<string, [string, string]> = {
    attention: ["没有需要关注的模组", "Palm 没有发现已启用模组存在问题。"],
    updates: ["没有等待的更新", "点击「检查更新」可再次查询。"],
    off: ["没有已关闭的模组", "你关闭的模组会显示在这里。"],
    hand: ["没有散落的文件", "你手动放进 Vodka 文件夹的模组会显示在这里。"],
  };
  const fromFile = async () => {
    const p = await pickMod();
    if (p) s.install({ key: p, name: base(p), from: { file: p } });
  };
  return (
    <>
      <Head
        title="我的模组"
        text={
          s.boot.runner?.running
            ? `${s.boot.runner.name} 正在运行。关闭游戏后才能更改模组。`
            : s.boot.targets.length > 1 && s.boot.runner
              ? `${s.boot.runner.name} 中的模组。可在左下角切换运行器。`
              : undefined
        }
      >
        {Object.keys(s.jobs).some((k) => k.includes(":\\")) && <small>正在安装你的文件</small>}
        {waiting.length > 1 && (
          <Button
            kind="main"
            icon={<Download size={16} />}
            disabled={s.boot.runner?.running}
            onClick={() => waiting.forEach((m) => s.install({ key: m.record.info.uid, name: m.record.info.name }))}
          >
            全部更新（{waiting.length}）
          </Button>
        )}
        <Button
          icon={<RefreshCw size={16} />}
          busy={busy}
          disabled={!s.installed.length}
          onClick={async () => {
            setBusy(true);
            await s.checkUpdates();
            setBusy(false);
          }}
        >
          检查更新
        </Button>
        <Button icon={<Package size={16} />} onClick={() => void fromFile()}>
          从文件安装
        </Button>
        <Button icon={<Share2 size={16} />} onClick={() => setSharing(true)}>
          分享列表
        </Button>
        {s.boot.targets.length > 1 && (
          <Button icon={<Copy size={16} />} onClick={() => setCopying(true)}>
            {s.boot.targets.length > 2 ? "复制到另一个运行器" : `复制到 ${s.boot.targets[1].name}`}
          </Button>
        )}
      </Head>
      <Tabs
        label="显示"
        value={view}
        onChange={(v) => s.setView("installed", v)}
        items={[
          ["all", "全部模组", parts.all.length],
          ["attention", "需要关注", parts.attention.length],
          ["updates", "更新", parts.updates.length],
          ["off", "已关闭", parts.off.length],
          ["hand", "手动添加", hand.length],
        ]}
      />
      {(view === "all" || view === "off") && <Sets />}
      {(s.installed.length > 0 || loose.length > 0) && (
        <div className="tools slim">
          <label className="search">
            <Search size={17} aria-hidden />
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="搜索你的模组和备注" aria-label="搜索已安装的模组" />
            {q && (
              <button type="button" className="icon" aria-label="清除搜索" onClick={() => setQ("")}>
                <X size={16} />
              </button>
            )}
          </label>
          <select value={sort} onChange={(e) => setSort(e.target.value)} aria-label="排序方式">
            {Object.entries(SORTS).map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </div>
      )}
      {groups.map(([title, mods]) => (
        <section key={title} hidden={!mods.length}>
          {title && <h2>{title}</h2>}
          <ul className="mods">
            {mods.map((m) => (
              <Row key={m.record.id} mod={m} onRemove={() => setRemoving(m)} />
            ))}
          </ul>
        </section>
      ))}
      {(view === "all" || view === "hand") && <ByHand list={hand} />}
      {!list.length &&
        !(hand.length && (view === "all" || view === "hand")) &&
        (q ? (
          <Empty title="没有匹配的模组" text="试试减少关键词，或换一个标签页。">
            <Button onClick={() => setQ("")}>清除搜索</Button>
          </Empty>
        ) : view !== "all" ? (
          <Empty title={none[view][0]} text={none[view][1]} />
        ) : (
          <Empty title="还没有安装任何模组" text="安装的模组会显示在这里，你可以关闭或移除它们。也可以把模组文件直接拖到此窗口。">
            <Button kind="main" onClick={() => s.go("discover")}>
              发现模组
            </Button>
          </Empty>
        ))}
      {removing && <Remove mod={removing} onClose={() => setRemoving(null)} />}
      {sharing && <Share onClose={() => setSharing(false)} />}
      {copying && <Transfer onClose={() => setCopying(false)} />}
    </>
  );
}