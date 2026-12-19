import { useEffect, useRef, useState } from "react";
import { Ban, Download, ExternalLink, Loader2, TriangleAlert } from "lucide-react";
import { api, pickMod, size, type NewFile, type Place, type Review } from "../api";
import type { Ask } from "../install";
import { Button, Findings, Modal, useStore } from "../ui";

const OVERLAP = ["另一个模组使用了相同的文件", "会替换已存在的文件", "会替换 Vodka 的部分文件"];
const CHOOSE = "请选择版本";
const GAME = "会替换游戏文件";

export function AskDialog({ ask }: { ask: Ask }) {
  return ask.review ? <Problem ask={ask} first={ask.review} /> : <ByHand ask={ask} />;
}

/** The author shares the mod in a way Palm must not automate, so the user takes over. */
function ByHand({ ask }: { ask: Ask }) {
  const s = useStore();
  const mod = s.catalogue?.mods.find((m) => m.uid === ask.uid);
  const close = () => ask.answer(null);
  const [opened, setOpened] = useState(false);
  const [maybe, setMaybe] = useState<NewFile[]>([]);
  const answer = useRef(ask.answer);
  // Once its page is open, look for the download until it arrives.
  useEffect(() => {
    if (!opened || !ask.uid) return;
    const since = Date.now() - 1000;
    let before = new Map<string, number>();
    let stop = false;
    const look = async () => {
      const files = await api.browserFiles(ask.uid!, since).catch(() => []);
      if (stop) return;
      // The same size twice means the browser is done writing.
      const ready = files.filter((f) => before.get(f.path) === f.size);
      before = new Map(files.map((f) => [f.path, f.size]));
      const sure = ready.filter((f) => f.sure);
      if (sure.length === 1) return answer.current({ path: sure[0].path });
      setMaybe(ready);
      timer = setTimeout(look, 1200);
    };
    let timer = setTimeout(look, 600);
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [opened, ask.uid]);
  return (
    <Modal
      title="这个模组需要你手动处理"
      onClose={close}
      foot={
        <>
          <Button onClick={close}>取消</Button>
          {mod?.page && (
            <Button kind={opened ? undefined : "main"} icon={<ExternalLink size={15} />} onClick={() => void s.attempt(() => api.openUrl(mod.page)).then(() => setOpened(true))}>
              打开模组页面
            </Button>
          )}
          <Button onClick={() => void pickMod().then((path) => path && ask.answer({ path }))}>
            选择文件
          </Button>
        </>
      }
    >
      <p>
        Palm 无法替你下载 {ask.name}。{ask.manual}
      </p>
      {maybe.length > 0 ? (
        <>
          <p>检测到了新的下载文件，但 Palm 不确定它是不是 {ask.name}。是这个吗？</p>
          {maybe.map((f) => (
            <div key={f.path} className="row">
              <b className="path">{f.name}</b>
              <small>{size(f.size)}</small>
              <Button onClick={() => ask.answer({ path: f.path })}>安装这个文件</Button>
            </div>
          ))}
        </>
      ) : opened ? (
        <p className="waiting" role="status">
          <Loader2 size={17} className="spin" /> 请在页面上点击下载。文件一旦进入你的「下载」文件夹，Palm 就会立即安装。
        </p>
      ) : (
        <p>打开模组页面并在那里点击下载。Palm 会在你的「下载」文件夹中找到该文件，检查并安装它。</p>
      )}
    </Modal>
  );
}

function Problem({ ask, first }: { ask: Ask; first: Review }) {
  const s = useStore();
  const [r, setR] = useState(first);
  const [more, setMore] = useState(false);
  const [place, setPlace] = useState<Place>("auto");
  const { verdict, findings } = r.report;
  const serious = findings.filter((f) => f.level === "block" || f.level === "warn");
  const overlap = serious.filter((f) => OVERLAP.includes(f.title));
  const files = overlap.reduce((n, f) => n + f.files.length, 0);
  const owners = [...new Set(overlap.flatMap((f) => f.mods))];
  const pick = findings.some((f) => f.title === CHOOSE);
  const vise = serious.some((f) => f.fix === "vise");
  const only = serious[0];
  // Other mods and programs it needs, each with a way to get it.
  const depIds = [...new Set(serious.filter((f) => f.fix === "mods").flatMap((f) => f.mods))];
  const programs = [...new Set(findings.filter((f) => f.fix === "program").flatMap((f) => f.files))];
  const norm = (x: string) => x.toLowerCase().replace(/[^a-z0-9]/g, "");
  const listed = (id: string) => s.catalogue?.mods.find((m) => m.uid === `gta6mods:${id}` || m.uid.endsWith(`/${id}`) || norm(m.name) === norm(id));
  const pageOf = (id: string) => (r.info.source === "gta6mods" ? `https://gta6-mods.io/mods/${encodeURIComponent(id)}` : r.info.page);
  const open = (url: string) => void s.attempt(() => api.openUrl(url));
  const others = serious.filter((f) => f.fix !== "mods" && f.fix !== "program");
  // Blocked only until the user says whether the game's own files may be replaced.
  const game = !pick && !vise && findings.some((f) => f.title === GAME && f.level === "block");
  const needs = !pick && !vise && !game && (depIds.length > 0 || programs.length > 0);
  const stop = () => ask.answer(null);
  const go = () => ask.answer({ token: r.token });
  const choose = (variant: string | null, p: Place) => {
    setPlace(p);
    void s.attempt(async () => setR(await api.choose(r.token, variant, p, r.plan.replaceGame)));
  };
  const answerGame = (yes: boolean) =>
    void s.attempt(async () => {
      const next = await api.choose(r.token, r.plan.variant, place, yes);
      const left = next.report.findings.filter((f) => (f.level === "block" || f.level === "warn") && f.title !== GAME);
      if (left.length) setR(next);
      else ask.answer({ token: next.token });
    });
  const Icon = verdict === "red" ? Ban : TriangleAlert;
  // Only a bare library leaves the loader open; folders in an archive already decide it.
  const bare =
    !r.plan.framework && r.plan.files.some((f) => /\.(asi|dll)$/i.test(f.src)) && !r.plan.files.some((f) => /(^|\/)(mods|plugins|scripts)\//i.test(f.src));

  const title = game ? "这个模组会替换游戏文件" : overlap.length ? "检测到潜在冲突" : pick ? "你想安装哪个版本？" : vise ? "这个模组需要 VISE" : needs ? (depIds.length ? "这个模组需要其他模组" : "这个模组需要某个程序") : "请先确认以下事项";
  return (
    <Modal
      title={title}
      wide={more}
      onClose={stop}
      foot={
        <>
          <Button onClick={stop}>{game ? "取消" : "取消安装"}</Button>
          {vise ? (
            <Button kind="main" onClick={() => ask.answer("vise")}>
              同时安装 VISE
            </Button>
          ) : needs ? (
            <Button kind={depIds.length ? "danger" : "main"} onClick={go}>
              {depIds.length ? "不安装它们继续" : "安装"}
            </Button>
          ) : game ? (
            <>
              {r.plan.files.length > 0 && <Button onClick={() => answerGame(false)}>不替换它们继续</Button>}
              <Button kind="main" onClick={() => answerGame(true)}>
                备份并替换
              </Button>
            </>
          ) : verdict === "green" ? (
            <Button kind="main" onClick={go}>
              安装
            </Button>
          ) : !more && !pick ? (
            <Button kind="main" onClick={() => setMore(true)}>
              查看冲突详情
            </Button>
          ) : verdict === "yellow" ? (
            <Button kind="danger" onClick={go}>
              仍然安装
            </Button>
          ) : null}
        </>
      }
    >
      {pick || r.plan.variants.length > 0 ? (
        <label className="field">
          {ask.name} 有多个版本。请选择适合你环境的一个。
          <select value={r.plan.variant ?? "?"} onChange={(e) => choose(e.target.value, place)}>
            <option value="?" disabled>
              请选择
            </option>
            {r.plan.variants.map((v) => (
              <option key={v} value={v}>
                {v || "顶层文件夹"}
              </option>
            ))}
          </select>
        </label>
      ) : vise ? (
        <p>{ask.name} 由 VISE 加载，但你还没有安装 VISE。Palm 可以两个一起安装，先装 VISE。</p>
      ) : needs ? (
        <div className="deps">
          {depIds.length > 0 && (
            <>
              <h3>它依赖的模组</h3>
              <p className="soft">没有这些模组，{ask.name} 将无法加载。请先安装它们，然后 Palm 会重新检查。</p>
              <ul>
                {depIds.map((id) => {
                  const m = listed(id);
                  return (
                    <li key={id}>
                      <b>{m?.name ?? id}</b>
                      {m ? (
                        <Button kind="main" icon={<Download size={15} />} onClick={() => ask.answer({ dep: m.uid, name: m.name })}>
                          安装依赖
                        </Button>
                      ) : (
                        <>
                          <small>Palm 中没有</small>
                          {pageOf(id) && (
                            <Button icon={<ExternalLink size={15} />} onClick={() => open(pageOf(id))}>
                              获取地址
                            </Button>
                          )}
                        </>
                      )}
                    </li>
                  );
                })}
              </ul>
            </>
          )}
          {programs.length > 0 && (
            <>
              <h3>需要你自己安装的程序</h3>
              <p className="soft">Palm 从不安装或运行模组附带的程序。仅在你信任作者的前提下，按照作者的说明手动安装这些程序。</p>
              <ul>
                {programs.map((p) => (
                  <li key={p}>
                    <b className="path">{p}</b>
                    {r.info.page ? (
                      <Button icon={<ExternalLink size={15} />} onClick={() => open(r.info.page)}>
                        获取地址
                      </Button>
                    ) : (
                      <small>它就在这个下载包中，请查看其 README。</small>
                    )}
                  </li>
                ))}
              </ul>
            </>
          )}
          {others.length > 0 && <p className="soft">另外还发现：{others.map((f) => f.title).join("、")}。</p>}
        </div>
      ) : game ? (
        <>
          <p>{ask.name} 会用自带的文件替换你游戏文件夹中的以下文件：</p>
          <ul className="paths">
            {r.plan.game.map((f) => (
              <li key={f}>{f}</li>
            ))}
          </ul>
          <p>Palm 会先复制原始文件，并在你卸载该模组时恢复它们。</p>
          <p className="soft">如果该模组是为其他游戏版本制作的，游戏可能无法启动。游戏更新也可能使其失效。</p>
        </>
      ) : (
        <p>
          <b>{ask.name}:</b>{" "}
          {overlap.length ? (owners.length ? "这个模组可能会覆盖另一个已安装模组使用的文件。" : "这个模组可能会覆盖已经存在的文件。") : only?.detail}
        </p>
      )}
      {!pick && !vise && !game && !needs && verdict !== "green" && (
        <dl className={`risk ${verdict}`}>
          {overlap.length > 0 ? (
            <>
              <dt>受影响的模组</dt>
              <dd>{owners.join("、") || "不是由 Palm 安装的"}</dd>
              <dt>冲突文件数</dt>
              <dd>{files}</dd>
            </>
          ) : (
            <>
              <dt>发现的问题</dt>
              <dd>{serious.map((f) => f.title).join("、")}</dd>
            </>
          )}
          <dt>风险等级</dt>
          <dd>
            <Icon size={15} /> {verdict === "red" ? "高" : "中"}
          </dd>
        </dl>
      )}
      {more && (
        <>
          <Findings list={serious} />
          {bare && verdict !== "red" && s.boot.runner?.vise && (
            <label className="field">
              加载方式
              <select value={place} onChange={(e) => choose(r.plan.variant, e.target.value as Place)}>
                <option value="auto">让 Palm 决定</option>
                <option value="native">Vodka（mods 文件夹）</option>
                <option value="plugin">VISE（plugins 文件夹）</option>
              </select>
            </label>
          )}
          <details>
            <summary>
              {r.asset}：{r.plan.files.length} 个文件（{size(r.plan.files.reduce((n, f) => n + f.size, 0))}）
            </summary>
            <ul className="paths">
              {r.targets.map((t) => (
                <li key={t}>{t}</li>
              ))}
              {r.plan.skipped.map(([f, why]) => (
                <li key={f}>
                  已跳过：{f}。{why}
                </li>
              ))}
            </ul>
          </details>
        </>
      )}
    </Modal>
  );
}