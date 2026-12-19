import { useEffect, useState } from "react";
import { ArrowRight, Copy, FolderOpen, FolderSearch, Search, TriangleAlert } from "lucide-react";
import { ago, api, pickFolder, pickRunner, type RunnerSaves, type RunnerTarget } from "../api";
import { Button, Head, Modal, Tabs, useStore } from "../ui";
import { Transfer } from "./Transfer";

/** The runners Palm officially supports, and how to recognise each one's exe. */
const KINDS: [name: string, file: RegExp, hint: string][] = [
  ["Vodka", /[\\/]vodka[^\\/]*\.exe$/i, "请选择 vodka.exe 本身，而不是它的启动器。"],
  ["Shadder", /[\\/]shadder[^\\/]*engine[^\\/]*\.exe$/i, "请选择 Shadder 的 engine 文件夹中的引擎 exe，而不是 Shadder.exe。"],
];
/** The name the app gives a custom mod folder. */
const CUSTOM = "自定义文件夹";

/** Folders as one compact list: label, path, and a button to open it. */
function Paths({ rows }: { rows: [label: string, path: string | null][] }) {
  const s = useStore();
  return (
    <dl className="paths">
      {rows.map(([label, path]) => (
        <div key={label}>
          <dt>{label}</dt>
          <dd className="path" title={path ?? undefined}>
            {path ?? "尚未找到"}
          </dd>
          {path ? (
            <button className="icon" aria-label={`打开${label}`} title="打开" onClick={() => void s.attempt(() => api.reveal(path))}>
              <FolderOpen size={15} />
            </button>
          ) : (
            <span />
          )}
        </div>
      ))}
    </dl>
  );
}

/** Things wrong with a runner, each on its own line. */
function Problems({ t }: { t: RunnerTarget }) {
  const list = [t.error, ...t.warnings].filter(Boolean) as string[];
  if (!list.length) return null;
  return (
    <ul className="problems" role="alert">
      {list.map((w) => (
        <li key={w}>
          <TriangleAlert size={15} aria-hidden />
          {w}
        </li>
      ))}
    </ul>
  );
}

function status(t: RunnerTarget | undefined) {
  if (!t) return ["", "未设置"];
  if (t.error) return ["bad", "需要处理"];
  if (t.warnings.length) return ["warn", "模组可能无法加载"];
  if (t.running) return ["warn", "运行中"];
  return ["ok", t.current ? "使用中" : "就绪"];
}

function Card({ kind, file, hint, t, onCopy }: { kind: string; file: RegExp; hint: string; t?: RunnerTarget; onCopy: (to: string) => void }) {
  const s = useStore();
  const [busy, setBusy] = useState("");
  const busyAny = !!busy || !!s.boot.runner?.running;
  const [look, word] = status(t);
  const add = async (exe: string | null) => {
    if (!exe) return;
    if (!file.test(exe)) return s.toast(hint, true);
    await s.attempt(async () => s.setBoot(await api.addTarget(exe)), `已设置 ${kind}`);
    await s.reload();
  };
  const find = async () => {
    setBusy("find");
    try {
      const f = await api.findFolders();
      const hit = f.runners.find((r) => file.test(r.path));
      if (hit) await add(hit.path);
      else s.toast(`Palm 在这台电脑上没有找到 ${kind}，请自行选择它的 exe。`, true);
    } catch (e) {
      s.toast(String(e), true);
    }
    setBusy("");
  };
  const use = async () => {
    setBusy("use");
    await s.useRunner(t!.exe);
    s.toast(`Palm 现在安装模组到 ${kind}`);
    setBusy("");
  };
  // The other official runner, to copy this one's mods into.
  const other = t && s.boot.targets.find((o) => o.exe !== t.exe && o.name !== CUSTOM && !o.error);
  const facts = t && [t.version && `v${t.version.replace(/^v/, "")}`, `${t.mods} 个模组`].filter(Boolean).join(" · ");
  return (
    <section className={`panel runner ${t?.current ? "current" : ""}`}>
      <div className="runner-top">
        <h2>{kind}</h2>
        {facts && <span className="soft num">{facts}</span>}
        <span className={`state ${look}`}>
          <span className={`dot ${look}`} />
          {word}
        </span>
      </div>
      {t ? (
        <>
          <Problems t={t} />
          <Paths
            rows={[
              ["程序", t.exe],
              ["模组", t.modsDir],
              ["存档", t.saves],
            ]}
          />
          <div className="row">
            {!t.current && (
              <Button kind="main" busy={busy === "use"} disabled={busyAny || !!t.error} onClick={() => void use()}>
                使用 {kind}
              </Button>
            )}
            {other && (
              <Button icon={<Copy size={15} />} disabled={busyAny} onClick={() => onCopy(other.exe)}>
                复制模组到 {other.name}
              </Button>
            )}
            {t.dir && (
              <Button kind="quiet" icon={<FolderOpen size={15} />} onClick={() => void s.attempt(() => api.reveal(t.dir!))}>
                文件夹
              </Button>
            )}
            <Button kind="quiet" disabled={busyAny} onClick={() => void pickRunner().then(add)}>
              更改
            </Button>
            {!t.current && (
              <Button kind="quiet" disabled={busyAny} onClick={() => void s.attempt(async () => s.setBoot(await api.forgetTarget(t.exe)), `已从列表中移除 ${kind}。它的文件和模组会保留。`)}>
                移除
              </Button>
            )}
          </div>
        </>
      ) : (
        <div className="row">
          <p className="soft grow">{hint}</p>
          <Button icon={<Search size={15} />} busy={busy === "find"} disabled={busyAny} onClick={() => void find()}>
            自动查找
          </Button>
          <Button disabled={busyAny} onClick={() => void pickRunner().then(add)}>
            选择 exe
          </Button>
        </div>
      )}
    </section>
  );
}

