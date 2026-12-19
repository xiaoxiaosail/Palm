import { useEffect, useState } from "react";
import { ArrowRight, Compass, Download, FolderOpen, Layers, Play, RefreshCw } from "lucide-react";
import { ago, api, type Crash, type Settings } from "../api";
import { Button, gameMoved, playLabel, Switch, useStore } from "../ui";
import logo from "../logo.svg";
import { Sets } from "./Installed";
import { COLOURS } from "./Settings";
/** 读取 Vodka 自己的崩溃报告来找出模组名。被提到只是线索，不是确证。 */
function CrashNote() {
  const s = useStore();
  const [c, setC] = useState<Crash | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => void api.lastCrash().then(setC, () => setC(null)), [s.tick]);
  if (!c) return null;
  const pick = c.named[0] ?? c.newest;
  const dismiss = () => s.attempt(async () => s.setBoot(await api.saveSettings({ ...s.boot.settings, seenCrash: c.at })));
  return (
    <div className="note bad">
      <p>
        <b>游戏崩溃了（{ago(c.at)}）。</b>{" "}
        {c.named.length
          ? `崩溃报告中提到了 ${c.named.map((n) => n.name).join("、")}。这只是线索，不是确证。`
          : c.newest
            ? `崩溃报告中没有提到你的任何模组。崩溃前你最后改动的模组是 ${c.newest.name}。`
            : "崩溃报告中没有提到你的任何模组。"}
        {pick && !pick.on ? ` ${pick.name} 现在已关闭。` : ""}
      </p>
      <div className="row">
        {pick?.id && pick.on && (
          <Button
            busy={busy}
            disabled={s.boot.runner?.running}
            onClick={async () => {
              setBusy(true);
              await s.attempt(() => api.setEnabled(pick.id!, false), `已关闭 ${pick.name}`);
              await s.reload();
              setBusy(false);
            }}
          >
            关闭它
          </Button>
        )}
        <Button kind="quiet" onClick={() => void dismiss().then(() => setC(null))}>
          忽略
        </Button>
      </div>
    </div>
  );
}

