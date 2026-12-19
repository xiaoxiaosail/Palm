import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Check, Compass, Cpu, Download, House, ScrollText, Layers, Minus, Play, Search, Settings as Gear, Square, TriangleAlert, X } from "lucide-react";
import { api, MOD_FILES, pickLauncher, type Boot, type Catalogue, type Installed, type Item, type Updates } from "./api";
import { useInstaller } from "./install";
import { play, setSounds } from "./sound";
import { Button, Ctx, playLabel, type Page, type Store } from "./ui";
import logo from "./logo.svg";
import { Home } from "./pages/Home";
import { Discover } from "./pages/Discover";
import { Details } from "./pages/Details";
import { InstalledPage } from "./pages/Installed";
import { Downloads } from "./pages/Downloads";
import { SettingsPage } from "./pages/Settings";
import { Setup } from "./pages/Setup";
import { AskDialog } from "./pages/Ask";
import { Finder } from "./pages/Finder";
import { Notes } from "./pages/Notes";
import { Legal } from "./pages/Legal";
import { Runners } from "./pages/Runners";

const NAV: [Page, string, typeof House][] = [
  ["home", "首页", House],
  ["discover", "发现", Compass],
  ["downloads", "下载", Download],
  ["runners", "运行器", Cpu],
  ["settings", "设置", Gear],
];

function Titlebar() {
  const w = getCurrentWindow();
  return (
    <div className="titlebar" data-tauri-drag-region>
      <span data-tauri-drag-region>Palm</span>
      <button type="button" aria-label="最小化" onClick={() => void w.minimize()}>
        <Minus size={15} />
      </button>
      <button type="button" aria-label="最大化或还原" onClick={() => void w.toggleMaximize()}>
        <Square size={12} />
      </button>
      <button type="button" className="close" aria-label="关闭" onClick={() => void w.close()}>
        <X size={16} />
      </button>
    </div>
  );
}