/** A mod folder the user picks without an official runner. Palm only copies files into it. */
function Custom() {
  const s = useStore();
  const t = s.boot.targets.find((x) => x.name === CUSTOM);
  const [path, setPath] = useState(t?.exe ?? "");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const locked = !!busy || !!s.boot.runner?.running;
  const save = async (dir: string) => {
    const clean = dir.trim().replace(/^"(.*)"$/, "$1");
    if (!clean) return setError("请输入文件夹路径，或点击「浏览」。");
    setBusy("save");
    setError("");
    try {
      s.setBoot(await api.addTarget(clean));
      setPath(clean);
      s.toast("已保存自定义文件夹");
      await s.reload();
    } catch (e) {
      setError(String(e));
    }
    setBusy("");
  };
  const use = async () => {
    setBusy("use");
    await s.useRunner(t!.exe);
    s.toast("Palm 现在会把模组安装到你的自定义文件夹");
    setBusy("");
  };
  const look = t ? (t.error ? "bad" : "ok") : "";
  return (
    <section className={`panel runner custom ${t?.current ? "current" : ""}`}>
      <div className="runner-top">
        <h2>自定义文件夹</h2>
        {t && <span className="soft num">{`${t.mods} ${t.mods === 1 ? "mod" : "mods"}`}</span>}
        <span className={`state ${look}`}>
          <span className={`dot ${look}`} />
          {!t ? "未设置" : t.error ? "需要处理" : t.current ? "使用中" : "已保存"}
        </span>
      </div>
      <p className="soft">用于 Palm 不支持的运行器。Palm 会把模组文件复制到这里，备份被替换的文件，并可以卸载它们。在这里无法启动游戏、读取存档或检查模组。</p>
      <form
        className="pathbox"
        onSubmit={(e) => {
          e.preventDefault();
          void save(path);
        }}
      >
        <label htmlFor="custom-path" className="sr-only">
          模组文件夹
        </label>
        <div className="row">
          <input
            id="custom-path"
            className="path"
            value={path}
            spellCheck={false}
            placeholder="C:\Games\GTA VI\mods"
            aria-invalid={!!error}
            aria-describedby={error ? "custom-error" : undefined}
            onChange={(e) => setPath(e.target.value)}
          />
          <Button icon={<FolderSearch size={15} />} disabled={locked} onClick={() => void pickFolder("选择要安装模组的文件夹").then((d) => d && (setPath(d), void save(d)))}>
            浏览
          </Button>
          <Button kind="main" busy={busy === "save"} disabled={locked || !path.trim() || path.trim() === t?.exe} onClick={() => void save(path)}>
            保存
          </Button>
        </div>
        {error && (
          <p id="custom-error" className="bad-text" role="alert">
            {error}
          </p>
        )}
      </form>
      {t && (
        <>
          <Problems t={t} />
          {!t.current && (
            <div className="row">
              <Button kind="main" busy={busy === "use"} disabled={locked || !!t.error} onClick={() => void use()}>
                把模组安装到这里
              </Button>
              <Button kind="quiet" disabled={locked} onClick={() => void s.attempt(async () => s.setBoot(await api.forgetTarget(t.exe)), "已从列表中移除自定义文件夹。它的文件会保留。")}>
                移除
              </Button>
            </div>
          )}
        </>
      )}
    </section>
  );
}

