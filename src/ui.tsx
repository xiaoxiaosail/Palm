import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { Ban, Check, CircleHelp, Download, Heart, Loader2, Palmtree, TriangleAlert, X } from "lucide-react";
import { api, CATEGORIES, thumb, type Boot, type Catalogue, type Finding, type Installed, type Item, type Listed, type ModInfo, type Report, type Updates, type Word } from "./api";
import type { Job, Target } from "./install";

export type Page = "home" | "discover" | "installed" | "downloads" | "runners" | "settings";

export type Store = {
  boot: Boot;
  setBoot: (b: Boot) => void;
  catalogue: Catalogue | null;
  loading: boolean;
  refreshCatalogue: (fresh: boolean) => Promise<void>;
  installed: Installed[];
  updates: Updates | null;
  checkUpdates: () => Promise<void>;
  /** 重新读取磁盘：已安装的模组、运行器状态、文件。 */
  reload: () => Promise<void>;
  /** 每次重新加载时加一，供自行加载数据的页面使用。 */
  tick: number;
  /** 可以立即安装的较新 Palm 版本。 */
  setPalmUpdate: (v: string | null) => void;
  items: Item[];
  page: Page;
  /** 打开某个页面；指定标签页时直接定位到它。 */
  go: (p: Page, view?: string) => void;
  /** 每个页面上次使用的标签页。 */
  views: Partial<Record<Page, string>>;
  setView: (p: Page, view: string) => void;
  /** 启动游戏、打开启动器，或在未设置时让用户选择。 */
  playGame: () => void;
  /** 显示并安装之前设置过的另一个运行器（例如 Shadder）的模组。 */
  useRunner: (exe: string) => Promise<void>;
  starting: boolean;
  openMod: (uid: string) => void;
  jobs: Record<string, Job>;
  install: (t: Target) => void;
  toast: (text: string, bad?: boolean) => void;
  /** 执行某个操作并显示任何失败。返回是否成功。 */
  attempt: (f: () => Promise<unknown>, done?: string) => Promise<boolean>;
};

export const Ctx = createContext<Store>(null!);
export const useStore = () => useContext(Ctx);

export function Button({
  kind = "plain",
  icon,
  busy,
  children,
  ...rest
}: { kind?: "main" | "plain" | "quiet" | "danger"; icon?: ReactNode; busy?: boolean } & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button {...rest} type="button" className={`btn ${kind} ${rest.className ?? ""}`} disabled={rest.disabled || busy}>
      {busy ? <Loader2 size={16} className="spin" /> : icon}
      {children}
    </button>
  );
}

export function Switch({ on, label, onChange, disabled }: { on: boolean; label: string; onChange: (v: boolean) => void; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      title={label}
      className="switch"
      disabled={disabled}
      onClick={() => onChange(!on)}
    >
      <i />
    </button>
  );
}

/** 所有页面共用的标签栏。数量为零时不显示。 */
export function Tabs({ label, value, onChange, items }: { label: string; value: string; onChange: (id: string) => void; items: [id: string, name: string, count?: number][] }) {
  return (
    <div className="tabs" role="group" aria-label={label}>
      {items.map(([id, name, count]) => (
        <button key={id} type="button" aria-pressed={id === value} onClick={() => onChange(id)}>
          {name}
          {!!count && <i>{count}</i>}
        </button>
      ))}
    </div>
  );
}

export const playLabel = (b: Boot) =>
  b.runner?.running ? "游戏运行中" : !b.launcher ? "选择启动器" : b.launcher.direct ? "开始游戏" : `打开 ${b.launcher.name}`;

const PHASE: Record<Job["phase"], string> = {
  start: "准备中",
  download: "下载中",
  verify: "校验中",
  ask: "等待你确认",
  install: "安装中",
  done: "已安装",
};

