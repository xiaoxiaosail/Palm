import { useEffect, useState, type ReactNode } from "react";
import { Copy, FolderOpen } from "lucide-react";
import { ago, api, day, pickFolder, pickLauncher, pickRunner, size, type Backup, type SaveCopy, type Settings } from "../api";
import { Button, Head, Link, Modal, Switch, Tabs, useStore } from "../ui";

const Line = ({ name, text, children }: { name: string; text?: ReactNode; children?: ReactNode }) => (
  <div className="set">
    <div>
      <b>{name}</b>
      {text && <small>{text}</small>}
    </div>
    <div className="row">{children}</div>
  </div>
);

/** The tabs, in order. Also read by quick search. */
export const SETTINGS: [id: string, name: string][] = [
  ["folders", "文件夹"],
  ["sources", "模组来源"],
  ["look", "外观与声音"],
  ["behaviour", "行为"],
  ["saves", "游戏存档"],
  ["backups", "备份"],
  ["about", "关于 Palm"],
];
export const COLOURS = [
  ["sunset", "日落"],
  ["ocean", "海洋"],
  ["orchid", "兰花"],
];
const KEYS = [
  ["Ctrl K", "搜索模组、页面或设置"],
  ["Ctrl F", "在当前页面内搜索"],
  ["Ctrl 1 到 5", "跳转到指定页面"],
  ["Ctrl I", "我的模组"],
  ["Alt ←", "从模组详情返回"],
];

type Ask = { title: string; text: string; go: string; run: () => Promise<unknown> };