/** Each runner's saves, and importing one runner's saves into another, with a warning about mods. */
function Saves() {
  const s = useStore();
  const [list, setList] = useState<RunnerSaves[] | null>(null);
  const [ask, setAsk] = useState<{ from: RunnerSaves; to: RunnerSaves; mods: { id: string; name: string }[] } | null>(null);
  const [copy, setCopy] = useState<{ from: RunnerSaves; to: RunnerSaves } | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => void api.runnerSaves().then(setList, () => setList([])), [s.tick]);
  const check = (from: RunnerSaves, to: RunnerSaves) =>
    void s.attempt(async () => setAsk({ from, to, mods: await api.savesMissingMods(from.exe, to.exe) }));
  const run = async () => {
    if (!ask) return;
    setBusy(true);
    const ok = await s.attempt(() => api.importSaves(ask.from.exe, ask.to.exe), `${ask.from.name} 的存档已导入到 ${ask.to.name}`);
    setBusy(false);
    if (ok) {
      setAsk(null);
      setList(await api.runnerSaves().catch(() => list));
    }
  };
  const running = s.boot.targets.some((t) => t.running);
  if (!list) return <section className="panel"><p className="soft">正在查找存档…</p></section>;
  if (list.length < 2) return <section className="panel"><p className="soft">同时设置 Vodka 和 Shadder 后，就可以在两者之间转移存档。</p></section>;
  return (
    <>
      <section className="panel">
        <p className="soft">导入存档后，就可以在另一个运行器中继续玩同一个进度。目标位置已有的存档会先备份（设置 → 游戏存档）。</p>
        <ul className="save-list">
          {list.map((r) => (
            <li key={r.exe}>
              <span className={`dot ${r.saves ? "ok" : ""}`} />
              <b>{r.name}</b>
              <span className="soft num grow">
                {r.saves ? `${r.saves.slots ? `${r.saves.slots} 个槽位` : "已找到存档"}${r.saves.last ? ` · 上次保存于 ${ago(r.saves.last)}` : ""}` : "还没有存档"}
              </span>
              {r.saves &&
                list
                  .filter((o) => o.exe !== r.exe)
                  .map((o) => (
                    <Button key={o.exe} icon={<ArrowRight size={15} />} disabled={running} onClick={() => check(r, o)}>
                      导入到 {o.name}
                    </Button>
                  ))}
            </li>
          ))}
        </ul>
      </section>
      {ask && (
        <Modal
          title={`将 ${ask.from.name} 的存档导入到 ${ask.to.name}？`}
          onClose={() => !busy && setAsk(null)}
          locked={busy}
          foot={
            <>
              <Button onClick={() => setAsk(null)} disabled={busy}>
                取消
              </Button>
              {ask.mods.length > 0 && (
                <Button
                  kind="main"
                  disabled={busy}
                  onClick={() => {
                    setCopy({ from: ask.from, to: ask.to });
                    setAsk(null);
                  }}
                >
                  把模组复制到 {ask.to.name}
                </Button>
              )}
              <Button kind={ask.mods.length ? "danger" : "main"} busy={busy} onClick={() => void run()}>
                {ask.mods.length ? "仍然导入" : "导入存档"}
              </Button>
            </>
          }
        >
          <p>
            {ask.to.saves
              ? `${ask.to.name} 自己的存档将被替换。Palm 会先把它们复制到存档备份中，你可以在「设置 → 游戏存档」里恢复。`
              : `${ask.to.name} 还没有存档，因此不会替换任何内容。`}
          </p>
          {ask.mods.length > 0 && (
            <div className="note stack">
              <p>
                <b>
                  {ask.from.name} 启用了 {ask.mods.length} 个 {ask.to.name} 没有的模组。
                </b>{" "}
                用这些模组做出的存档可能依赖它们，所以在 {ask.to.name} 中有些东西可能无法正常工作。建议先把模组复制过去。
              </p>
              <p className="soft">{ask.mods.map((m) => m.name).join("、")}</p>
            </div>
          )}
        </Modal>
      )}
      {copy && (
        <Transfer
          start={{ from: copy.from.exe, to: copy.to.exe }}
          onClose={() => {
            const back = copy;
            setCopy(null);
            check(back.from, back.to); // comes back to the import, with the mods that are still missing
          }}
        />
      )}
    </>
  );
}

/** Switch between the official runners or a custom folder, and see and open their folders. */
export function Runners() {
  const s = useStore();
  const [tab, setTab] = useState(s.boot.runner?.name === CUSTOM ? "custom" : "official");
  const [copying, setCopying] = useState<{ from: string; to: string } | null>(null);
  return (
    <>
      <Head title="运行器" text={s.boot.runner?.running ? `${s.boot.runner.name} 正在运行。关闭游戏后才能切换。` : "每个运行器都有各自的模组。切换不会改动磁盘上的任何内容。"} />
      <Tabs
        label="运行器类型"
        value={tab}
        onChange={setTab}
        items={[
          ["official", "官方", 2],
          ["custom", "自定义"],
          ["saves", "存档"],
        ]}
      />
      <div className="page-swap runners" key={tab}>
        {tab === "saves" ? (
          <Saves />
        ) : tab === "official" ? (
          KINDS.map(([kind, file, hint]) => <Card key={kind} kind={kind} file={file} hint={hint} t={s.boot.targets.find((t) => t.name === kind)} onCopy={(to) => setCopying({ from: s.boot.targets.find((t) => t.name === kind)!.exe, to })} />)
        ) : (
          <Custom />
        )}
      </div>
      {copying && <Transfer start={copying} onClose={() => setCopying(null)} />}
    </>
  );
}