/** 安装按钮；进行中显示自己的进度条，完成后显示对勾。 */
export function Get({ mod, big }: { mod: Pick<ModInfo, "uid" | "name">; big?: boolean }) {
  const s = useStore();
  const job = s.jobs[mod.uid];
  const here = s.installed.find((i) => i.record.info.uid === mod.uid);
  const update = here && s.updates?.updates[here.record.id];
  const cls = `get ${big ? "big" : ""}`;
  if (job)
    return (
      <span className={`${cls} ${job.phase === "done" ? "done" : "busy"} ${job.phase}`} role="status">
        <i style={{ scale: `${job.phase === "start" ? 0 : job.pct} 1` }} />
        <span>
          {job.phase === "done" && <Check size={16} strokeWidth={3} />}
          {PHASE[job.phase]}
          {job.phase === "download" && job.pct > 0 ? ` ${Math.round(job.pct * 100)}%` : ""}
        </span>
      </span>
    );
  if (here && !update)
    return (
      <span className={`${cls} have`}>
        <Check size={15} /> 已安装
      </span>
    );
  return (
    <button
      type="button"
      className={cls}
      aria-label={`${update ? "更新" : "安装"} ${mod.name}`}
      onClick={() => {
        if (s.boot.runner) return s.install({ key: mod.uid, name: mod.name });
        s.toast("请先设置你的 Vodka 文件夹，这样 Palm 才知道把模组装到哪里。", true);
        s.go("settings", "folders");
      }}
    >
      <Download size={big ? 18 : 15} />
      {update ? "更新" : "安装"}
    </button>
  );
}

/** 作者自己的图片。没有图片时显示一块普通面板，绝不假装有图。 */
export function Art({ mod, big }: { mod: Pick<ModInfo, "image" | "name">; big?: boolean }) {
  const [state, setState] = useState<"" | "fill" | "fit" | "bad">("");
  useEffect(() => setState(""), [mod.image]);
  const none = !mod.image || state === "bad";
  return (
    <div className={`art ${big ? "big" : ""} ${none ? "none" : state}`}>
      {none ? (
        <span>
          <Palmtree size={big ? 46 : 30} strokeWidth={1.3} aria-hidden />
          <small>作者未提供预览图</small>
        </span>
      ) : (
        <img
          src={thumb(mod.image!)}
          alt=""
          loading="lazy"
          decoding="async"
          onError={() => setState("bad")}
          onLoad={(e) => {
            const { naturalWidth: w, naturalHeight: h } = e.currentTarget;
            // 标志和长横幅整张显示，不做裁剪。
            setState(w < 480 || w / h < 1.2 || w / h > 2.6 ? "fit" : "fill");
          }}
        />
      )}
    </div>
  );
}

export const Category = ({ id }: { id: string }) => <span className={`cat c-${id}`}>{CATEGORIES[id] ?? "其他"}</span>;

const WORD_LABEL: Record<Word["kind"], string> = {
  works: "Vodka 可用",
  mixed: "Vodka 表现不一",
  broken: "Vodka 不可用",
  early: "Vodka 测试较少",
  author: "作者自测",
  none: "未在 Vodka 测试",
};

export function VodkaTag({ word }: { word: Word }) {
  return (
    <span className={`tag v-${word.kind}`} title={word.text}>
      {WORD_LABEL[word.kind]}
      {word.total > 0 && word.kind !== "author" ? ` ${word.yes}/${word.total}` : ""}
    </span>
  );
}

const LEVEL = {
  block: { icon: Ban, name: "冲突" },
  warn: { icon: TriangleAlert, name: "可能有问题" },
  unknown: { icon: CircleHelp, name: "未知" },
  pass: { icon: Check, name: "已检查" },
} as const;

const BASIS = {
  checked: "已在本机检查",
  testers: "测试者反馈",
  author: "作者声明",
  none: "无信息",
} as const;

/** 没发现问题不等于能正常工作，所以只有测试者的反馈才会让它变绿。 */
const proven = (r: Report) => r.findings.some((f) => f.level === "pass" && f.basis === "testers");

export const verdictText = (r: Report) =>
  r.verdict === "red"
    ? "发现冲突"
    : r.verdict === "yellow"
      ? "存在潜在问题"
      : proven(r)
        ? "测试者可用，无已知冲突"
        : "未发现冲突，但尚未在 Vodka 验证";

export const verdictLook = (r: Report) => (r.verdict === "red" ? "bad" : r.verdict === "yellow" ? "warn" : proven(r) ? "ok" : "unsure");

/** 上次已知可用的游戏版本与当前不同的已安装模组。 */
export const gameMoved = (i: Installed) => i.health.findings.some((f) => f.fix === "seen");
export function Findings({ list }: { list: Finding[] }) {
  return (
    <ul className="findings">
      {list.map((f, i) => {
        const L = LEVEL[f.level];
        return (
          <li key={i} className={f.level}>
            <L.icon size={17} aria-label={L.name} />
            <div>
              <b>{f.title}</b>
              <p>{f.detail}</p>
              {f.mods.length > 0 && <p>涉及模组：{f.mods.join("、")}</p>}
              {f.files.length > 0 && (
                <details open={f.files.length <= 3}>
                  <summary>
                    {f.files.length} 个文件
                  </summary>
                  <ul className="paths">
                    {f.files.map((p) => (
                      <li key={p}>{p}</li>
                    ))}
                  </ul>
                </details>
              )}
              {f.risk && (
                <p>
                  <em>可能后果：</em> {f.risk}
                </p>
              )}
              {f.advice && (
                <p>
                  <em>建议操作：</em> {f.advice}
                </p>
              )}
              <small>{BASIS[f.basis]}</small>
            </div>
          </li>
        );
      })}
    </ul>
  );
}