export function App() {
  const [boot, setBoot] = useState<Boot | null>(null);
  const [fatal, setFatal] = useState("");
  const [catalogue, setCatalogue] = useState<Catalogue | null>(null);
  const [loading, setLoading] = useState(false);
  const [installed, setInstalled] = useState<Installed[]>([]);
  const [updates, setUpdates] = useState<Updates | null>(null);
  const [items, setItems] = useState<Item[]>([]);
  const [page, setPage] = useState<Page>("home");
  // 从一个模组打开另一个模组时，返回键会回到前一个。
  const [trail, setTrail] = useState<string[]>([]);
  const mod = trail.at(-1) ?? null;
  const [views, setViews] = useState<Store["views"]>({});
  const [finding, setFinding] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [starting, setStarting] = useState(false);
  const [tick, setTick] = useState(0);
  const [toasts, setToasts] = useState<{ id: number; text: string; bad?: boolean; leaving?: boolean }[]>([]);
  const [palmUpdate, setPalmUpdate] = useState<string | null>(null);
  const [notes, setNotes] = useState<"update" | "asked" | null>(null);
  const [legal, setLegal] = useState(false);
  const [updating, setUpdating] = useState(false);
  const main = useRef<HTMLElement>(null);

  const dismiss = (id: number) => {
    setToasts((t) => t.map((x) => (x.id === id ? { ...x, leaving: true } : x)));
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), 220);
  };
  const toast = useCallback((text: string, bad?: boolean) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-2), { id, text, bad }]);
    setTimeout(() => dismiss(id), bad ? 9000 : 4000);
  }, []);

  const attempt = useCallback<Store["attempt"]>(
    async (f, done) => {
      try {
        await f();
        if (done) toast(done);
        return true;
      } catch (e) {
        toast(String(e), true);
        return false;
      }
    },
    [toast],
  );

  const reload = useCallback(async () => {
    await attempt(async () => {
      const [b, i] = await Promise.all([api.boot(), api.installed()]);
      setBoot(b);
      setInstalled(i);
      setTick((t) => t + 1);
    });
  }, [attempt]);

  const refreshCatalogue = useCallback(
    async (fresh: boolean) => {
      setLoading(true);
      await attempt(async () => setCatalogue(await api.catalogue(fresh)));
      setLoading(false);
      // 新增和变化的条目会在后台校验，通过后才会显示出来。
      void api.verifyListings().then(async (changed) => changed && setCatalogue(await api.catalogue(false)), () => {});
      // 已安装的模组会显示刚刚更新的当前测试结果。
      await attempt(async () => setInstalled(await api.installed()));
    },
    [attempt],
  );

  const installedNow = useCallback(
    async (name: string) => {
      toast(`${name} 已安装`);
      await reload();
    },
    [toast, reload],
  );
  const fail = useCallback((text: string) => toast(text, true), [toast]);
  const { jobs, ask, install, onDownloads } = useInstaller(installedNow, fail);

  // 为重要的按钮（无论在哪个页面）播放一声轻快的点击音。
  useEffect(() => {
    const on = (e: MouseEvent) => (e.target as Element).closest?.(".btn.main:enabled, button.get, .switch:enabled") && play("click");
    document.addEventListener("click", on);
    return () => document.removeEventListener("click", on);
  }, []);

  useEffect(() => {
    api
      .boot()
      .then(async (b) => {
        // 在显示第一个界面前先读取，避免误报"没有安装任何东西"。
        await api.installed().then(setInstalled, () => {});
        setBoot(b);
        if (b.settings.startupNotice) setLegal(true);
        if (b.showNotes) setNotes("update");
        if (b.settings.startPage === "installed" || NAV.some(([id]) => id === b.settings.startPage)) setPage(b.settings.startPage as Page);
        void refreshCatalogue(false).then(() => {
          if (b.settings.refreshOnStart && b.settings.onboarded) void api.checkUpdates().then(setUpdates, () => {});
        });
      })
      .catch((e) => setFatal(String(e)));
    void api.downloads().then(setItems);
    const off = listen<Item[]>("downloads", (e) => {
      setItems(e.payload);
      onDownloads(e.payload);
    });
    return () => void off.then((f) => f());
  }, [refreshCatalogue, onDownloads]);

  const updatePalm = useCallback(async () => {
    setUpdating(true);
    // 成功的话安装程序会关闭 Palm，所以回到这里就说明没有成功。
    await attempt(() => api.installAppUpdate());
    setUpdating(false);
  }, [attempt]);
  // 启动时发现新版本会立即安装；之后发现的新版本会等待用户点击。
  const auto = boot?.settings.autoUpdate;
  useEffect(() => {
    if (!auto) return;
    const check = (first: boolean) =>
      api.appUpdate().then(
        (v) => {
          setPalmUpdate(v);
          if (v && first) void updatePalm();
        },
        () => {}, // 离线，或不是通过安装程序安装的副本
      );
    void check(performance.now() < 20_000);
    const t = setInterval(() => void check(false), 4 * 3600_000);
    return () => clearInterval(t);
  }, [auto, updatePalm]);

  // 另一个窗口在前台时，Vodka 可能已被启动，或模组已被改动。
  useEffect(() => {
    const back = () => void reload();
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  }, [reload]);

  useEffect(() => {
    if (!boot) return;
    document.documentElement.dataset.accent = boot.settings.accent;
    setSounds(boot.settings.sounds);
    document.documentElement.dataset.still = String(boot.settings.reduceMotion);
  }, [boot]);

  useEffect(() => void main.current?.scrollTo(0, 0), [page, mod]);

  const playGame = useCallback(async () => {
    if (!boot) return;
    const { launcher, settings } = boot;
    if (!launcher) {
      const p = await pickLauncher();
      if (p) await attempt(async () => setBoot(await api.saveSettings({ ...settings, launcherExe: p })), "已设置启动器");
      return;
    }
    setStarting(true);
    const ok = await attempt(api.startGame, launcher.direct ? "正在启动游戏" : `正在打开 ${launcher.name}，请在那里点击"开始游戏"。`);
    // 启动器需要一点时间才能显示出来。
    setTimeout(() => {
      setStarting(false);
      void reload();
    }, ok ? 6000 : 0);
  }, [boot, attempt, reload]);

  // 模组已经到达那个版本后（无论怎样到达的），之前发现的更新就不再计数。
  const live = useMemo(() => {
    if (!updates) return null;
    const bare = (v: string | null) => (v ?? "").replace(/^v/i, "");
    const left = Object.entries(updates.updates).filter(([id, u]) => !installed.some((i) => i.record.id === id && bare(i.record.version) === bare(u.tag)));
    return { ...updates, updates: Object.fromEntries(left) };
  }, [updates, installed]);

  const store = useMemo<Store | null>(
    () =>
      boot && {
        boot, setBoot, setPalmUpdate, catalogue, loading, refreshCatalogue, installed, updates: live, reload, tick, items, page, jobs, toast, attempt,
        install: (t) => void install(t),
        checkUpdates: async () => {
          await attempt(async () => {
            const u = await api.checkUpdates();
            setUpdates(u);
            const n = Object.keys(u.updates).length;
            toast(u.errors.length ? `检查失败：${u.errors.join("；")}` : n ? `有 ${n} 个可用更新` : "未发现更新", u.errors.length > 0);
          });
        },
        views,
        setView: (p, v) => setViews((all) => ({ ...all, [p]: v })),
        go: (p, v) => {
          setTrail([]);
          setPage(p);
          if (v) setViews((all) => ({ ...all, [p]: v }));
        },
        openMod: (uid) => setTrail((t) => (t.at(-1) === uid ? t : [...t, uid])),
        playGame: () => void playGame(),
        useRunner: async (exe) => {
          if (await attempt(async () => setBoot(await api.saveSettings({ ...boot.settings, runnerExe: exe })))) await reload();
        },
        starting,
      },
    [views, playGame, starting, boot, catalogue, loading, refreshCatalogue, installed, live, reload, tick, items, page, jobs, install, toast, attempt],
  );

  // 通过 ref 读取，这样下面的监听器只会建立一次。
  const now = useRef(store);
  now.current = store;
  useEffect(() => {
    const ready = () => now.current?.boot.settings.onboarded && !document.querySelector("dialog[open]");
    const key = (e: KeyboardEvent) => {
      if (e.altKey && e.key === "ArrowLeft") return ready() && setTrail((t) => t.slice(0, -1));
      if (!e.ctrlKey || e.altKey || e.shiftKey) return;
      const k = e.key.toLowerCase();
      const to = k === "i" ? (["installed"] as const) : NAV[Number(k) - 1];
      if (k !== "k" && k !== "f" && !to) return;
      e.preventDefault();
      if (!ready()) return;
      const box = document.querySelector<HTMLInputElement>("main .search input");
      if (to) now.current!.go(to[0]);
      else if (k === "f" && box) box.select();
      else setFinding(true);
    };
    document.addEventListener("keydown", key);
    const off = getCurrentWindow().onDragDropEvent(({ payload: p }) => {
      if (p.type === "over") return;
      setDragging(p.type === "enter" && !!ready());
      const s = now.current;
      if (p.type !== "drop" || !s || !ready()) return;
      const name = (f: string) => f.replace(/^.*[\\/]/, "");
      const good = p.paths.filter((f) => MOD_FILES.includes(f.split(".").at(-1)!.toLowerCase()));
      if (!good.length) return s.toast(`请拖入模组文件：${MOD_FILES.join("、")}`, true);
      if (!s.boot.runner) {
        s.toast("请先设置你的 Vodka 文件夹，这样 Palm 才知道把模组装到哪里。", true);
        return s.go("settings", "folders");
      }
      s.go("installed", "all");
      good.forEach((f) => s.install({ key: f, name: name(f), from: { file: f } }));
    });
    return () => {
      document.removeEventListener("keydown", key);
      void off.then((f) => f());
    };
  }, []);

  if (fatal) return <div className="fatal">Palm 无法启动：{fatal}</div>;
  if (!store || !boot) return <Titlebar />;

  const active = items.filter((i) => i.state === "active" || i.state === "queued").length;
  const count: Partial<Record<Page, number>> = { downloads: active, installed: installed.filter((m) => live?.updates[m.record.id]).length };

  return (
    <Ctx.Provider value={store}>
      <Titlebar />
      {!boot.settings.onboarded ? (
        <Setup />
      ) : (
        <div className="shell" data-page={mod ? "details" : page}>
          <nav aria-label="主导航">
            <div className="brand">
              <img src={logo} alt="" width={34} height={34} />
              <div>
                <b>Palm</b>
                <small aria-live="polite">{boot.runner ? `正在管理 ${boot.runner.name}` : "未设置运行器"}</small>
              </div>
            </div>
            {NAV.map(([id, name, Icon]) => (
              <button key={id} type="button" aria-current={page === id ? "page" : undefined} onClick={() => {
                  if (page !== id || mod) play("nav");
                  store.go(id);
                }}>
                <Icon size={19} />
                <span>{name}</span>
                {!!count[id] && <i aria-label={`${count[id]} 个等待中`}>{count[id]}</i>}
              </button>
            ))}
            <button type="button" onClick={() => setFinding(true)}>
              <Search size={19} />
              <span>搜索</span>
              <kbd>Ctrl K</kbd>
            </button>
            <div className="push" />
            {palmUpdate && !updating && (
              <button type="button" className="fresh" onClick={() => void updatePalm()}>
                <Download size={19} />
                <span>更新到 {palmUpdate}</span>
              </button>
            )}
            {boot.runner && !boot.runner.custom && (page !== "home" || mod) && (
              <Button kind="main" icon={<Play size={15} fill="currentColor" />} busy={starting} disabled={boot.runner.running} onClick={store.playGame}>
                <span>{playLabel(boot)}</span>
              </Button>
            )}
            <button
              type="button"
              className="mine-btn"
              aria-current={page === "installed" && !mod ? "page" : undefined}
              title="你已安装的模组：开关、更新、卸载（Ctrl I）"
              onClick={() => {
                if (page !== "installed" || mod) play("nav");
                store.go("installed");
              }}
            >
              <Layers size={17} />
              <span>
                我的模组 <small>{installed.length}</small>
              </span>
              {!!count.installed && <i aria-label={`${count.installed} 个更新等待中`}>{count.installed}</i>}
            </button>
            <button type="button" className="notes-btn" onClick={() => setNotes("asked")}>
              <ScrollText size={17} />
              <span>更新日志</span>
            </button>
            <div className="status">
              <span className={`dot ${boot.runner ? (boot.runner.running ? "warn" : "ok") : "bad"}`} />
              {boot.targets.length > 1 ? (
                <select
                  value={boot.settings.runnerExe ?? ""}
                  aria-label="Palm 显示其模组的运行器"
                  title="Palm 显示并安装此运行器的模组"
                  onChange={(e) => void store.useRunner(e.target.value)}
                >
                  {boot.targets.map((t) => (
                    <option key={t.exe} value={t.exe} disabled={!!t.error}>
                      {t.current && boot.runner?.running ? `${t.name} 正在运行` : `${t.name}${t.current && boot.runner?.version ? ` ${boot.runner.version}` : ""}`}
                    </option>
                  ))}
                </select>
              ) : boot.runner ? (
                boot.runner.running ? `${boot.runner.name} 正在运行` : `${boot.runner.name} ${boot.runner.version ?? "就绪"}`
              ) : (
                "Vodka 未设置"
              )}
            </div>
          </nav>
          <main ref={main} key={mod ?? page}>
            {mod ? (
              <Details uid={mod} onBack={() => setTrail((t) => t.slice(0, -1))} />
            ) : page === "home" ? (
              <Home />
            ) : page === "discover" ? (
              <Discover />
            ) : page === "installed" ? (
              <InstalledPage />
            ) : page === "downloads" ? (
              <Downloads />
            ) : page === "runners" ? (
              <Runners />
            ) : (
              <SettingsPage />
            )}
          </main>
        </div>
      )}
      {ask && <AskDialog key={ask.review?.token ?? ask.uid} ask={ask} />}
      {finding && <Finder onClose={() => setFinding(false)} />}
      {legal && store && (
        <Legal
          onClose={(hide) => {
            setLegal(false);
            if (hide) void api.saveSettings({ ...boot!.settings, startupNotice: false }).then(setBoot, () => {});
          }}
        />
      )}
      {notes && !legal && store && (
        <Notes
          onClose={() => {
            // 更新后自动显示：关闭它即表示已阅。
            if (notes === "update") void api.notesSeen();
            setNotes(null);
          }}
        />
      )}
      {dragging && (
        <div className="drop" role="status">
          <Download size={40} />
          <b>松开即可安装</b>
          <small>Palm 会先检查该文件。</small>
        </div>
      )}
      {updating && (
        <div className="updating" role="status">
          <img src={logo} alt="" width={84} height={84} />
          <b>正在将 Palm 更新到 {palmUpdate}</b>
          <small>它会自行重启。</small>
        </div>
      )}
      <div className="toasts" role="status" aria-live="polite">
        {toasts.map((t) => (
          <div key={t.id} className={`${t.bad ? "bad" : ""} ${t.leaving ? "leaving" : ""}`}>
            {t.bad ? <TriangleAlert size={17} /> : <Check size={17} />}
            <span>{t.text}</span>
            <button type="button" className="icon" aria-label="关闭提示" onClick={() => dismiss(t.id)}>
              <X size={14} />
            </button>
          </div>
        ))}
      </div>
    </Ctx.Provider>
  );
}