export function SettingsPage() {
  const s = useStore();
  const set = s.boot.settings;
  const view = s.views.settings ?? "folders";
  const [backups, setBackups] = useState<Backup[]>([]);
  const [saves, setSaves] = useState<SaveCopy[]>([]);
  const [log, setLog] = useState<string | null>(null);
  const [ask, setAsk] = useState<Ask | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    void api.backups().then(setBackups);
    void api.saves().then(setSaves);
  }, [s.tick]);

  const save = async (p: Partial<Settings>) => {
    const ok = await s.attempt(async () => s.setBoot(await api.saveSettings({ ...set, ...p })));
    if (ok) await s.reload();
    return ok;
  };
  const folder = async (title: string, k: "modsDir" | "gameDir" | "downloadDir") => {
    const p = await pickFolder(title);
    if (p) await save({ [k]: p });
  };
  const toggle = (k: "reduceMotion" | "sounds" | "refreshOnStart" | "deleteAfterInstall" | "saveCopies" | "startupNotice", name: string, text?: string) => (
    <Line name={name} text={text}>
      <Switch on={set[k]} label={name} onChange={(v) => void save({ [k]: v })} />
    </Line>
  );

  return (
    <>
      <Head title="设置" />
      <Tabs label="设置" value={view} onChange={(v) => s.setView("settings", v)} items={SETTINGS} />
      {view === "folders" && (
        <section className="panel">
          <h2>文件夹</h2>
          <p className="soft">
            Palm 不包含也不下载 GTA VI。请自备游戏文件，然后设置好文件夹，Palm 才知道把模组装到哪里。
          </p>
          <Line
            name={s.boot.runner ? `运行器：${s.boot.runner.name}` : "运行器"}
            text={
              <>
                <span className="path">{set.runnerExe ?? "未设置"}</span>。Palm 会把模组安装到这里。选择另一个（例如 Shadder 的
                引擎）时，当前这个仍会保留在下面的列表中。
              </>
            }
          >
            {s.boot.runnerError && <span className="bad-text">{s.boot.runnerError}</span>}
            <Button onClick={() => void pickRunner().then((p) => (p ? save({ runnerExe: p }) : false))}>选择其他</Button>
          </Line>
          {s.boot.targets
            .filter((t) => !t.current)
            .map((t) => (
              <Line key={t.exe} name={`已另行设置：${t.name}`} text={<><span className="path">{t.exe}</span>。已在那里跟踪 {t.mods} 个模组。</>}>
                <Button kind="quiet" onClick={() => void s.attempt(async () => s.setBoot(await api.forgetTarget(t.exe)), `已从列表中移除 ${t.name}。它的模组会保留。`)}>
                  从列表移除
                </Button>
                <Button onClick={() => void s.useRunner(t.exe)}>使用 {t.name}</Button>
              </Line>
            ))}
          <Line
            name="游戏文件夹"
            text={
              <>
                <span className="path">{set.gameDir ?? "未设置"}</span>。只有当你允许模组替换游戏文件时才会用到。
              </>
            }
          >
            {s.boot.gameError && <span className="bad-text">{s.boot.gameError}</span>}
            <Button onClick={() => void folder("选择你的 GTA VI 文件夹", "gameDir")}>更改</Button>
          </Line>
          <Line
            name="启动器"
            text={
              s.boot.launcher ? (
                <>
                  <span className="path">{s.boot.launcher.path}</span>.{" "}
                  {s.boot.launcher.direct ? "「开始游戏」会用其已保存的设置启动游戏。" : "Palm 会打开它，你需要在其中点击开始游戏。"}
                </>
              ) : (
                "未设置。选择你用来启动游戏的程序，让 Palm 可以帮你打开它。"
              )
            }
          >
            {set.launcherExe && (
              <Button kind="quiet" onClick={() => void save({ launcherExe: null })}>
                帮我自动查找
              </Button>
            )}
            <Button onClick={() => void pickLauncher().then((p) => (p ? save({ launcherExe: p }) : false))}>更改</Button>
          </Line>
          <Line
            name="单独的模组文件夹"
            text={
              set.modsDir ? (
                <span className="path">{set.modsDir}</span>
              ) : (
                "仅当你也在 Vodka 中设置过时才需要。否则使用 Vodka 自己的模组文件夹。"
              )
            }
          >
            {set.modsDir && (
              <Button kind="quiet" onClick={() => void save({ modsDir: null })}>
                使用 Vodka 自己的
              </Button>
            )}
            <Button onClick={() => void folder("选择你的模组文件夹", "modsDir")}>更改</Button>
          </Line>
          <Line name="下载文件夹" text={<span className="path">{set.downloadDir}</span>}>
            <Button onClick={() => void folder("选择下载文件夹", "downloadDir")}>更改</Button>
          </Line>
          <Line name="重新搜索" text="在所有磁盘中查找 Vodka 和你的游戏。">
            <Button onClick={() => void save({ onboarded: false })}>打开设置向导</Button>
          </Line>
        </section>
      )}

      {view === "sources" && (
        <section className="panel">
          <h2>模组来源</h2>
          <p className="soft">
            Palm 只使用包含真实 GTA VI 模组的网站，最近一次人工检查是在 {day(s.boot.sources[0].checked)}。只有当 Palm 确认一个模组面向 GTA VI
            且有可安装的文件后，它才会出现在「发现」中。
          </p>
          {s.boot.sources.map((x) => {
            const state = s.catalogue?.sources.find((i) => i.id === x.id);
            return (
              <Line
                key={x.id}
                name={x.name}
                text={
                  <>
                    {x.access} <Link url={x.home}>访问网站</Link>
                    {state?.fetchedAt ? `。共 ${state.count} 个模组，读取于 ${ago(state.fetchedAt)}。` : ""}
                  </>
                }
              >
                <Switch
                  on={!set.sourcesOff.includes(x.id)}
                  label={`使用 ${x.name}`}
                  onChange={async (on) => {
                    const off = set.sourcesOff.filter((i) => i !== x.id);
                    if (await save({ sourcesOff: on ? off : [...off, x.id] })) await s.refreshCatalogue(false);
                  }}
                />
              </Line>
            );
          })}
          <Line name="已保存的列表和图片" text="Palm 会缓存这些内容，以尽量减少对各个网站的请求。">
            <Button onClick={() => void s.attempt(api.clearCache, "已清除")}>清除</Button>
          </Line>
        </section>
      )}

      {view === "look" && (
        <section className="panel">
          <h2>外观与声音</h2>
          <Line name="主题色">
            <div className="chips" role="group" aria-label="主题色">
              {COLOURS.map(([id, name]) => (
                <button
                  key={id}
                  type="button"
                  className="swatch"
                  data-accent={id}
                  aria-pressed={set.accent === id}
                  onClick={() => void save({ accent: id })}
                >
                  {name}
                </button>
              ))}
            </div>
          </Line>
          {toggle("sounds", "界面音效")}
          {toggle("reduceMotion", "减弱动效")}
        </section>
      )}

      {view === "behaviour" && (
        <section className="panel">
          <h2>行为</h2>
          <Line name="启动 Palm 时打开">
            <select value={set.startPage} onChange={(e) => void save({ startPage: e.target.value })} aria-label="起始页面">
              <option value="home">首页</option>
              <option value="discover">发现</option>
              <option value="installed">我的模组</option>
            </select>
          </Line>
          {toggle("refreshOnStart", "启动时检查已安装模组的更新")}
          {toggle("startupNotice", "启动时显示游戏文件提示", "Palm 不包含 GTA VI。请自备游戏文件。")}
          {toggle("deleteAfterInstall", "安装后删除下载的文件")}
        </section>
      )}

      {view === "saves" && (
        <section className="panel">
          <h2>游戏存档</h2>
          {toggle(
            "saveCopies",
            "模组变动前复制我的存档",
            "Palm 保留最近 20 份此类副本，以及你自己创建的每一份副本。",
          )}
          <Line name="立即复制我的存档">
            <Button
              disabled={s.boot.runner?.running}
              onClick={() =>
                void s.attempt(async () => {
                  s.toast((await api.saveNow()) ? "已复制存档" : "最新的备份已与当前存档一致");
                  await s.reload();
                })
              }
            >
              立即复制
            </Button>
          </Line>
          {saves.length > 0 && (
            <details>
              <summary>
                {saves.length} 份副本
              </summary>
              {saves.map((c) => (
                <Line
                  key={c.id}
                  name={new Date(c.at).toLocaleString("zh-CN", { dateStyle: "medium", timeStyle: "short" })}
                  text={`${c.why}，${size(c.size)}`}
                >
                  <Button
                    disabled={s.boot.runner?.running}
                    onClick={() =>
                      setAsk({
                        title: "回到这份存档？",
                        text: "之后的进度将被替换。Palm 会先复制你当前的存档，以便你可以再回来。",
                        go: "恢复存档",
                        run: async () => {
                          await api.restoreSave(c.id);
                          s.toast("已恢复存档");
                          await s.reload();
                        },
                      })
                    }
                  >
                    恢复
                  </Button>
                  <Button
                    kind="quiet"
                    onClick={() =>
                      setAsk({
                        title: "删除这份副本？",
                        text: "只会删除 Palm 的副本，游戏自己的存档不受影响。此操作无法撤销。",
                        go: "删除副本",
                        run: async () => {
                          await api.forgetSave(c.id);
                          await s.reload();
                        },
                      })
                    }
                  >
                    删除
                  </Button>
                </Line>
              ))}
            </details>
          )}
        </section>
      )}

      {view === "backups" && (
        <section className="panel">
          <h2>备份</h2>
          <p className="soft">Palm 在替换或删除每个文件前都会先复制一份。</p>
          <Line name="备份保留时长" text="已安装模组替换掉的原始文件会始终保留。">
            <select
              value={set.backupDays}
              onChange={(e) => void save({ backupDays: Number(e.target.value) })}
              aria-label="备份保留时长"
            >
              <option value={0}>直到我手动删除</option>
              <option value={30}>30 天</option>
              <option value={90}>90 天</option>
            </select>
            <Button
              disabled={!backups.length}
              onClick={() =>
                setAsk({
                  title: "删除所有旧备份？",
                  text: "之后你将无法撤销过去的更新和卸载操作。已安装模组仍然需要的原始文件会保留。此操作无法撤销。",
                  go: "删除备份",
                  run: async () => {
                    const n = await api.purge(0);
                    s.toast(`已删除 ${n} 份备份`);
                    await s.reload();
                  },
                })
              }
            >
              全部删除
            </Button>
          </Line>
          {backups.map((b) => (
            <Line key={b.id} name={b.label} text={`${day(b.at)}，${b.files.length} 个文件`}>
              {b.record ? (
                <Button
                  disabled={s.boot.runner?.running}
                  onClick={() =>
                    setAsk({
                      title: `撤销「${b.label}」？`,
                      text: "Palm 会把这些文件恢复到原来的样子。当前内容会先被备份。",
                      go: "撤销",
                      run: async () => {
                        await api.restore(b.id);
                        s.toast("已恢复");
                        await s.reload();
                      },
                    })
                  }
                >
                  撤销
                </Button>
              ) : (
                <small>原始文件。卸载该模组即可将其恢复。</small>
              )}
            </Line>
          ))}
        </section>
      )}

      {view === "about" && (
        <section className="panel">
          <h2>Palm {s.boot.version}</h2>
          <Line name="自动更新 Palm" text="在 Palm 启动时检查。新版本来自 Palm 自己的 GitHub Releases。">
            <Button
              onClick={() =>
                void s.attempt(async () => {
                  const v = await api.appUpdate();
                  s.setPalmUpdate(v);
                  s.toast(v ? `Palm ${v} 已可安装` : "你已经在使用最新版本");
                })
              }
            >
              立即检查
            </Button>
            <Switch on={set.autoUpdate} label="自动更新 Palm" onChange={(v) => void save({ autoUpdate: v })} />
          </Line>
          <Line name="日志与诊断" text="用于反馈问题。诊断文本中不会包含你的用户文件夹名。">
            <Button onClick={() => void api.log().then(setLog)}>查看日志</Button>
            <Button
              icon={<Copy size={15} />}
              onClick={() => void s.attempt(async () => navigator.clipboard.writeText(await api.diagnostics()), "已复制")}
            >
              复制诊断信息
            </Button>
            <Button icon={<FolderOpen size={15} />} onClick={() => void s.attempt(() => api.reveal(s.boot.dataDir))}>
              数据文件夹
            </Button>
          </Line>
          <h2>键盘快捷键</h2>
          <dl className="facts">
            {KEYS.map(([k, what]) => (
              <div key={k}>
                <dt>
                  <kbd>{k}</kbd>
                </dt>
                <dd>{what}</dd>
              </div>
            ))}
          </dl>
          <p className="soft">你也可以把模组文件拖到 Palm 窗口的任意位置来安装。</p>
        </section>
      )}

      {log !== null && (
        <Modal wide title="日志" onClose={() => setLog(null)}>
          <pre className="log">{log || "（空）"}</pre>
        </Modal>
      )}
      {ask && (
        <Modal
          title={ask.title}
          locked={busy}
          onClose={() => setAsk(null)}
          foot={
            <>
              <Button disabled={busy} onClick={() => setAsk(null)}>
                取消
              </Button>
              <Button
                kind="main"
                busy={busy}
                onClick={async () => {
                  setBusy(true);
                  const ok = await s.attempt(ask.run);
                  setBusy(false);
                  if (ok) setAsk(null);
                }}
              >
                {ask.go}
              </Button>
            </>
          }
        >
          <p>{ask.text}</p>
        </Modal>
      )}
    </>
  );
}