/** 浏览器原生的模态对话框：焦点保持在对话框内，按 Esc 关闭。 */
export function Modal({ title, onClose, locked, wide, glass, children, foot }: { title: string; onClose: () => void; locked?: boolean; wide?: boolean; glass?: boolean; children: ReactNode; foot?: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current!;
    if (!d.open) d.showModal();
    // 优先聚焦需要输入的字段或对话框本身，否则关闭按钮会最先高亮。
    (d.querySelector<HTMLElement>("[data-focus]") ?? d).focus();
    return () => d.close();
  }, []);
  // 先淡出，除非关闭了动效。
  const shut = () => {
    const d = ref.current!;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches || document.documentElement.dataset.still === "true") return onClose();
    d.classList.add("closing");
    setTimeout(onClose, 140);
  };
  return (
    <dialog
      ref={ref}
      tabIndex={-1}
      className={[wide && "wide", glass && "glass"].filter(Boolean).join(" ")}
      aria-label={title}
      onCancel={(e) => {
        e.preventDefault();
        if (!locked) shut();
      }}
    >
      <header>
        <h2>{title}</h2>
        <button type="button" className="icon" aria-label="关闭" onClick={shut} disabled={locked}>
          <X size={18} />
        </button>
      </header>
      <div className="body">{children}</div>
      {foot && <footer>{foot}</footer>}
    </dialog>
  );
}

export function Head({ title, text, children }: { title: string; text?: string; children?: ReactNode }) {
  return (
    <header className="head">
      <div>
        <h1>{title}</h1>
        {text && <p>{text}</p>}
      </div>
      <div className="acts">{children}</div>
    </header>
  );
}

export function Empty({ title, text, children }: { title: string; text: string; children?: ReactNode }) {
  return (
    <div className="empty">
      <Palmtree size={38} strokeWidth={1.3} aria-hidden />
      <b>{title}</b>
      <p>{text}</p>
      {children}
    </div>
  );
}

/** 收藏一个模组，稍后再看。 */
export function Fav({ mod }: { mod: Pick<ModInfo, "uid" | "name"> }) {
  const s = useStore();
  const { settings } = s.boot;
  const on = settings.favourites.includes(mod.uid);
  const label = on ? `取消收藏 ${mod.name}` : `收藏 ${mod.name}，稍后再看`;
  return (
    <button
      type="button"
      className="icon fav"
      aria-pressed={on}
      aria-label={label}
      title={label}
      onClick={() =>
        void s.attempt(async () =>
          s.setBoot(
            await api.saveSettings({
              ...settings,
              favourites: on ? settings.favourites.filter((u) => u !== mod.uid) : [...settings.favourites, mod.uid],
            }),
          ),
        )
      }
    >
      <Heart size={17} fill={on ? "currentColor" : "none"} />
    </button>
  );
}

/** 最近一周内上架的视为新模组。 */
export const isNew = (m: Listed) => !!m.listed && Date.now() - Date.parse(m.listed) < 7 * 86400_000;

export function ModCard({ mod }: { mod: Listed }) {
  const s = useStore();
  return (
    <article className="card">
      <Art mod={mod} />
      {isNew(mod) && <span className="new">新</span>}
      <Fav mod={mod} />
      <div className="info">
        <Category id={mod.category} />
        <h3>
          <button type="button" title={mod.name} onClick={() => s.openMod(mod.uid)}>
            {mod.name}
          </button>
        </h3>
        <div className="by">
          <small>{mod.author}</small>
          <Get mod={mod} />
        </div>
      </div>
    </article>
  );
}

export const Ghosts = ({ n }: { n: number }) => (
  <div className="grid" aria-hidden>
    {Array.from({ length: n }, (_, i) => (
      <div key={i} className="card ghost" />
    ))}
  </div>
);

export const Link = ({ url, children }: { url: string; children: ReactNode }) => {
  const s = useStore();
  return (
    <a
      href={url}
      title={url}
      onClick={(e) => {
        e.preventDefault();
        void s.attempt(() => api.openUrl(url));
      }}
    >
      {children}
    </a>
  );
};