export function Home() {
  const s = useStore();
  const { runner, notice, settings, targets } = s.boot;
  const [switching, setSwitching] = useState("");
  const on = s.installed.filter((i) => i.state === "on" || i.state === "fixed").length;
  const updates = s.installed.filter((i) => s.updates?.updates[i.record.id] && !s.jobs[i.record.info.uid]);
  const trouble = s.installed.filter((i) => i.state !== "off" && i.health.verdict === "red");
  const careful = s.installed.filter((i) => i.state !== "off" && i.health.verdict !== "green").length;
  const moved = s.installed.filter(gameMoved);
  const working = s.items.filter((i) => i.state === "active" || i.state === "queued").length;
  const save = (p: Partial<Settings>) => void s.attempt(async () => s.setBoot(await api.saveSettings({ ...settings, ...p })));
  const swap = async (exe: string, name: string) => {
    setSwitching(exe);
    await s.useRunner(exe);
    s.toast(`Palm 现在管理 ${name}`);
    setSwitching("");
  };
  const busy = !!switching || !!runner?.running;

  return (
    <div className="home">
      <section className="hero glass">
        <div className="scene" aria-hidden>
          <div className="sky" />
          <div className="sun" />
          <svg className="palm" viewBox="20 22 116 106" fill="currentColor">
            <path d="M66 126Q80 96 75 60H82Q90 98 80 126Z" />
            <path d="M78 60Q54 36 24 56Q54 50 78 66Z" />
            <path d="M78 60Q102 36 132 56Q102 50 78 66Z" />
            <path d="M78 60Q50 56 38 90Q58 68 80 67Z" />
            <path d="M78 60Q106 56 118 90Q98 68 76 67Z" />
            <path d="M78 62Q68 28 40 26Q62 40 76 66Z" />
            <path d="M78 62Q88 28 116 26Q94 40 80 66Z" />
          </svg>
          <div className="sea" />
        </div>
        <div className="hero-text">
          <span className="eyebrow">
            <img src={logo} alt="" width={20} height={20} />
            {runner ? `正在管理 ${runner.name}` : "Palm 模组管理器"}
          </span>
          <h1>欢迎{s.boot.userName ? `，${s.boot.userName}` : ""}</h1>
          <p>
            {!runner
              ? "设置 Vodka 或 Shadder 后即可开始安装模组。"
              : runner.running
                ? `${runner.name} 正在运行。关闭游戏后才能更改模组。`
                : s.installed.length
                  ? `已启用 ${on} 个模组，下次游戏即可生效。`
                  : "去「发现」里挑一个模组，然后点击「安装」。"}
          </p>
          <div className="row">
            {runner && !runner.custom && (
              <Button kind="main" icon={<Play size={16} fill="currentColor" />} busy={s.starting} disabled={runner.running} onClick={s.playGame}>
                {playLabel(s.boot)}
              </Button>
            )}
            <Button kind={runner ? "plain" : "main"} onClick={() => s.go(runner ? "discover" : "runners")}>
              {runner ? "发现模组" : "设置运行器"}
            </Button>
          </div>
        </div>
      </section>

      {notice && (
        <div className="note">
          <p>{notice}</p>
          <Button kind="quiet" onClick={() => void api.dismissNotice().then(s.reload)}>
            忽略
          </Button>
        </div>
      )}
      <CrashNote />
      {moved.length > 0 && (
        <div className="note">
          <p>
            <b>你的游戏现在是 {s.boot.gameBuild} 版本。</b>有 {moved.length} 个模组上次是在其他版本下使用的，可能会崩溃。建议先检查更新。
          </p>
          <div className="row">
            <Button onClick={() => void s.checkUpdates()}>检查更新</Button>
            <Button onClick={() => s.go("installed", "attention")}>查看</Button>
            <Button kind="quiet" onClick={() => void s.attempt(() => api.stillWorks(moved.map((i) => i.record.id)), "已记录").then(s.reload)}>
              全部仍可用
            </Button>
          </div>
        </div>
      )}
      {trouble.length > 0 && (
        <div className="note bad">
          <p>{trouble.map((i) => i.record.info.name).join("、")} 目前无法正常运行。</p>
          <Button onClick={() => s.go("installed", "attention")}>查看原因</Button>
        </div>
      )}

      <div className="controls">
        <section className="panel ctl-runner" aria-labelledby="ctl-runner">
          <div className="bar">
            <h2 id="ctl-runner">运行器</h2>
            <Button kind="quiet" onClick={() => s.go("runners")}>
              管理 <ArrowRight size={15} />
            </Button>
          </div>
          {targets.length ? (
            <div className="seg" role="group" aria-label="Palm 管理的运行器">
              {targets.map((t) => (
                <button
                  key={t.exe}
                  type="button"
                  aria-pressed={t.current}
                  disabled={busy || t.current || !!t.error}
                  title={t.error ?? t.exe}
                  onClick={() => void swap(t.exe, t.name)}
                >
                  <span className={`dot ${t.error ? "bad" : t.running ? "warn" : t.current ? "ok" : ""}`} />
                  <span>
                    <b>{t.name}</b>
                    <small className="num">{switching === t.exe ? "切换中…" : `${t.mods} 个模组`}</small>
                  </span>
                </button>
              ))}
            </div>
          ) : (
            <Button kind="main" onClick={() => s.go("runners")}>
              设置运行器
            </Button>
          )}
        </section>

        <section className="panel ctl-mods" aria-labelledby="ctl-mods">
          <div className="bar">
            <h2 id="ctl-mods">
              模组 <small className="num">{s.installed.length ? `${s.installed.length} 个中已启用 ${on} 个` : "尚无"}</small>
            </h2>
            <Button kind="quiet" onClick={() => s.go("installed", careful ? "attention" : "all")}>
              {careful ? `${careful} 个待检查` : "我的模组"} <ArrowRight size={15} />
            </Button>
          </div>
          {runner ? <Sets brief /> : <p className="soft">请先设置运行器。</p>}
        </section>

        <section className="panel ctl-updates" aria-labelledby="ctl-updates">
          <div className="bar">
            <h2 id="ctl-updates">更新</h2>
          </div>
          <p className={updates.length ? "lit" : "soft"}>
            {updates.length ? `有 ${updates.length} 个更新可用` : s.updates ? "你的模组都是最新的" : "尚未检查"}
          </p>
          <div className="row">
            {updates.length > 0 && (
              <Button
                kind="main"
                icon={<Download size={15} />}
                disabled={runner?.running}
                onClick={() => updates.forEach((m) => s.install({ key: m.record.info.uid, name: m.record.info.name }))}
              >
                {updates.length > 1 ? `全部更新（${updates.length}）` : "更新"}
              </Button>
            )}
            <Button icon={<RefreshCw size={15} />} disabled={!s.installed.length} onClick={() => void s.checkUpdates()}>
              立即检查
            </Button>
          </div>
        </section>

        <section className="panel ctl-settings" aria-labelledby="ctl-settings">
          <div className="bar">
            <h2 id="ctl-settings">快捷设置</h2>
            <Button kind="quiet" onClick={() => s.go("settings")}>
              全部设置 <ArrowRight size={15} />
            </Button>
          </div>
          <div className="toggles">
            {(
              [
                ["sounds", "界面音效"],
                ["reduceMotion", "减弱动效"],
                ["refreshOnStart", "启动时检查更新"],
              ] as const
            ).map(([k, name]) => (
              <label key={k} className="toggle">
                <span>{name}</span>
                <Switch on={settings[k]} label={name} onChange={(v) => save({ [k]: v })} />
              </label>
            ))}
            <div className="toggle">
              <span>主题色</span>
              <div className="chips" role="group" aria-label="主题色">
                {COLOURS.map(([id, name]) => (
                  <button key={id} type="button" className="swatch" data-accent={id} aria-pressed={settings.accent === id} onClick={() => save({ accent: id })}>
                    {name}
                  </button>
                ))}
              </div>
            </div>
          </div>
        </section>

        <section className="panel ctl-go" aria-labelledby="ctl-go">
          <div className="bar">
            <h2 id="ctl-go">前往</h2>
          </div>
          <div className="go">
            <button type="button" onClick={() => s.go("discover")}>
              <Compass size={18} aria-hidden /> 发现
            </button>
            <button type="button" onClick={() => s.go("installed")}>
              <Layers size={18} aria-hidden /> 我的模组
              {updates.length > 0 && <i aria-label={`${updates.length} 个更新可用`}>{updates.length}</i>}
            </button>
            <button type="button" onClick={() => s.go("downloads")}>
              <Download size={18} aria-hidden /> 下载
              {working > 0 && <i aria-label={`${working} 个进行中`}>{working}</i>}
            </button>
            <button type="button" disabled={!runner} onClick={() => runner && void s.attempt(() => api.reveal(runner.nativeDir))}>
              <FolderOpen size={18} aria-hidden /> 模组文件夹
            </button>
          </div>
        </section>
      </div>
    </div>
  );
}